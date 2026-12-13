// Root-only network metadata capture helper.
//
// Usage: sudo rtop-netcap-helper --pid PID --output FILE
// Captures DNS queries, TLS ClientHello SNI and plaintext HTTP Host headers
// for the target process family and appends JSONL events.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub fn main() {
    let mut pid = None;
    let mut output = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pid" => pid = args.next().and_then(|value| value.parse::<u32>().ok()),
            "--output" => output = args.next().map(std::path::PathBuf::from),
            _ => {}
        }
    }
    let (Some(target), Some(output)) = (pid, output) else {
        eprintln!("usage: sudo rtop-netcap-helper --pid PID --output FILE");
        std::process::exit(2);
    };
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("rtop-netcap-helper requires root (CAP_NET_RAW)");
        std::process::exit(1);
    }
    if let Err(error) = run(target, &output) {
        eprintln!("rtop-netcap-helper: {error}");
        std::process::exit(1);
    }
}

type SocketKey = (String, String);

fn run(target: u32, output: &std::path::Path) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o644)
        .open(output)?;
    let sockets = [
        raw_socket(libc::AF_INET, libc::IPPROTO_TCP)?,
        raw_socket(libc::AF_INET, libc::IPPROTO_UDP)?,
        raw_socket(libc::AF_INET6, libc::IPPROTO_TCP)?,
        raw_socket(libc::AF_INET6, libc::IPPROTO_UDP)?,
    ];
    let mut family = proc_family(target);
    let mut socket_map = build_socket_map(&family);
    let mut last_family = Instant::now();
    let _ = writeln!(
        file,
        "{}",
        serde_json::json!({
            "ts": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default(),
            "kind": "ready",
            "pid": target,
            "path": "",
        })
    );
    let _ = file.flush();
    eprintln!("rtop-netcap-helper: capture ready; audit is running");
    let mut seen: HashMap<(u32, String), Instant> = HashMap::new();
    let mut fds: Vec<libc::pollfd> = sockets
        .iter()
        .map(|fd| libc::pollfd {
            fd: *fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    let mut buffer = vec![0u8; 65536];
    loop {
        if last_family.elapsed() >= Duration::from_secs(1) {
            family = proc_family(target);
            socket_map = build_socket_map(&family);
            last_family = Instant::now();
        }
        let polled = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 100) };
        if polled <= 0 {
            continue;
        }
        for (index, pollfd) in fds.iter().enumerate() {
            if pollfd.revents & libc::POLLIN == 0 {
                continue;
            }
            let count = unsafe {
                libc::recv(
                    pollfd.fd,
                    buffer.as_mut_ptr() as *mut libc::c_void,
                    buffer.len(),
                    0,
                )
            };
            if count <= 0 {
                continue;
            }
            let packet = &buffer[..count as usize];
            let Some(datagram) = parse_packet(packet, index >= 2) else {
                continue;
            };
            let Some(pid) = lookup_pid(&socket_map, &datagram) else {
                continue;
            };
            if !family.contains(&pid) {
                continue;
            }
            let Some((kind, host)) = inspect_payload(&datagram, index % 2 == 1) else {
                continue;
            };
            let key = (pid, format!("{kind}:{host}"));
            if seen
                .get(&key)
                .is_some_and(|at| at.elapsed() < Duration::from_secs(30))
            {
                continue;
            }
            seen.insert(key, Instant::now());
            let line = serde_json::json!({
                "ts": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default(),
                "pid": pid,
                "kind": kind,
                "host": host,
                "remote": format!("{}:{}", datagram.dst_ip, datagram.dst_port),
            });
            let _ = writeln!(file, "{line}");
            let _ = file.flush();
        }
    }
}

fn raw_socket(domain: i32, protocol: i32) -> std::io::Result<i32> {
    let fd = unsafe { libc::socket(domain, libc::SOCK_RAW | libc::SOCK_CLOEXEC, protocol) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(fd)
}

struct Datagram {
    src_ip: String,
    dst_ip: String,
    src_port: u16,
    dst_port: u16,
    payload: Vec<u8>,
}

fn parse_packet(packet: &[u8], ipv6: bool) -> Option<Datagram> {
    if ipv6 {
        if packet.len() < 40 || packet[0] >> 4 != 6 {
            return None;
        }
        let next = packet[6];
        let src = Ipv6Addr::from(<[u8; 16]>::try_from(&packet[8..24]).ok()?);
        let dst = Ipv6Addr::from(<[u8; 16]>::try_from(&packet[24..40]).ok()?);
        parse_transport(next, src.to_string(), dst.to_string(), &packet[40..])
    } else {
        if packet.len() < 20 || packet[0] >> 4 != 4 {
            return None;
        }
        let ihl = ((packet[0] & 0x0f) as usize) * 4;
        if packet.len() < ihl {
            return None;
        }
        let protocol = packet[9];
        let src = Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]);
        let dst = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
        parse_transport(protocol, src.to_string(), dst.to_string(), &packet[ihl..])
    }
}

fn parse_transport(protocol: u8, src_ip: String, dst_ip: String, payload: &[u8]) -> Option<Datagram> {
    match protocol {
        6 => {
            if payload.len() < 20 {
                return None;
            }
            let offset = ((payload[12] >> 4) as usize) * 4;
            if payload.len() < offset {
                return None;
            }
            Some(Datagram {
                src_ip,
                dst_ip,
                src_port: u16::from_be_bytes([payload[0], payload[1]]),
                dst_port: u16::from_be_bytes([payload[2], payload[3]]),
                payload: payload[offset..].to_vec(),
            })
        }
        17 => {
            if payload.len() < 8 {
                return None;
            }
            Some(Datagram {
                src_ip,
                dst_ip,
                src_port: u16::from_be_bytes([payload[0], payload[1]]),
                dst_port: u16::from_be_bytes([payload[2], payload[3]]),
                payload: payload[8..].to_vec(),
            })
        }
        _ => None,
    }
}

fn inspect_payload(datagram: &Datagram, udp: bool) -> Option<(String, String)> {
    if udp && datagram.dst_port == 53 {
        return parse_dns(&datagram.payload).map(|host| ("dns".to_string(), host));
    }
    if !udp {
        if let Some(host) = parse_tls_sni(&datagram.payload) {
            return Some(("sni".to_string(), host));
        }
        if let Some(host) = parse_http_host(&datagram.payload) {
            return Some(("http".to_string(), host));
        }
    }
    None
}

fn parse_dns(payload: &[u8]) -> Option<String> {
    if payload.len() < 12 {
        return None;
    }
    let questions = u16::from_be_bytes([payload[4], payload[5]]);
    if questions == 0 {
        return None;
    }
    let mut offset = 12;
    let mut labels = Vec::new();
    for _ in 0..64 {
        let len = *payload.get(offset)? as usize;
        offset += 1;
        if len == 0 {
            break;
        }
        if len & 0xC0 != 0 || offset + len > payload.len() {
            return None;
        }
        labels.push(String::from_utf8_lossy(&payload[offset..offset + len]).into_owned());
        offset += len;
    }
    if labels.is_empty() {
        None
    } else {
        Some(labels.join("."))
    }
}

fn parse_tls_sni(payload: &[u8]) -> Option<String> {
    if payload.len() < 5 || payload[0] != 0x16 || payload[1] != 0x03 {
        return None;
    }
    let mut offset = 5;
    if *payload.get(offset)? != 0x01 {
        return None;
    }
    offset += 4;
    offset += 2 + 32;
    let session = *payload.get(offset)? as usize;
    offset += 1 + session;
    let cipher = u16::from_be_bytes([*payload.get(offset)?, *payload.get(offset + 1)?]) as usize;
    offset += 2 + cipher;
    let compression = *payload.get(offset)? as usize;
    offset += 1 + compression;
    let extensions_len = u16::from_be_bytes([
        *payload.get(offset)?,
        *payload.get(offset + 1)?,
    ]) as usize;
    offset += 2;
    let end = offset.checked_add(extensions_len)?.min(payload.len());
    while offset + 4 <= end {
        let kind = u16::from_be_bytes([payload[offset], payload[offset + 1]]);
        let len = u16::from_be_bytes([payload[offset + 2], payload[offset + 3]]) as usize;
        offset += 4;
        if offset + len > end {
            break;
        }
        if kind == 0 {
            let data = &payload[offset..offset + len];
            if data.len() >= 5 {
                let name_len = u16::from_be_bytes([data[3], data[4]]) as usize;
                if 5 + name_len <= data.len() {
                    return Some(String::from_utf8_lossy(&data[5..5 + name_len]).into_owned());
                }
            }
        }
        offset += len;
    }
    None
}

fn parse_http_host(payload: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(payload).ok()?;
    let first = text.lines().next()?;
    if !["GET ", "POST ", "HEAD ", "PUT ", "DELETE ", "PATCH "]
        .iter()
        .any(|method| first.starts_with(method))
    {
        return None;
    }
    for line in text.lines().take(64) {
        if let Some(value) = line.strip_prefix("Host:") {
            return Some(value.trim().to_string());
        }
    }
    None
}

fn lookup_pid(map: &HashMap<SocketKey, u32>, datagram: &Datagram) -> Option<u32> {
    let local = format!("{}:{}", datagram.src_ip, datagram.src_port);
    let remote = format!("{}:{}", datagram.dst_ip, datagram.dst_port);
    map.get(&(local, remote)).copied()
}

fn build_socket_map(family: &HashSet<u32>) -> HashMap<SocketKey, u32> {
    let mut map = HashMap::new();
    for pid in family {
        let mut inodes = HashSet::new();
        if let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) {
            for entry in entries.flatten() {
                let Ok(target) = fs::read_link(entry.path()) else {
                    continue;
                };
                let text = target.to_string_lossy();
                if let Some(inode) = text
                    .strip_prefix("socket:[")
                    .and_then(|rest| rest.trim_end_matches(']').parse::<u64>().ok())
                {
                    inodes.insert(inode);
                }
            }
        }
        for file in ["tcp", "tcp6", "udp", "udp6"] {
            let Ok(text) = fs::read_to_string(format!("/proc/{pid}/net/{file}")) else {
                continue;
            };
            for line in text.lines().skip(1) {
                let fields: Vec<&str> = line.split_whitespace().collect();
                if fields.len() < 10 {
                    continue;
                }
                let Ok(inode) = fields[9].parse::<u64>() else {
                    continue;
                };
                if !inodes.contains(&inode) {
                    continue;
                }
                let Some((local_ip, local_port)) = decode_endpoint(fields[1]) else {
                    continue;
                };
                let Some((remote_ip, remote_port)) = decode_endpoint(fields[2]) else {
                    continue;
                };
                map.entry((format!("{local_ip}:{local_port}"), format!("{remote_ip}:{remote_port}")))
                    .or_insert(*pid);
            }
        }
    }
    map
}

fn decode_endpoint(value: &str) -> Option<(String, u16)> {
    let (address, port) = value.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok();
    let ip = if address.len() == 8 {
        let bytes = u32::from_str_radix(address, 16).ok()?;
        Some(IpAddr::V4(Ipv4Addr::from(bytes.swap_bytes())).to_string())
    } else if address.len() == 32 {
        let mut bytes = [0u8; 16];
        for index in 0..4 {
            let chunk = u32::from_str_radix(&address[index * 8..index * 8 + 8], 16).ok()?;
            bytes[index * 4..index * 4 + 4].copy_from_slice(&chunk.to_le_bytes());
        }
        Some(IpAddr::V6(Ipv6Addr::from(bytes)).to_string())
    } else {
        None
    };
    Some((ip?, port?))
}

fn proc_family(root: u32) -> HashSet<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return HashSet::from([root]);
    };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_string_lossy().parse::<u32>().ok() else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(after) = stat.rsplit_once(')').map(|(_, tail)| tail) else {
            continue;
        };
        let mut fields = after.split_whitespace();
        let _state = fields.next();
        if let Some(parent) = fields.next().and_then(|value| value.parse::<u32>().ok()) {
            children.entry(parent).or_default().push(pid);
        }
    }
    let mut out = HashSet::new();
    let mut stack = vec![root];
    while let Some(pid) = stack.pop() {
        if out.insert(pid)
            && let Some(list) = children.get(&pid)
        {
            stack.extend(list.iter().copied());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dns_query_name() {
        let mut payload = vec![0u8; 12];
        payload[4..6].copy_from_slice(&1u16.to_be_bytes());
        for label in ["example", "com"] {
            payload.push(label.len() as u8);
            payload.extend_from_slice(label.as_bytes());
        }
        payload.push(0);
        payload.extend_from_slice(&[0, 1, 0, 1]);
        assert_eq!(parse_dns(&payload).as_deref(), Some("example.com"));
    }

    #[test]
    fn parses_plain_http_host() {
        let payload = b"GET / HTTP/1.1\r\nHost: example.com\r\nUser-Agent: rtop\r\n\r\n";
        assert_eq!(parse_http_host(payload).as_deref(), Some("example.com"));
    }
}
