//! Best-effort process activity stream from /proc.
//!
//! This is intentionally polling-based: it reports currently open regular
//! files, metadata changes on writable descriptors, current TCP/UDP
//! connections, and process-tree changes. It cannot observe transient
//! open/read/write syscalls without a privileged tracer; the optional deep
//! audit helper supplements file events on supported systems.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use crate::model::Snapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    FileOpen,
    FileRead,
    FileWrite,
    FileClose,
    Network,
    ProcessStart,
    ProcessExit,
    Service,
    Info,
}

impl ActivityKind {
    pub fn label(self, lang: crate::i18n::Lang) -> &'static str {
        match (self, lang) {
            (Self::FileOpen, crate::i18n::Lang::Zh) => "打开文件",
            (Self::FileRead, crate::i18n::Lang::Zh) => "读取文件",
            (Self::FileWrite, crate::i18n::Lang::Zh) => "写入/修改",
            (Self::FileClose, crate::i18n::Lang::Zh) => "关闭文件",
            (Self::Network, crate::i18n::Lang::Zh) => "网络连接",
            (Self::ProcessStart, crate::i18n::Lang::Zh) => "启动进程",
            (Self::ProcessExit, crate::i18n::Lang::Zh) => "退出进程",
            (Self::Service, crate::i18n::Lang::Zh) => "服务命令",
            (Self::Info, crate::i18n::Lang::Zh) => "提示",
            (Self::FileOpen, crate::i18n::Lang::En) => "file open",
            (Self::FileRead, crate::i18n::Lang::En) => "file read",
            (Self::FileWrite, crate::i18n::Lang::En) => "file write",
            (Self::FileClose, crate::i18n::Lang::En) => "file close",
            (Self::Network, crate::i18n::Lang::En) => "network",
            (Self::ProcessStart, crate::i18n::Lang::En) => "process start",
            (Self::ProcessExit, crate::i18n::Lang::En) => "process exit",
            (Self::Service, crate::i18n::Lang::En) => "service command",
            (Self::Info, crate::i18n::Lang::En) => "notice",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ActivityEvent {
    pub at: i64,
    pub kind: ActivityKind,
    pub pid: Option<u32>,
    pub detail: String,
    /// Structured path for file events (None for network/service events).
    pub path: Option<String>,
}

#[derive(Debug, Clone)]
struct FdState {
    path: PathBuf,
    access: u8,
    size: u64,
    modified: u64,
}

pub struct ActivityMonitor {
    pub target_pid: u32,
    pub target_name: String,
    pub events: Vec<ActivityEvent>,
    pub paused: bool,
    pub initialized: bool,
    pub open_files: usize,
    pub connections: usize,
    /// Currently open regular files, deduplicated by path (access 0=read, 1=write, 2=rw).
    pub active_files: Vec<(String, u8)>,
    /// Current sockets with real local/remote endpoints.
    pub current_connections: Vec<crate::model::ProcessConnection>,
    /// Content captured the first time a writable file was observed.
    pub baselines: HashMap<String, Vec<u8>>,
    known_fds: HashMap<(u32, i32), FdState>,
    known_connections: HashSet<String>,
    known_network_bytes: HashMap<String, (u64, u64)>,
    known_pids: HashSet<u32>,
    last_sample: Instant,
    last_denied: Option<Instant>,
    pub deep_output: Option<PathBuf>,
    deep_offset: u64,
    pub net_output: Option<PathBuf>,
    net_offset: u64,
    pub ebpf_output: Option<PathBuf>,
    ebpf_offset: u64,
    deep_terminal: Option<u32>,
    net_terminal: Option<u32>,
    ebpf_terminal: Option<u32>,
}

impl ActivityMonitor {
    pub fn new(target_pid: u32, target_name: String) -> Self {
        Self {
            target_pid,
            target_name,
            events: Vec::new(),
            paused: false,
            initialized: false,
            open_files: 0,
            connections: 0,
            active_files: Vec::new(),
            current_connections: Vec::new(),
            baselines: HashMap::new(),
            known_fds: HashMap::new(),
            known_connections: HashSet::new(),
            known_network_bytes: HashMap::new(),
            known_pids: HashSet::new(),
            last_sample: Instant::now(),
            last_denied: None,
            deep_output: None,
            deep_offset: 0,
            net_output: None,
            net_offset: 0,
            ebpf_output: None,
            ebpf_offset: 0,
            deep_terminal: None,
            net_terminal: None,
            ebpf_terminal: None,
        }
    }

    pub fn attach_ebpf(&mut self, path: PathBuf) {
        self.ebpf_output = Some(path.clone());
        self.ebpf_offset = 0;
        self.push(
            ActivityKind::Info,
            Some(self.target_pid),
            format!("eBPF syscall 审计已请求（sudo）：{}", path.display()),
        );
    }

    pub fn ebpf_active(&self) -> bool {
        self.ebpf_output.is_some()
    }

    pub fn attach_netcap(&mut self, path: PathBuf) {
        self.net_output = Some(path.clone());
        self.net_offset = 0;
        self.push(
            ActivityKind::Info,
            Some(self.target_pid),
            format!("网络抓包审计已请求（sudo）：{}", path.display()),
        );
    }

    pub fn netcap_active(&self) -> bool {
        self.net_output.is_some()
    }

    pub fn attach_deep(&mut self, path: PathBuf) {
        self.deep_output = Some(path.clone());
        self.deep_offset = 0;
        self.push(
            ActivityKind::Info,
            Some(self.target_pid),
            format!("深度文件审计已请求（sudo）：{}", path.display()),
        );
    }

    pub fn set_deep_terminal(&mut self, pid: u32) {
        self.deep_terminal = Some(pid);
    }

    pub fn set_net_terminal(&mut self, pid: u32) {
        self.net_terminal = Some(pid);
    }

    pub fn set_ebpf_terminal(&mut self, pid: u32) {
        self.ebpf_terminal = Some(pid);
    }

    pub fn stop_helpers(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        let outputs: Vec<String> = [
            self.deep_output.clone(),
            self.net_output.clone(),
            self.ebpf_output.clone(),
        ]
        .into_iter()
        .flatten()
        .map(|path| path.display().to_string())
        .collect();
        #[cfg(target_os = "linux")]
        let mut stopped = false;
        #[cfg(not(target_os = "linux"))]
        let stopped = false;
        for pid in [self.deep_terminal, self.net_terminal, self.ebpf_terminal]
            .into_iter()
            .flatten()
        {
            #[cfg(unix)]
            {
                let rc = unsafe { libc::kill(pid as i32, libc::SIGTERM) };
                if rc == 0 {
                    stopped = true;
                }
            }
            #[cfg(not(unix))]
            {
                let _ = pid;
            }
        }
        self.deep_terminal = None;
        self.net_terminal = None;
        self.ebpf_terminal = None;
        self.deep_output = None;
        self.net_output = None;
        self.ebpf_output = None;
        #[cfg(target_os = "linux")]
        for output in outputs {
            // The terminal is normally enough (PTY SIGHUP), but a root helper
            // can survive if the emulator detaches. The sudo timestamp is warm
            // from the authorization window; -n never prompts unexpectedly.
            let _ = std::process::Command::new("sudo")
                .args(["-n", "pkill", "-TERM", "-f", &output])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        stopped
    }

    pub fn deep_active(&self) -> bool {
        self.deep_output.is_some()
    }

    fn poll_deep(&mut self) {
        let Some(path) = self.deep_output.clone() else {
            return;
        };
        let Ok(mut file) = fs::File::open(&path) else {
            return;
        };
        if file.seek(SeekFrom::Start(self.deep_offset)).is_err() {
            return;
        }
        let mut text = String::new();
        if file.read_to_string(&mut text).is_err() {
            return;
        }
        let consumed = text.len();
        for line in text.lines() {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let wire_kind = value.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            if wire_kind == "ready" {
                self.push(
                    ActivityKind::Info,
                    Some(self.target_pid),
                    "权限已获取，深度文件审计运行中".into(),
                );
                continue;
            }
            let kind = match wire_kind {
                "open" => ActivityKind::FileOpen,
                "read" => ActivityKind::FileRead,
                "write" => ActivityKind::FileWrite,
                "close" => ActivityKind::FileClose,
                _ => continue,
            };
            let pid = value.get("pid").and_then(|v| v.as_u64()).map(|v| v as u32);
            let path = value.get("path").and_then(|v| v.as_str()).unwrap_or("");
            if path.is_empty() {
                continue;
            }
            let label = match kind {
                ActivityKind::FileOpen => "深度打开",
                ActivityKind::FileRead => "深度读取",
                ActivityKind::FileWrite => "深度写入",
                ActivityKind::FileClose => "深度关闭",
                _ => "深度事件",
            };
            self.push_file(kind, pid, path, format!("{label} · {path}"));
        }
        self.deep_offset = self.deep_offset.saturating_add(consumed as u64);
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    fn push(&mut self, kind: ActivityKind, pid: Option<u32>, detail: String) {
        self.events.insert(
            0,
            ActivityEvent {
                at: crate::timefmt::now(),
                kind,
                pid,
                detail,
                path: None,
            },
        );
        if self.events.len() > 1000 {
            self.events.truncate(1000);
        }
    }

    fn push_file(&mut self, kind: ActivityKind, pid: Option<u32>, path: &str, detail: String) {
        self.events.insert(
            0,
            ActivityEvent {
                at: crate::timefmt::now(),
                kind,
                pid,
                detail,
                path: Some(path.to_string()),
            },
        );
        if self.events.len() > 1000 {
            self.events.truncate(1000);
        }
    }

    fn family(&self, snapshot: &Snapshot) -> Vec<(u32, String)> {
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for process in &snapshot.processes {
            if let Some(parent) = process.parent_pid {
                children.entry(parent).or_default().push(process.pid);
            }
        }
        let mut out = Vec::new();
        let mut stack = vec![self.target_pid];
        let mut seen = HashSet::new();
        while let Some(pid) = stack.pop() {
            if !seen.insert(pid) {
                continue;
            }
            let name = snapshot
                .process(pid)
                .map(|process| process.name.clone())
                .unwrap_or_else(|| {
                    if pid == self.target_pid {
                        self.target_name.clone()
                    } else {
                        String::new()
                    }
                });
            out.push((pid, name));
            if let Some(list) = children.get(&pid) {
                stack.extend(list.iter().copied());
            }
        }
        out.sort_unstable_by_key(|(pid, _)| *pid);
        out
    }

    pub fn sample_now(&mut self, snapshot: &Snapshot) {
        self.last_sample = Instant::now();
        self.sample(snapshot);
    }

    pub fn tick(&mut self, snapshot: &Snapshot) {
        self.poll_deep();
        self.poll_netcap();
        self.poll_ebpf();
        if self.paused || self.last_sample.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_sample = Instant::now();
        self.sample(snapshot);
    }

    fn sample(&mut self, snapshot: &Snapshot) {
        let family = self.family(snapshot);
        let pids: HashSet<u32> = family.iter().map(|(pid, _)| *pid).collect();
        let mut current_fds = HashMap::new();
        let mut current_connections = HashSet::new();
        let mut connection_records = Vec::new();

        for (pid, name) in &family {
            self.scan_fds(*pid, &mut current_fds);
            let connections = crate::collect::process_connections(*pid);
            for connection in connections {
                connection_records.push(connection.clone());
                let key = format!(
                    "{pid}|{}|{}|{}|{}",
                    connection.protocol, connection.local, connection.remote, connection.state
                );
                if !current_connections.contains(&key) {
                    current_connections.insert(key.clone());
                }
                if self.initialized && !self.known_connections.contains(&key) {
                    self.push(
                        ActivityKind::Network,
                        Some(*pid),
                        format!(
                            "{} {} → {} [{}]",
                            connection.protocol.to_uppercase(),
                            connection.local,
                            connection.remote,
                            connection.state
                        ),
                    );
                }
            }
            if self.initialized && !self.known_pids.contains(pid) {
                let command = snapshot
                    .process(*pid)
                    .map(|process| process.command_line().to_string())
                    .unwrap_or_else(|| name.clone());
                self.push(
                    ActivityKind::ProcessStart,
                    Some(*pid),
                    format!("{name}: {command}"),
                );
                if is_service_command(&command) {
                    self.push(
                        ActivityKind::Service,
                        Some(*pid),
                        format!("systemd 操作: {command}"),
                    );
                }
            }
        }

        self.capture_baselines(&current_fds);
        self.scan_network_bytes(&pids);

        if self.initialized {
            let removed: Vec<((u32, i32), FdState)> = self
                .known_fds
                .iter()
                .filter(|(key, _)| !current_fds.contains_key(*key))
                .map(|(key, state)| (*key, state.clone()))
                .collect();
            for (key, state) in removed {
                self.push_file(
                    ActivityKind::FileClose,
                    Some(key.0),
                    &state.path.display().to_string(),
                    format!("fd {} {}", key.1, state.path.display()),
                );
                if state.access != 0
                    && let Some(meta) = stat_path(&state.path)
                    && (meta.0 != state.size || meta.1 != state.modified)
                {
                    self.push(
                        ActivityKind::FileWrite,
                        Some(key.0),
                        format!(
                            "{} → {}（关闭时检测）",
                            state.path.display(),
                            crate::util::human_bytes(meta.0)
                        ),
                    );
                }
            }
        }
        for (key, state) in &current_fds {
            match self.known_fds.get(key) {
                None if self.initialized => {
                    let access = match state.access {
                        1 => "写入",
                        2 => "读写",
                        _ => "读取",
                    };
                    self.push_file(
                        ActivityKind::FileOpen,
                        Some(key.0),
                        &state.path.display().to_string(),
                        format!("fd {} · {access} · {}", key.1, state.path.display()),
                    );
                }
                Some(old)
                    if state.access != 0
                        && (state.size != old.size || state.modified != old.modified) =>
                {
                    self.push_file(
                        ActivityKind::FileWrite,
                        Some(key.0),
                        &state.path.display().to_string(),
                        format!(
                            "{} · {} → {}",
                            state.path.display(),
                            crate::util::human_bytes(old.size),
                            crate::util::human_bytes(state.size)
                        ),
                    );
                }
                _ => {}
            }
        }

        if self.initialized {
            let exited: Vec<u32> = self
                .known_pids
                .iter()
                .filter(|pid| !pids.contains(*pid))
                .copied()
                .collect();
            for pid in exited {
                self.push(
                    ActivityKind::ProcessExit,
                    Some(pid),
                    format!("PID {pid} 退出"),
                );
            }
            let closed: Vec<String> = self
                .known_connections
                .iter()
                .filter(|key| !current_connections.contains(*key))
                .cloned()
                .collect();
            for key in closed {
                self.push(
                    ActivityKind::Network,
                    None,
                    format!("连接关闭: {}", key.splitn(3, '|').nth(2).unwrap_or(&key)),
                );
            }
        }

        self.open_files = current_fds.len();
        self.connections = current_connections.len();
        let mut active: Vec<(String, u8)> = current_fds
            .values()
            .map(|state| (state.path.display().to_string(), state.access))
            .collect();
        active.sort();
        active.dedup();
        self.active_files = active;
        self.current_connections = connection_records;
        self.known_fds = current_fds;
        self.known_connections = current_connections;
        self.known_pids = pids;
        self.initialized = true;
    }

    fn poll_ebpf(&mut self) {
        let Some(path) = self.ebpf_output.clone() else {
            return;
        };
        let Ok(mut file) = fs::File::open(&path) else {
            return;
        };
        if file.seek(SeekFrom::Start(self.ebpf_offset)).is_err() {
            return;
        }
        let mut text = String::new();
        if file.read_to_string(&mut text).is_err() {
            return;
        }
        let consumed = text.len();
        for line in text.lines() {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let pid = value
                .get("pid")
                .and_then(|value| value.as_u64())
                .map(|value| value as u32);
            let path = value
                .get("path")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let arg = value
                .get("arg")
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            let wire_kind = value.get("kind").and_then(|value| value.as_str());
            if wire_kind == Some("ready") {
                self.push(
                    ActivityKind::Info,
                    Some(self.target_pid),
                    "权限已获取，eBPF syscall 审计运行中".into(),
                );
                continue;
            }
            let (kind, detail) = match wire_kind {
                Some("open") => (ActivityKind::FileOpen, format!("eBPF 打开 · {path}")),
                Some("exec") => (ActivityKind::ProcessStart, format!("eBPF 执行 · {path}")),
                Some("connect") => (ActivityKind::Network, format!("eBPF connect · fd {arg}")),
                _ => continue,
            };
            if matches!(
                kind,
                ActivityKind::FileOpen
                    | ActivityKind::FileRead
                    | ActivityKind::FileWrite
                    | ActivityKind::FileClose
            ) {
                self.push_file(kind, pid, path, detail);
            } else {
                self.push(kind, pid, detail);
            }
        }
        self.ebpf_offset = self.ebpf_offset.saturating_add(consumed as u64);
    }

    fn poll_netcap(&mut self) {
        let Some(path) = self.net_output.clone() else {
            return;
        };
        let Ok(mut file) = fs::File::open(&path) else {
            return;
        };
        if file.seek(SeekFrom::Start(self.net_offset)).is_err() {
            return;
        }
        let mut text = String::new();
        if file.read_to_string(&mut text).is_err() {
            return;
        }
        let consumed = text.len();
        for line in text.lines() {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let kind = value
                .get("kind")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let host = value
                .get("host")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let remote = value
                .get("remote")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let pid = value
                .get("pid")
                .and_then(|value| value.as_u64())
                .map(|value| value as u32);
            if host.is_empty() {
                continue;
            }
            let detail = match kind {
                "dns" => format!("DNS 查询 {host} → {remote}"),
                "sni" => format!("TLS SNI {host} → {remote}"),
                "http" => format!("HTTP Host {host} → {remote}"),
                _ => continue,
            };
            self.push(ActivityKind::Network, pid, detail);
        }
        self.net_offset = self.net_offset.saturating_add(consumed as u64);
    }

    fn capture_baselines(&mut self, current: &HashMap<(u32, i32), FdState>) {
        const MAX_FILE: usize = 256 * 1024;
        const MAX_TOTAL: usize = 32 * 1024 * 1024;
        const MAX_FILES: usize = 1024;
        if self.baselines.len() >= MAX_FILES {
            return;
        }
        let mut total: usize = self.baselines.values().map(Vec::len).sum();
        for state in current.values() {
            if state.access == 0 {
                continue;
            }
            let path = state.path.display().to_string();
            if self.baselines.contains_key(&path) || state.size > MAX_FILE as u64 {
                continue;
            }
            if total >= MAX_TOTAL {
                break;
            }
            if let Ok(data) = fs::read(&state.path)
                && data.len() <= MAX_FILE
            {
                total = total.saturating_add(data.len());
                self.baselines.insert(path, data);
            }
        }
    }

    fn scan_network_bytes(&mut self, pids: &HashSet<u32>) {
        let sockets = crate::netdiag::tcp_sockets();
        if sockets.is_empty() {
            self.known_network_bytes.clear();
            return;
        }
        let inode_pid = socket_inode_pids(pids);
        let mut current = HashMap::new();
        for socket in sockets {
            let Some(pid) = inode_pid.get(&socket.inode).copied() else {
                continue;
            };
            if !pids.contains(&pid) {
                continue;
            }
            let key = format!("{pid}|{}|{}", socket.local, socket.remote);
            current.insert(key.clone(), (socket.bytes_sent, socket.bytes_received));
            if self.initialized
                && let Some((old_sent, old_received)) = self.known_network_bytes.get(&key)
            {
                let delta_sent = socket.bytes_sent.saturating_sub(*old_sent);
                let delta_received = socket.bytes_received.saturating_sub(*old_received);
                if delta_sent > 0 {
                    self.push(
                        ActivityKind::Network,
                        Some(pid),
                        format!(
                            "发送 {} → {}",
                            crate::util::human_bytes(delta_sent),
                            socket.remote
                        ),
                    );
                }
                if delta_received > 0 {
                    self.push(
                        ActivityKind::Network,
                        Some(pid),
                        format!(
                            "接收 {} ← {}",
                            crate::util::human_bytes(delta_received),
                            socket.remote
                        ),
                    );
                }
            }
        }
        self.known_network_bytes = current;
    }

    fn scan_fds(&mut self, pid: u32, out: &mut HashMap<(u32, i32), FdState>) {
        let base = PathBuf::from(format!("/proc/{pid}/fd"));
        let Ok(entries) = fs::read_dir(&base) else {
            if self
                .last_denied
                .is_none_or(|at| at.elapsed() > Duration::from_secs(30))
            {
                self.last_denied = Some(Instant::now());
                self.push(
                    ActivityKind::Info,
                    Some(pid),
                    format!("无法读取 {}/（权限或进程已退出）", base.display()),
                );
            }
            return;
        };
        for entry in entries.flatten() {
            let Some(fd) = entry.file_name().to_string_lossy().parse::<i32>().ok() else {
                continue;
            };
            let Ok(target) = fs::read_link(entry.path()) else {
                continue;
            };
            let Some(path) = target.to_str() else {
                continue;
            };
            if !path.starts_with('/') {
                continue;
            }
            let Some(metadata) = fs::metadata(path).ok().filter(|meta| meta.is_file()) else {
                continue;
            };
            let flags = fs::read_to_string(format!("/proc/{pid}/fdinfo/{fd}"))
                .ok()
                .and_then(|text| {
                    text.lines().find_map(|line| {
                        line.strip_prefix("flags:")
                            .map(|value| value.trim().to_string())
                    })
                })
                .and_then(|value| u32::from_str_radix(&value, 8).ok())
                .unwrap_or(0);
            let access = match flags & 0o3 {
                0 => 0,
                1 => 1,
                _ => 2,
            };
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs())
                .unwrap_or(0);
            out.insert(
                (pid, fd),
                FdState {
                    path: PathBuf::from(path),
                    access,
                    size: metadata.len(),
                    modified,
                },
            );
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "{} · {} 个打开文件 · {} 个连接 · {} 条事件",
            self.target_name,
            self.open_files,
            self.connections,
            self.events.len()
        ) + if self.deep_active() {
            " · 深度审计"
        } else {
            ""
        }
    }
}

fn socket_inode_pids(pids: &HashSet<u32>) -> HashMap<u64, u32> {
    let mut out = HashMap::new();
    for pid in pids {
        let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(target) = fs::read_link(entry.path()) else {
                continue;
            };
            let text = target.to_string_lossy();
            if let Some(inode) = text
                .strip_prefix("socket:[")
                .and_then(|rest| rest.trim_end_matches(']').parse::<u64>().ok())
            {
                out.entry(inode).or_insert(*pid);
            }
        }
    }
    out
}

fn stat_path(path: &std::path::Path) -> Option<(u64, u64)> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    Some((metadata.len(), modified))
}

impl Drop for ActivityMonitor {
    fn drop(&mut self) {
        self.stop_helpers();
    }
}

fn is_service_command(command: &str) -> bool {
    (command.contains("systemctl") || command.contains("service "))
        && (command.contains(" stop ")
            || command.contains(" start ")
            || command.contains(" restart ")
            || command.contains(" disable ")
            || command.contains(" enable "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn stop_helpers_terminates_terminal_process() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let mut monitor = ActivityMonitor::new(1, "test".into());
        monitor.set_deep_terminal(child.id());
        assert!(monitor.stop_helpers());
        let status = child.wait().unwrap();
        assert!(!status.success());
    }

    #[test]
    fn service_command_detection_requires_an_action() {
        assert!(is_service_command("/usr/bin/systemctl stop nginx.service"));
        assert!(is_service_command("systemctl restart sshd"));
        assert!(!is_service_command("systemctl status nginx.service"));
        assert!(!is_service_command("nginx -s stop"));
    }
}
