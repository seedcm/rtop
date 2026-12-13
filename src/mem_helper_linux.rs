// Narrow memory helper for rtop.
//
// It is a separate binary so CAP_SYS_PTRACE never applies to the whole TUI.
// It accepts one same-UID client, opens exactly one same-UID target process,
// and only serves read/write frames for that process.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

const MAGIC: &str = "RTOP-MEM/1";
const MAX_FRAME: usize = 16 * 1024 * 1024;

pub fn main() {
    if let Err(error) = run() {
        eprintln!("rtop-mem-helper: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut socket = None;
    let mut nonce = None;
    let mut pid = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => socket = args.next().map(PathBuf::from),
            "--nonce" => nonce = args.next(),
            "--pid" => pid = args.next().and_then(|value| value.parse::<u32>().ok()),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let socket = socket.ok_or("missing --socket")?;
    let nonce = nonce.ok_or("missing --nonce")?;
    let pid = pid.ok_or("missing --pid")?;
    if pid <= 1 {
        return Err("refusing PID 0/1".into());
    }
    verify_owner(pid)?;
    let memory = OpenOptions::new()
        .read(true)
        .write(true)
        .open(format!("/proc/{pid}/mem"))
        .map_err(|error| format!("cannot open /proc/{pid}/mem: {error}"))?;

    let _ = fs::remove_file(&socket);
    if let Some(parent) = socket.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
    }
    let listener = UnixListener::bind(&socket).map_err(|error| format!("bind: {error}"))?;
    let _ = fs::set_permissions(&socket, fs::Permissions::from_mode(0o600));
    let (mut stream, _) = listener
        .accept()
        .map_err(|error| format!("accept: {error}"))?;
    verify_peer(&stream)?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .ok();

    let mut handshake = Vec::new();
    let mut byte = [0u8; 1];
    for _ in 0..256 {
        stream.read_exact(&mut byte).map_err(|e| e.to_string())?;
        if byte[0] == b'\n' {
            break;
        }
        handshake.push(byte[0]);
    }
    let expected = format!("{MAGIC} {nonce}");
    if String::from_utf8_lossy(&handshake) != expected {
        return Err("bad handshake".into());
    }
    let capable = has_cap_sys_ptrace();
    stream
        .write_all(format!("OK {}\n", if capable { 1 } else { 0 }).as_bytes())
        .map_err(|e| e.to_string())?;
    if !capable {
        return Err("no CAP_SYS_PTRACE".into());
    }
    let _ = fs::remove_file(&socket);

    loop {
        let body = match read_frame(&mut stream) {
            Ok(Some(body)) => body,
            Ok(None) => return Ok(()),
            Err(error) => return Err(error),
        };
        let Some(&op) = body.first() else { continue };
        let payload = &body[1..];
        match op {
            1 => {
                if payload.len() < 12 {
                    write_reply(&mut stream, 1, b"bad read request")?;
                    continue;
                }
                let address = u64::from_le_bytes(payload[..8].try_into().unwrap());
                let size = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as usize;
                if size == 0 || size > 8 * 1024 * 1024 {
                    write_reply(&mut stream, 1, b"bad read size")?;
                    continue;
                }
                let mut data = vec![0u8; size];
                match memory.read_at(&mut data, address) {
                    Ok(read) => {
                        data.truncate(read);
                        write_reply(&mut stream, 0, &data)?;
                    }
                    Err(error) => write_reply(&mut stream, 1, error.to_string().as_bytes())?,
                }
            }
            2 => {
                if payload.len() < 12 {
                    write_reply(&mut stream, 1, b"bad write request")?;
                    continue;
                }
                let address = u64::from_le_bytes(payload[..8].try_into().unwrap());
                let size = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as usize;
                if size == 0 || size > 8 * 1024 * 1024 || payload.len() < 12 + size {
                    write_reply(&mut stream, 1, b"bad write size")?;
                    continue;
                }
                match memory.write_all_at(&payload[12..12 + size], address) {
                    Ok(()) => write_reply(&mut stream, 0, &[])?,
                    Err(error) => write_reply(&mut stream, 1, error.to_string().as_bytes())?,
                }
            }
            3 => return Ok(()),
            _ => write_reply(&mut stream, 1, b"unknown op")?,
        }
    }
}

fn read_frame(stream: &mut UnixStream) -> Result<Option<Vec<u8>>, String> {
    let mut header = [0u8; 4];
    match stream.read_exact(&mut header) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.to_string()),
    }
    let length = u32::from_be_bytes(header) as usize;
    if length == 0 || length > MAX_FRAME {
        return Err("invalid frame".into());
    }
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).map_err(|e| e.to_string())?;
    Ok(Some(body))
}

fn write_reply(stream: &mut UnixStream, status: u8, data: &[u8]) -> Result<(), String> {
    let length = (1 + data.len()) as u32;
    stream
        .write_all(&length.to_be_bytes())
        .and_then(|_| stream.write_all(&[status]))
        .and_then(|_| stream.write_all(data))
        .map_err(|e| e.to_string())
}

fn verify_owner(pid: u32) -> Result<(), String> {
    let text = fs::read_to_string(format!("/proc/{pid}/status"))
        .map_err(|error| format!("read target status: {error}"))?;
    let uid = text
        .lines()
        .find(|line| line.starts_with("Uid:"))
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u32>().ok())
        .ok_or("cannot read target uid")?;
    if uid != unsafe { libc::geteuid() } {
        return Err("target belongs to another user".into());
    }
    Ok(())
}

fn verify_peer(stream: &UnixStream) -> Result<(), String> {
    #[repr(C)]
    struct Cred {
        pid: i32,
        uid: u32,
        gid: u32,
    }
    let mut cred = Cred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut length = std::mem::size_of::<Cred>() as libc::socklen_t;
    let ok = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut Cred as *mut libc::c_void,
            &mut length,
        )
    };
    if ok != 0 || cred.uid != unsafe { libc::geteuid() } {
        return Err("peer uid mismatch".into());
    }
    Ok(())
}

fn has_cap_sys_ptrace() -> bool {
    let Ok(text) = fs::read_to_string("/proc/self/status") else {
        return false;
    };
    let Some(value) = text
        .lines()
        .find(|line| line.starts_with("CapEff:"))
        .and_then(|line| line.split_whitespace().nth(1))
    else {
        return false;
    };
    u64::from_str_radix(value, 16)
        .map(|caps| caps & (1u64 << 19) != 0)
        .unwrap_or(false)
}
