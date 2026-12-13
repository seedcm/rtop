//! Process memory inspection and modification for locked panels.
//!
//! Direct access uses /proc/PID/mem when the caller is allowed to ptrace the
//! target (for example, a child process). For an already-running process the
//! optional rtop-mem-helper binary provides a narrow CAP_SYS_PTRACE bridge.

use std::fs;
#[cfg(unix)]
use std::fs::{File, OpenOptions};
#[cfg(unix)]
use std::io::{Read, Write};
use std::path::PathBuf;
#[cfg(unix)]
use std::process::{Child, Command, Stdio};
#[cfg(unix)]
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::desktop::shell_quote;
use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueType {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F32,
    F64,
    Utf8,
}

impl ValueType {
    pub const ALL: [ValueType; 11] = [
        ValueType::U8,
        ValueType::I8,
        ValueType::U16,
        ValueType::I16,
        ValueType::U32,
        ValueType::I32,
        ValueType::U64,
        ValueType::I64,
        ValueType::F32,
        ValueType::F64,
        ValueType::Utf8,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::U8 => "u8",
            Self::I8 => "i8",
            Self::U16 => "u16",
            Self::I16 => "i16",
            Self::U32 => "u32",
            Self::I32 => "i32",
            Self::U64 => "u64",
            Self::I64 => "i64",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::Utf8 => "utf8",
        }
    }

    pub fn size(self) -> Option<usize> {
        match self {
            Self::U8 | Self::I8 => Some(1),
            Self::U16 | Self::I16 => Some(2),
            Self::U32 | Self::I32 | Self::F32 => Some(4),
            Self::U64 | Self::I64 | Self::F64 => Some(8),
            Self::Utf8 => None,
        }
    }

    pub fn alignment(self) -> usize {
        self.size().unwrap_or(1).min(8)
    }

    pub fn next(self) -> Self {
        let index = Self::ALL.iter().position(|kind| *kind == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn decode(self, bytes: &[u8]) -> String {
        match self {
            Self::U8 => bytes.first().map(|v| v.to_string()).unwrap_or_default(),
            Self::I8 => bytes
                .first()
                .map(|v| (*v as i8).to_string())
                .unwrap_or_default(),
            Self::U16 => bytes
                .get(..2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]).to_string())
                .unwrap_or_default(),
            Self::I16 => bytes
                .get(..2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]).to_string())
                .unwrap_or_default(),
            Self::U32 => bytes
                .get(..4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]).to_string())
                .unwrap_or_default(),
            Self::I32 => bytes
                .get(..4)
                .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]).to_string())
                .unwrap_or_default(),
            Self::U64 => bytes
                .get(..8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()).to_string())
                .unwrap_or_default(),
            Self::I64 => bytes
                .get(..8)
                .map(|b| i64::from_le_bytes(b.try_into().unwrap()).to_string())
                .unwrap_or_default(),
            Self::F32 => bytes
                .get(..4)
                .map(|b| format!("{:.6}", f32::from_le_bytes([b[0], b[1], b[2], b[3]])))
                .unwrap_or_default(),
            Self::F64 => bytes
                .get(..8)
                .map(|b| format!("{:.6}", f64::from_le_bytes(b.try_into().unwrap())))
                .unwrap_or_default(),
            Self::Utf8 => String::from_utf8_lossy(bytes)
                .trim_end_matches('\0')
                .to_string(),
        }
    }

    pub fn encode(self, text: &str) -> Result<Vec<u8>> {
        let raw = text;
        let text = text.trim();
        let bad = |what: &str| Error::invalid(format!("invalid {} value: {text:?}", what));
        Ok(match self {
            Self::U8 => vec![text.parse::<u8>().map_err(|_| bad("u8"))?],
            Self::I8 => vec![text.parse::<i8>().map_err(|_| bad("i8"))? as u8],
            Self::U16 => text
                .parse::<u16>()
                .map_err(|_| bad("u16"))?
                .to_le_bytes()
                .to_vec(),
            Self::I16 => text
                .parse::<i16>()
                .map_err(|_| bad("i16"))?
                .to_le_bytes()
                .to_vec(),
            Self::U32 => text
                .parse::<u32>()
                .map_err(|_| bad("u32"))?
                .to_le_bytes()
                .to_vec(),
            Self::I32 => text
                .parse::<i32>()
                .map_err(|_| bad("i32"))?
                .to_le_bytes()
                .to_vec(),
            Self::U64 => text
                .parse::<u64>()
                .map_err(|_| bad("u64"))?
                .to_le_bytes()
                .to_vec(),
            Self::I64 => text
                .parse::<i64>()
                .map_err(|_| bad("i64"))?
                .to_le_bytes()
                .to_vec(),
            Self::F32 => text
                .parse::<f32>()
                .map_err(|_| bad("f32"))?
                .to_le_bytes()
                .to_vec(),
            Self::F64 => text
                .parse::<f64>()
                .map_err(|_| bad("f64"))?
                .to_le_bytes()
                .to_vec(),
            Self::Utf8 => raw.as_bytes().to_vec(),
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryMap {
    pub start: u64,
    pub end: u64,
    pub perms: String,
    pub offset: u64,
    pub device: String,
    pub inode: u64,
    pub path: String,
}

impl MemoryMap {
    pub fn size(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }
    pub fn readable(&self) -> bool {
        self.perms.starts_with('r')
    }
    pub fn writable(&self) -> bool {
        self.perms.get(1..2) == Some("w")
    }
    pub fn executable(&self) -> bool {
        self.perms.get(2..3) == Some("x")
    }
    pub fn private(&self) -> bool {
        self.perms.get(3..4) == Some("p")
    }
    pub fn name(&self) -> &str {
        if self.path.is_empty() {
            "[anonymous]"
        } else {
            &self.path
        }
    }
}

pub fn parse_maps(text: &str) -> Vec<MemoryMap> {
    let mut maps = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 5 {
            continue;
        }
        let (range, perms, offset, device, inode) =
            (fields[0], fields[1], fields[2], fields[3], fields[4]);
        let Some((start, end)) = range.split_once('-') else {
            continue;
        };
        let (Ok(start), Ok(end)) = (u64::from_str_radix(start, 16), u64::from_str_radix(end, 16))
        else {
            continue;
        };
        let path = if fields.len() > 5 {
            fields[5..].join(" ")
        } else {
            String::new()
        };
        maps.push(MemoryMap {
            start,
            end,
            perms: perms.to_string(),
            offset: u64::from_str_radix(offset, 16).unwrap_or(0),
            device: device.to_string(),
            inode: inode.parse().unwrap_or(0),
            path,
        });
    }
    maps
}

pub fn read_maps(pid: u32) -> Result<Vec<MemoryMap>> {
    let text = fs::read_to_string(format!("/proc/{pid}/maps"))
        .map_err(|error| Error::NotFound(format!("memory maps for pid {pid}: {error}")))?;
    Ok(parse_maps(&text))
}

#[cfg(unix)]
fn same_user(pid: u32) -> Result<()> {
    if pid == 0 || pid == 1 {
        return Err(Error::invalid("refusing to edit PID 0/1"));
    }
    if pid == std::process::id() {
        return Err(Error::invalid("refusing to edit the running rtop process"));
    }
    let text = fs::read_to_string(format!("/proc/{pid}/status"))
        .map_err(|error| Error::NotFound(format!("process {pid}: {error}")))?;
    let uid = text
        .lines()
        .find(|line| line.starts_with("Uid:"))
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u32>().ok())
        .ok_or_else(|| Error::Collect(format!("cannot read the owner of process {pid}")))?;
    #[cfg(unix)]
    let euid = unsafe { libc::geteuid() };
    #[cfg(not(unix))]
    let euid = 0;
    if uid != euid {
        return Err(Error::invalid(format!(
            "process {pid} belongs to uid {uid}, not {euid}"
        )));
    }
    Ok(())
}

fn helper_name() -> &'static str {
    "rtop-mem-helper"
}

pub fn helper_path() -> Option<PathBuf> {
    if let Ok(executable) = std::env::current_exe()
        && let Some(parent) = executable.parent()
    {
        let candidate = parent.join(helper_name());
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(helper_name());
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn setup_command() -> String {
    helper_path()
        .map(|path| {
            format!(
                "sudo setcap cap_sys_ptrace=ep {}",
                shell_quote(&path.display().to_string())
            )
        })
        .unwrap_or_else(|| "rtop-mem-helper is not installed".to_string())
}

#[cfg(unix)]
enum Backend {
    File(File),
    Helper(HelperClient),
}

#[cfg(unix)]
pub struct MemoryAccess {
    pid: u32,
    backend: Backend,
}

#[cfg(unix)]
impl std::fmt::Debug for MemoryAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryAccess")
            .field("pid", &self.pid)
            .finish()
    }
}

#[cfg(unix)]
impl MemoryAccess {
    pub fn open(pid: u32) -> Result<Self> {
        same_user(pid)?;
        let path = format!("/proc/{pid}/mem");
        if let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) {
            return Ok(Self {
                pid,
                backend: Backend::File(file),
            });
        }
        let helper = HelperClient::start(pid)?;
        Ok(Self {
            pid,
            backend: Backend::Helper(helper),
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn read(&mut self, address: u64, size: usize) -> Result<Vec<u8>> {
        if size == 0 || size > 8 * 1024 * 1024 {
            return Err(Error::invalid("invalid memory read size"));
        }
        match &mut self.backend {
            Backend::File(file) => {
                use std::os::unix::fs::FileExt;
                let mut buffer = vec![0u8; size];
                let mut done = 0;
                while done < size {
                    match file.read_at(&mut buffer[done..], address + done as u64) {
                        Ok(0) => break,
                        Ok(read) => done += read,
                        Err(error) => {
                            return Err(Error::Collect(format!("read {address:#x}: {error}")));
                        }
                    }
                }
                buffer.truncate(done);
                if done == 0 {
                    return Err(Error::Collect(format!("cannot read {address:#x}")));
                }
                Ok(buffer)
            }
            Backend::Helper(helper) => helper.read(address, size),
        }
    }

    pub fn write(&mut self, address: u64, data: &[u8]) -> Result<()> {
        if data.is_empty() || data.len() > 8 * 1024 * 1024 {
            return Err(Error::invalid("invalid memory write size"));
        }
        match &mut self.backend {
            Backend::File(file) => {
                use std::os::unix::fs::FileExt;
                file.write_all_at(data, address)
                    .map_err(|error| Error::Collect(format!("write {address:#x}: {error}")))
            }
            Backend::Helper(helper) => helper.write(address, data),
        }
    }
}

#[cfg(unix)]
const HELPER_MAGIC: &str = "RTOP-MEM/1";

#[cfg(unix)]
struct HelperClient {
    child: Child,
    stream: std::os::unix::net::UnixStream,
    socket: PathBuf,
    #[allow(dead_code)]
    capable: bool,
}

#[cfg(unix)]
impl Drop for HelperClient {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket);
    }
}

#[cfg(unix)]
impl HelperClient {
    fn start(pid: u32) -> Result<Self> {
        let helper = helper_path().ok_or_else(|| {
            Error::Unsupported(format!(
                "memory access is denied and {} is not installed; {}",
                helper_name(),
                setup_command()
            ))
        })?;
        let nonce = random_nonce();
        let socket = socket_path(pid, &nonce);
        let _ = fs::remove_file(&socket);
        let mut child = Command::new(&helper)
            .arg("--socket")
            .arg(&socket)
            .arg("--nonce")
            .arg(&nonce)
            .arg("--pid")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                Error::Command(format!("cannot start {}: {error}", helper.display()))
            })?;

        let mut stream = None;
        for _ in 0..100 {
            if let Ok(candidate) = std::os::unix::net::UnixStream::connect(&socket) {
                stream = Some(candidate);
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                let _ = fs::remove_file(&socket);
                return Err(Error::Command(format!(
                    "{} exited with {status}; set the capability once: {}",
                    helper_name(),
                    setup_command()
                )));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut stream = stream.ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&socket);
            Error::Command(format!(
                "{} did not answer; set the capability once: {}",
                helper_name(),
                setup_command()
            ))
        })?;

        stream
            .write_all(format!("{HELPER_MAGIC} {nonce}\n").as_bytes())
            .map_err(|error| Error::Command(format!("helper handshake: {error}")))?;
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        for _ in 0..128 {
            stream
                .read_exact(&mut byte)
                .map_err(|error| Error::Command(format!("helper handshake: {error}")))?;
            if byte[0] == b'\n' {
                break;
            }
            line.push(byte[0]);
        }
        let answer = String::from_utf8_lossy(&line);
        let mut parts = answer.split_whitespace();
        if parts.next() != Some("OK") {
            return Err(Error::Command(format!(
                "helper rejected the handshake: {answer}"
            )));
        }
        let capable = parts.next() == Some("1");
        if !capable {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&socket);
            return Err(Error::Unsupported(format!(
                "{} has no CAP_SYS_PTRACE; run once: {}",
                helper_name(),
                setup_command()
            )));
        }
        Ok(Self {
            child,
            stream,
            socket,
            capable,
        })
    }

    fn request(&mut self, op: u8, payload: &[u8]) -> Result<Vec<u8>> {
        let length = (payload.len() + 1) as u32;
        let mut frame = Vec::with_capacity(payload.len() + 5);
        frame.extend_from_slice(&length.to_be_bytes());
        frame.push(op);
        frame.extend_from_slice(payload);
        self.stream
            .write_all(&frame)
            .map_err(|error| Error::Command(format!("helper write: {error}")))?;
        let mut header = [0u8; 4];
        self.stream
            .read_exact(&mut header)
            .map_err(|error| Error::Command(format!("helper read: {error}")))?;
        let length = u32::from_be_bytes(header) as usize;
        if length == 0 || length > 16 * 1024 * 1024 {
            return Err(Error::Command("invalid helper response size".into()));
        }
        let mut body = vec![0u8; length];
        self.stream
            .read_exact(&mut body)
            .map_err(|error| Error::Command(format!("helper read: {error}")))?;
        if body[0] != 0 {
            let message = String::from_utf8_lossy(&body[1..]).to_string();
            return Err(Error::Collect(if message.is_empty() {
                "helper operation failed".into()
            } else {
                message
            }));
        }
        Ok(body[1..].to_vec())
    }

    fn read(&mut self, address: u64, size: usize) -> Result<Vec<u8>> {
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&address.to_le_bytes());
        payload.extend_from_slice(&(size as u32).to_le_bytes());
        self.request(1, &payload)
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<()> {
        let mut payload = Vec::with_capacity(12 + data.len());
        payload.extend_from_slice(&address.to_le_bytes());
        payload.extend_from_slice(&(data.len() as u32).to_le_bytes());
        payload.extend_from_slice(data);
        self.request(2, &payload)?;
        Ok(())
    }
}

#[cfg(unix)]
fn socket_path(pid: u32, nonce: &str) -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("rtop-{}", unsafe { libc::geteuid() }))
        });
    let _ = fs::create_dir_all(&dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    dir.join(format!(
        "rtop-mem-{pid}-{}-{}.sock",
        std::process::id(),
        &nonce[..nonce.len().min(12)]
    ))
}

#[cfg(unix)]
fn random_nonce() -> String {
    let mut bytes = [0u8; 16];
    if let Ok(mut file) = File::open("/dev/urandom") {
        let _ = file.read_exact(&mut bytes);
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(not(unix))]
pub struct MemoryAccess {
    pid: u32,
}

#[cfg(not(unix))]
impl MemoryAccess {
    pub fn open(pid: u32) -> Result<Self> {
        Err(Error::Unsupported(format!(
            "process memory editing is only available on Linux/Unix (pid {pid})"
        )))
    }
    pub fn pid(&self) -> u32 {
        self.pid
    }
    pub fn read(&mut self, _address: u64, _size: usize) -> Result<Vec<u8>> {
        Err(Error::Unsupported(
            "process memory editing requires Unix".into(),
        ))
    }
    pub fn write(&mut self, _address: u64, _data: &[u8]) -> Result<()> {
        Err(Error::Unsupported(
            "process memory editing requires Unix".into(),
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanRange {
    All,
    Writable,
    WritablePrivate,
    Executable,
}

impl ScanRange {
    pub const ALL: [ScanRange; 4] = [
        ScanRange::All,
        ScanRange::Writable,
        ScanRange::WritablePrivate,
        ScanRange::Executable,
    ];
    pub fn label(self) -> &'static str {
        match self {
            ScanRange::All => "all readable",
            ScanRange::Writable => "writable",
            ScanRange::WritablePrivate => "writable private",
            ScanRange::Executable => "executable",
        }
    }
    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|range| *range == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }
    pub fn matches(self, map: &MemoryMap) -> bool {
        if !map.readable() {
            return false;
        }
        match self {
            ScanRange::All => true,
            ScanRange::Writable => map.writable(),
            ScanRange::WritablePrivate => map.writable() && map.private(),
            ScanRange::Executable => map.executable(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub address: u64,
    pub previous: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextFilter {
    Exact,
    Changed,
    Unchanged,
    Increased,
    Decreased,
}

impl NextFilter {
    pub const ALL: [NextFilter; 5] = [
        NextFilter::Exact,
        NextFilter::Changed,
        NextFilter::Unchanged,
        NextFilter::Increased,
        NextFilter::Decreased,
    ];
    pub fn label(self) -> &'static str {
        match self {
            NextFilter::Exact => "exact",
            NextFilter::Changed => "changed",
            NextFilter::Unchanged => "unchanged",
            NextFilter::Increased => "increased",
            NextFilter::Decreased => "decreased",
        }
    }
    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|filter| *filter == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }
}

const SCAN_CHUNK: usize = 1024 * 1024;
const MAX_SCAN_BYTES: u64 = 512 * 1024 * 1024;

pub struct ScanOptions<'a> {
    pub value_type: ValueType,
    pub range: ScanRange,
    pub alignment: usize,
    pub map_filter: Option<&'a str>,
    pub max_results: usize,
}

#[derive(Debug)]
pub struct ScanOutcome {
    pub candidates: Vec<Candidate>,
    pub truncated: bool,
    pub bytes_scanned: u64,
}

fn wanted(map: &MemoryMap, options: &ScanOptions<'_>) -> bool {
    if !options.range.matches(map) {
        return false;
    }
    if let Some(filter) = options.map_filter {
        let filter = filter.to_lowercase();
        if !filter.is_empty()
            && !map.path.to_lowercase().contains(&filter)
            && !map.name().to_lowercase().contains(&filter)
        {
            return false;
        }
    }
    true
}

pub fn first_scan(
    access: &mut MemoryAccess,
    maps: &[MemoryMap],
    options: &ScanOptions<'_>,
    pattern: Option<&[u8]>,
    mut progress: impl FnMut(u64),
) -> Result<ScanOutcome> {
    let mut candidates = Vec::new();
    let mut truncated = false;
    let mut bytes_scanned = 0u64;
    let alignment = options.alignment.max(1);
    let size = options.value_type.size();
    for map in maps.iter().filter(|map| wanted(map, options)) {
        if bytes_scanned >= MAX_SCAN_BYTES || candidates.len() >= options.max_results {
            truncated = true;
            break;
        }
        let step = alignment as u64;
        let mut address = map.start + ((step - (map.start % step)) % step);
        while address < map.end {
            if bytes_scanned >= MAX_SCAN_BYTES || candidates.len() >= options.max_results {
                truncated = true;
                break;
            }
            let remaining = (map.end - address).min(SCAN_CHUNK as u64) as usize;
            let chunk = match access.read(address, remaining) {
                Ok(chunk) => chunk,
                Err(_) => break,
            };
            bytes_scanned += chunk.len() as u64;
            match (pattern, size) {
                (Some(pattern), Some(size)) => {
                    if pattern.is_empty() || chunk.len() < size {
                        break;
                    }
                    let limit = chunk.len() - size;
                    let mut offset = 0;
                    while offset <= limit {
                        if chunk[offset..offset + size] == *pattern {
                            candidates.push(Candidate {
                                address: address + offset as u64,
                                previous: pattern.to_vec(),
                            });
                            if candidates.len() >= options.max_results {
                                truncated = true;
                                break;
                            }
                        }
                        offset += alignment;
                    }
                }
                (Some(pattern), None) => {
                    if pattern.is_empty() {
                        break;
                    }
                    let mut offset = 0;
                    while let Some(found) = chunk[offset..]
                        .windows(pattern.len())
                        .position(|window| window == pattern)
                    {
                        let at = offset + found;
                        candidates.push(Candidate {
                            address: address + at as u64,
                            previous: pattern.to_vec(),
                        });
                        if candidates.len() >= options.max_results {
                            truncated = true;
                            break;
                        }
                        offset = at + 1;
                    }
                }
                (None, Some(size)) => {
                    let mut offset = 0;
                    while offset + size <= chunk.len() {
                        candidates.push(Candidate {
                            address: address + offset as u64,
                            previous: chunk[offset..offset + size].to_vec(),
                        });
                        if candidates.len() >= options.max_results {
                            truncated = true;
                            break;
                        }
                        offset += alignment;
                    }
                }
                (None, None) => {
                    truncated = true;
                    break;
                }
            }
            if truncated {
                break;
            }
            progress(bytes_scanned);
            if chunk.len() < remaining {
                break;
            }
            address = address.saturating_add(chunk.len() as u64);
            address = address.saturating_add((step - (address % step)) % step);
        }
        if truncated {
            break;
        }
    }
    Ok(ScanOutcome {
        candidates,
        truncated,
        bytes_scanned,
    })
}

fn compare(
    previous: &[u8],
    current: &[u8],
    value_type: ValueType,
    filter: NextFilter,
    exact: Option<&[u8]>,
) -> bool {
    match filter {
        NextFilter::Exact => exact.is_some_and(|pattern| current == pattern),
        NextFilter::Changed => current != previous,
        NextFilter::Unchanged => current == previous,
        NextFilter::Increased => compare_numbers(previous, current, value_type) == Some(true),
        NextFilter::Decreased => compare_numbers(previous, current, value_type) == Some(false),
    }
}

fn compare_numbers(previous: &[u8], current: &[u8], value_type: ValueType) -> Option<bool> {
    fn u16_at(bytes: &[u8]) -> Option<u16> {
        Some(u16::from_le_bytes(bytes.get(..2)?.try_into().ok()?))
    }
    fn i16_at(bytes: &[u8]) -> Option<i16> {
        Some(i16::from_le_bytes(bytes.get(..2)?.try_into().ok()?))
    }
    fn u32_at(bytes: &[u8]) -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
    }
    fn i32_at(bytes: &[u8]) -> Option<i32> {
        Some(i32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
    }
    fn u64_at(bytes: &[u8]) -> Option<u64> {
        Some(u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?))
    }
    fn i64_at(bytes: &[u8]) -> Option<i64> {
        Some(i64::from_le_bytes(bytes.get(..8)?.try_into().ok()?))
    }
    fn f32_at(bytes: &[u8]) -> Option<f32> {
        Some(f32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
    }
    fn f64_at(bytes: &[u8]) -> Option<f64> {
        Some(f64::from_le_bytes(bytes.get(..8)?.try_into().ok()?))
    }
    match value_type {
        ValueType::U8 => Some(current.first()? > previous.first()?),
        ValueType::I8 => Some((*current.first()? as i8) > (*previous.first()? as i8)),
        ValueType::U16 => Some(u16_at(current)? > u16_at(previous)?),
        ValueType::I16 => Some(i16_at(current)? > i16_at(previous)?),
        ValueType::U32 => Some(u32_at(current)? > u32_at(previous)?),
        ValueType::I32 => Some(i32_at(current)? > i32_at(previous)?),
        ValueType::U64 => Some(u64_at(current)? > u64_at(previous)?),
        ValueType::I64 => Some(i64_at(current)? > i64_at(previous)?),
        ValueType::F32 => Some(f32_at(current)? > f32_at(previous)?),
        ValueType::F64 => Some(f64_at(current)? > f64_at(previous)?),
        ValueType::Utf8 => None,
    }
}

pub fn next_scan(
    access: &mut MemoryAccess,
    candidates: &[Candidate],
    value_type: ValueType,
    filter: NextFilter,
    exact: Option<&[u8]>,
    max_results: usize,
    mut progress: impl FnMut(usize),
) -> Result<Vec<Candidate>> {
    let size = value_type
        .size()
        .unwrap_or(exact.map(|value| value.len()).unwrap_or(1));
    let mut out = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if out.len() >= max_results {
            break;
        }
        if let Ok(current) = access.read(candidate.address, size)
            && current.len() == size
            && compare(&candidate.previous, &current, value_type, filter, exact)
        {
            out.push(Candidate {
                address: candidate.address,
                previous: current,
            });
        }
        if index % 256 == 0 {
            progress(index);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_encode_and_decode() {
        assert_eq!(
            ValueType::U32.encode("123456").unwrap(),
            123456u32.to_le_bytes()
        );
        assert_eq!(ValueType::U32.decode(&123456u32.to_le_bytes()), "123456");
        assert_eq!(
            ValueType::I16.encode("-42").unwrap(),
            (-42i16).to_le_bytes()
        );
        assert_eq!(ValueType::I16.decode(&(-42i16).to_le_bytes()), "-42");
        assert!(ValueType::U8.encode("256").is_err());
        assert_eq!(ValueType::Utf8.encode(" hello ").unwrap(), b" hello ");
    }

    #[test]
    fn maps_parse_permissions_and_paths() {
        let text = "55d0d4c00000-55d0d4c21000 r--p 00000000 08:02 1234 /usr/bin/foo\n7ffd00000000-7ffd00021000 rw-p 00000000 00:00 0 [stack]\n";
        let maps = parse_maps(text);
        assert_eq!(maps.len(), 2);
        assert_eq!(maps[0].size(), 0x21000);
        assert!(maps[0].readable() && !maps[0].writable());
        assert_eq!(maps[0].path, "/usr/bin/foo");
        assert!(maps[1].writable() && maps[1].private());
        assert_eq!(maps[1].name(), "[stack]");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn scans_a_child_process_for_a_utf8_marker() {
        let marker = format!("RTOP_MEM_MARKER_{}", std::process::id());
        let mut child = Command::new("sleep")
            .arg("20")
            .env("RTOP_MEM_MARKER", &marker)
            .spawn()
            .expect("spawn sleep");
        let maps = read_maps(child.id()).expect("maps");
        let mut access = MemoryAccess::open(child.id()).expect("direct child access");
        let options = ScanOptions {
            value_type: ValueType::Utf8,
            range: ScanRange::WritablePrivate,
            alignment: 1,
            map_filter: Some("[stack]"),
            max_results: 16,
        };
        let outcome = first_scan(
            &mut access,
            &maps,
            &options,
            Some(marker.as_bytes()),
            |_| {},
        )
        .expect("scan");
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            !outcome.candidates.is_empty(),
            "marker should be in the child's stack"
        );
    }

    #[test]
    fn next_filter_comparisons_cover_signed_and_float() {
        let previous = (-2i32).to_le_bytes();
        let current = 5i32.to_le_bytes();
        assert_eq!(
            compare_numbers(&previous, &current, ValueType::I32),
            Some(true)
        );
        assert_eq!(
            compare_numbers(&current, &previous, ValueType::I32),
            Some(false)
        );
        let previous = 1.5f64.to_le_bytes();
        let current = 2.5f64.to_le_bytes();
        assert_eq!(
            compare_numbers(&previous, &current, ValueType::F64),
            Some(true)
        );
    }
}

#[derive(Debug)]
pub enum ScanCommand {
    First {
        maps: Vec<MemoryMap>,
        value_type: ValueType,
        range: ScanRange,
        alignment: usize,
        map_filter: String,
        pattern: Option<Vec<u8>>,
        max_results: usize,
    },
    Next {
        candidates: Vec<Candidate>,
        value_type: ValueType,
        filter: NextFilter,
        exact: Option<Vec<u8>>,
        max_results: usize,
    },
}

#[derive(Debug)]
pub enum ScanEvent {
    Error(String),
    Progress(u64),
    First(std::result::Result<ScanOutcome, String>),
    Next(std::result::Result<Vec<Candidate>, String>),
}

pub struct ScanWorker {
    commands: std::sync::mpsc::Sender<ScanCommand>,
    events: std::sync::mpsc::Receiver<ScanEvent>,
}

impl ScanWorker {
    pub fn start(pid: u32) -> Self {
        let (commands, command_rx) = std::sync::mpsc::channel::<ScanCommand>();
        let (event_tx, events) = std::sync::mpsc::channel::<ScanEvent>();
        std::thread::Builder::new()
            .name(format!("rtop-mem-{pid}"))
            .spawn(move || {
                let mut access = match MemoryAccess::open(pid) {
                    Ok(access) => access,
                    Err(error) => {
                        let _ = event_tx.send(ScanEvent::Error(error.to_string()));
                        return;
                    }
                };
                while let Ok(command) = command_rx.recv() {
                    match command {
                        ScanCommand::First {
                            maps,
                            value_type,
                            range,
                            alignment,
                            map_filter,
                            pattern,
                            max_results,
                        } => {
                            let options = ScanOptions {
                                value_type,
                                range,
                                alignment,
                                map_filter: if map_filter.is_empty() {
                                    None
                                } else {
                                    Some(map_filter.as_str())
                                },
                                max_results,
                            };
                            let sender = event_tx.clone();
                            let outcome = first_scan(
                                &mut access,
                                &maps,
                                &options,
                                pattern.as_deref(),
                                |bytes| {
                                    let _ = sender.send(ScanEvent::Progress(bytes));
                                },
                            );
                            if event_tx
                                .send(ScanEvent::First(outcome.map_err(|error| error.to_string())))
                                .is_err()
                            {
                                return;
                            }
                        }
                        ScanCommand::Next {
                            candidates,
                            value_type,
                            filter,
                            exact,
                            max_results,
                        } => {
                            let outcome = next_scan(
                                &mut access,
                                &candidates,
                                value_type,
                                filter,
                                exact.as_deref(),
                                max_results,
                                |_| {},
                            );
                            if event_tx
                                .send(ScanEvent::Next(outcome.map_err(|error| error.to_string())))
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                }
            })
            .ok();
        Self { commands, events }
    }

    pub fn send(&self, command: ScanCommand) -> bool {
        self.commands.send(command).is_ok()
    }

    pub fn try_recv(&self) -> Option<ScanEvent> {
        self.events.try_recv().ok()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub address: u64,
    pub value_type: ValueType,
    pub value: String,
    pub description: String,
    #[serde(default)]
    pub frozen: bool,
}

pub fn table_path(pid: u32) -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| std::env::temp_dir().join("rtop-data"));
    base.join("rtop").join("memory").join(format!("{pid}.json"))
}

pub fn save_entries(pid: u32, entries: &[MemoryEntry]) -> Result<PathBuf> {
    let path = table_path(pid);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| Error::Command(format!("create {}: {error}", parent.display())))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let body = serde_json::to_string_pretty(entries)?;
    fs::write(&path, body)
        .map_err(|error| Error::Command(format!("write {}: {error}", path.display())))?;
    Ok(path)
}

pub fn load_entries(pid: u32) -> Result<Vec<MemoryEntry>> {
    let path = table_path(pid);
    let text = fs::read_to_string(&path)
        .map_err(|error| Error::NotFound(format!("{}: {error}", path.display())))?;
    let mut entries: Vec<MemoryEntry> = serde_json::from_str(&text)?;
    // Addresses are absolute and may belong to unrelated data after a restart.
    for entry in &mut entries {
        entry.frozen = false;
    }
    Ok(entries)
}
