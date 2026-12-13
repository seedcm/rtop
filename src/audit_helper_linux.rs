// Root-only fanotify file audit helper.
//
// Usage: sudo rtop-audit-helper --pid PID --output FILE
// Emits JSONL events for open/access/write/close on marked mounts, filtered
// to the target process and its descendants.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[repr(C)]
#[derive(Clone, Copy)]
struct EventMetadata {
    event_len: u32,
    vers: u8,
    reserved: u8,
    metadata_len: u16,
    mask: u64,
    fd: i32,
    pid: i32,
}

pub fn main() {
    let mut pid = None;
    let mut output = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pid" => pid = args.next().and_then(|value| value.parse::<u32>().ok()),
            "--output" => output = args.next().map(PathBuf::from),
            _ => {}
        }
    }
    let (Some(target), Some(output)) = (pid, output) else {
        eprintln!("usage: sudo rtop-audit-helper --pid PID --output FILE");
        std::process::exit(2);
    };
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("rtop-audit-helper requires root; run it through sudo");
        std::process::exit(1);
    }
    if let Err(error) = run(target, &output) {
        eprintln!("rtop-audit-helper: {error}");
        std::process::exit(1);
    }
}

fn run(target: u32, output: &PathBuf) -> std::io::Result<()> {
    let fd = unsafe {
        libc::fanotify_init(
            libc::FAN_CLASS_NOTIF | libc::FAN_CLOEXEC | libc::FAN_NONBLOCK,
            (libc::O_RDONLY | libc::O_LARGEFILE) as u32,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mask = libc::FAN_OPEN
        | libc::FAN_ACCESS
        | libc::FAN_MODIFY
        | libc::FAN_CLOSE_WRITE
        | libc::FAN_CLOSE_NOWRITE
        | libc::FAN_OPEN_EXEC;
    let mut marked = 0;
    if let Ok(text) = fs::read_to_string("/proc/self/mountinfo") {
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 5 {
                continue;
            }
            let mount = unescape_mount(fields[4]);
            if matches!(
                mount.as_str(),
                "/proc" | "/sys" | "/dev" | "/run"
            ) || mount.starts_with("/proc/")
                || mount.starts_with("/sys/")
                || mount.starts_with("/dev/")
            {
                continue;
            }
            let Ok(path) = CString::new(mount.as_bytes()) else {
                continue;
            };
            let rc = unsafe {
                libc::fanotify_mark(
                    fd,
                    libc::FAN_MARK_ADD | libc::FAN_MARK_MOUNT,
                    mask,
                    libc::AT_FDCWD,
                    path.as_ptr(),
                )
            };
            if rc == 0 {
                marked += 1;
            }
        }
    }
    if marked == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "cannot mark any mount (need CAP_SYS_ADMIN/root)",
        ));
    }
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o644)
        .open(output)?;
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
    eprintln!("rtop-audit-helper: fanotify ready; audit is running");
    let mut family = proc_family(target);
    let mut last_family = Instant::now();
    let mut buffer = [0u8; 8192];
    loop {
        if last_family.elapsed() >= Duration::from_millis(500) {
            family = proc_family(target);
            last_family = Instant::now();
        }
        let count = unsafe {
            libc::read(
                fd,
                buffer.as_mut_ptr() as *mut libc::c_void,
                buffer.len(),
            )
        };
        if count < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::WouldBlock {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            return Err(error);
        }
        if count == 0 {
            std::thread::sleep(Duration::from_millis(25));
            continue;
        }
        let mut offset = 0usize;
        while offset + std::mem::size_of::<EventMetadata>() <= count as usize {
            let event = unsafe {
                std::ptr::read_unaligned(
                    buffer.as_ptr().add(offset) as *const EventMetadata
                )
            };
            if event.event_len == 0 {
                break;
            }
            let event_pid = event.pid.max(0) as u32;
            let path = if event.fd >= 0 {
                let path = fs::read_link(format!("/proc/self/fd/{}", event.fd)).ok();
                unsafe { libc::close(event.fd) };
                path
            } else {
                None
            };
            if family.contains(&event_pid)
                && let Some(path) = path
            {
                let (kind, maskbit) = if event.mask & libc::FAN_MODIFY != 0 {
                    ("write", libc::FAN_MODIFY)
                } else if event.mask & libc::FAN_CLOSE_WRITE != 0 {
                    ("close", libc::FAN_CLOSE_WRITE)
                } else if event.mask & libc::FAN_ACCESS != 0 {
                    ("read", libc::FAN_ACCESS)
                } else if event.mask & libc::FAN_OPEN != 0 {
                    ("open", libc::FAN_OPEN)
                } else if event.mask & libc::FAN_CLOSE_NOWRITE != 0 {
                    ("close", libc::FAN_CLOSE_NOWRITE)
                } else {
                    ("read", 0)
                };
                if maskbit != 0 {
                    let line = serde_json::json!({
                        "ts": SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|duration| duration.as_secs())
                            .unwrap_or_default(),
                        "pid": event_pid,
                        "kind": kind,
                        "path": path.to_string_lossy(),
                    });
                    let _ = writeln!(file, "{line}");
                    let _ = file.flush();
                }
            }
            offset += event.event_len as usize;
        }
    }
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

fn unescape_mount(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' && index + 3 < bytes.len() {
            let octal = &bytes[index + 1..index + 4];
            if octal.iter().all(|byte| (b'0'..=b'7').contains(byte)) {
                let value = octal
                    .iter()
                    .fold(0u8, |acc, byte| acc.saturating_mul(8) + (byte - b'0'));
                out.push(value);
                index += 4;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
