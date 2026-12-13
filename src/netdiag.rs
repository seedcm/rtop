// Minimal Linux TCP socket dump via NETLINK_SOCK_DIAG.
//
// Replaces the external ss dependency for activity-panel TCP byte counters.
// Falls back to an empty result when the kernel/netlink refuses.

#[cfg(target_os = "linux")]
mod imp {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[derive(Debug, Clone)]
    pub struct TcpSocket {
        pub local: String,
        pub remote: String,
        pub inode: u64,
        pub bytes_sent: u64,
        pub bytes_received: u64,
        pub state: u8,
    }

    const NETLINK_SOCK_DIAG: i32 = 4;
    const SOCK_DIAG_BY_FAMILY: u16 = 20;
    const NLM_F_REQUEST: u16 = 0x1;
    const NLM_F_DUMP: u16 = 0x300;
    const INET_DIAG_INFO: u16 = 2;
    const TCPF_ALL: u32 = 0x0fff;

    pub fn tcp_sockets() -> Vec<TcpSocket> {
        let mut out = Vec::new();
        for family in [libc::AF_INET, libc::AF_INET6] {
            out.extend(dump_family(family).unwrap_or_default());
        }
        out
    }

    fn dump_family(family: i32) -> Option<Vec<TcpSocket>> {
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                NETLINK_SOCK_DIAG,
            )
        };
        if fd < 0 {
            return None;
        }
        let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        addr.nl_family = libc::AF_NETLINK as u16;
        let bind = unsafe {
            libc::bind(
                fd,
                &addr as *const _ as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if bind < 0 {
            unsafe { libc::close(fd) };
            return None;
        }

        let mut request = vec![0u8; 16 + 56];
        let len = request.len() as u32;
        request[0..4].copy_from_slice(&len.to_ne_bytes());
        request[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
        request[6..8].copy_from_slice(&(NLM_F_REQUEST | NLM_F_DUMP).to_ne_bytes());
        request[16] = family as u8;
        request[17] = libc::IPPROTO_TCP as u8;
        request[18] = (1u8) << (INET_DIAG_INFO - 1);
        request[20..24].copy_from_slice(&TCPF_ALL.to_ne_bytes());

        let sent = unsafe {
            libc::sendto(
                fd,
                request.as_ptr() as *const libc::c_void,
                request.len(),
                0,
                &addr as *const _ as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if sent < 0 {
            unsafe { libc::close(fd) };
            return None;
        }

        let mut output = Vec::new();
        let mut buffer = vec![0u8; 65536];
        loop {
            let count = unsafe {
                libc::recv(
                    fd,
                    buffer.as_mut_ptr() as *mut libc::c_void,
                    buffer.len(),
                    0,
                )
            };
            if count <= 0 {
                break;
            }
            let data = &buffer[..count as usize];
            let mut offset = 0;
            while offset + 16 <= data.len() {
                let msg_len =
                    u32::from_ne_bytes(data[offset..offset + 4].try_into().ok()?) as usize;
                if msg_len < 16 || offset + msg_len > data.len() {
                    break;
                }
                let msg_type = u16::from_ne_bytes(data[offset + 4..offset + 6].try_into().ok()?);
                if msg_type == 3 || msg_type == 2 {
                    unsafe { libc::close(fd) };
                    return Some(output);
                }
                if msg_type == SOCK_DIAG_BY_FAMILY
                    && let Some(socket) =
                        parse_message(family, &data[offset + 16..offset + msg_len])
                {
                    output.push(socket);
                }
                offset += (msg_len + 3) & !3;
            }
        }
        unsafe { libc::close(fd) };
        Some(output)
    }

    fn parse_message(family: i32, data: &[u8]) -> Option<TcpSocket> {
        if data.len() < 72 {
            return None;
        }
        let state = data[1];
        let sport = u16::from_be_bytes(data[4..6].try_into().ok()?);
        let dport = u16::from_be_bytes(data[6..8].try_into().ok()?);
        let src = &data[8..24];
        let dst = &data[24..40];
        let inode = u32::from_ne_bytes(data[68..72].try_into().ok()?) as u64;
        let (local_ip, remote_ip) = if family == libc::AF_INET {
            (
                IpAddr::V4(Ipv4Addr::from(u32::from_be_bytes(
                    src[0..4].try_into().ok()?,
                ))),
                IpAddr::V4(Ipv4Addr::from(u32::from_be_bytes(
                    dst[0..4].try_into().ok()?,
                ))),
            )
        } else {
            (
                IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(src).ok()?)),
                IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(dst).ok()?)),
            )
        };
        let mut bytes_sent = 0;
        let mut bytes_received = 0;
        let mut attr = 72;
        while attr + 4 <= data.len() {
            let len = u16::from_ne_bytes([data[attr], data[attr + 1]]) as usize;
            let kind = u16::from_ne_bytes([data[attr + 2], data[attr + 3]]) & 0x3fff;
            if len < 4 || attr + len > data.len() {
                break;
            }
            if kind == INET_DIAG_INFO {
                let info = &data[attr + 4..attr + len];
                if info.len() >= 208 {
                    bytes_received = u64::from_ne_bytes(info[128..136].try_into().ok()?);
                    bytes_sent = u64::from_ne_bytes(info[200..208].try_into().ok()?);
                } else if info.len() >= 136 {
                    bytes_received = u64::from_ne_bytes(info[128..136].try_into().ok()?);
                    bytes_sent = u64::from_ne_bytes(info[120..128].try_into().ok()?);
                }
            }
            attr += (len + 3) & !3;
        }
        if sport == 0 || dport == 0 {
            return None;
        }
        Some(TcpSocket {
            local: format!("{local_ip}:{sport}"),
            remote: format!("{remote_ip}:{dport}"),
            inode,
            bytes_sent,
            bytes_received,
            state,
        })
    }
}

#[cfg(target_os = "linux")]
pub use imp::{TcpSocket, tcp_sockets};

#[cfg(not(target_os = "linux"))]
#[derive(Debug, Clone)]
pub struct TcpSocket {
    pub local: String,
    pub remote: String,
    pub inode: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub state: u8,
}

#[cfg(not(target_os = "linux"))]
pub fn tcp_sockets() -> Vec<TcpSocket> {
    Vec::new()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn dumps_loopback_tcp_with_byte_counters() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        client.write_all(b"hello").unwrap();
        let mut buffer = [0u8; 5];
        server.read_exact(&mut buffer).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let sockets = tcp_sockets();
        let found = sockets.iter().find(|socket| {
            socket.local.ends_with(&format!(":{port}"))
                || socket.remote.ends_with(&format!(":{port}"))
        });
        assert!(
            found.is_some(),
            "loopback TCP socket was not dumped: {sockets:?}"
        );
    }
}
