//! Best-effort global file activity for the Disks section when no process is
//! being watched. Scans process fd tables; no root and no external tools.

use std::collections::{HashMap, HashSet};
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::model::Snapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalFileKind {
    Create,
    Modify,
    Read,
    Write,
    Close,
}

impl GlobalFileKind {
    pub fn label(self, lang: crate::i18n::Lang) -> &'static str {
        match (self, lang) {
            (Self::Create, crate::i18n::Lang::Zh) => "创建",
            (Self::Modify, crate::i18n::Lang::Zh) => "修改",
            (Self::Read, crate::i18n::Lang::Zh) => "读取",
            (Self::Write, crate::i18n::Lang::Zh) => "写入",
            (Self::Close, crate::i18n::Lang::Zh) => "关闭",
            (Self::Create, crate::i18n::Lang::En) => "create",
            (Self::Modify, crate::i18n::Lang::En) => "modify",
            (Self::Read, crate::i18n::Lang::En) => "read",
            (Self::Write, crate::i18n::Lang::En) => "write",
            (Self::Close, crate::i18n::Lang::En) => "close",
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlobalFileEvent {
    pub at: i64,
    pub kind: GlobalFileKind,
    pub pid: u32,
    pub app: String,
    pub process: String,
    pub path: String,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone)]
struct FdState {
    path: String,
    access: u8,
    size: u64,
    modified: u64,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct GlobalFileMonitor {
    pub events: Vec<GlobalFileEvent>,
    known_fds: HashMap<(u32, i32), FdState>,
    known_paths: HashSet<String>,
    started_at: i64,
    last_sample: Instant,
    initialized: bool,
}

impl Default for GlobalFileMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalFileMonitor {
    pub fn new() -> Self {
        Self {
            events: Vec::new(),
            known_fds: HashMap::new(),
            known_paths: HashSet::new(),
            started_at: crate::timefmt::now(),
            last_sample: Instant::now(),
            initialized: false,
        }
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }

    pub fn tick(&mut self, snapshot: &Snapshot) {
        if self.last_sample.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_sample = Instant::now();
        self.sample(snapshot);
    }

    #[cfg(target_os = "linux")]
    fn sample(&mut self, snapshot: &Snapshot) {
        use std::os::unix::fs::MetadataExt;

        let mut current: HashMap<(u32, i32), FdState> = HashMap::new();
        let Ok(proc_entries) = std::fs::read_dir("/proc") else {
            return;
        };
        let mut scanned = 0;
        for entry in proc_entries.flatten() {
            if scanned >= 500 {
                break;
            }
            let Some(pid) = entry.file_name().to_string_lossy().parse::<u32>().ok() else {
                continue;
            };
            let fd_dir = PathBuf::from(format!("/proc/{pid}/fd"));
            let Ok(fds) = std::fs::read_dir(fd_dir) else {
                continue;
            };
            scanned += 1;
            for fd_entry in fds.flatten().take(512) {
                let Some(fd) = fd_entry.file_name().to_string_lossy().parse::<i32>().ok() else {
                    continue;
                };
                let Ok(target) = std::fs::read_link(fd_entry.path()) else {
                    continue;
                };
                let Some(path) = target.to_str() else {
                    continue;
                };
                if !path.starts_with('/')
                    || matches!(path, "/proc" | "/sys" | "/dev" | "/run")
                    || path.starts_with("/proc/")
                    || path.starts_with("/sys/")
                    || path.starts_with("/dev/")
                    || path.starts_with("/run/")
                {
                    continue;
                }
                let Ok(meta) = std::fs::metadata(path) else {
                    continue;
                };
                if !meta.is_file() && !meta.is_dir() {
                    continue;
                }
                let flags = std::fs::read_to_string(format!("/proc/{pid}/fdinfo/{fd}"))
                    .ok()
                    .and_then(|text| {
                        text.lines().find_map(|line| {
                            line.strip_prefix("flags:")
                                .map(|value| value.trim().to_string())
                        })
                    })
                    .and_then(|value| u32::from_str_radix(&value, 8).ok())
                    .unwrap_or(0);
                let access = match flags & 3 {
                    0 => 0,
                    1 => 1,
                    _ => 2,
                };
                let modified = meta.mtime().max(0) as u64;
                current.insert(
                    (pid, fd),
                    FdState {
                        path: path.to_string(),
                        access,
                        size: meta.size(),
                        modified,
                    },
                );
            }
        }

        if self.initialized {
            let mut events = Vec::new();
            for (key, state) in &current {
                match self.known_fds.get(key) {
                    None => {
                        let first_path = self.known_paths.insert(state.path.clone());
                        let created = std::fs::metadata(&state.path)
                            .ok()
                            .and_then(|meta| meta.created().ok())
                            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|duration| duration.as_secs() as i64)
                            .unwrap_or(state.modified as i64);
                        let kind = if first_path && created >= self.started_at.saturating_sub(2) {
                            GlobalFileKind::Create
                        } else if state.access == 0 {
                            GlobalFileKind::Read
                        } else {
                            GlobalFileKind::Write
                        };
                        events.push((*key, state.clone(), kind));
                    }
                    Some(old)
                        if state.access != 0
                            && (state.size != old.size || state.modified != old.modified) =>
                    {
                        events.push((*key, state.clone(), GlobalFileKind::Modify));
                    }
                    _ => {}
                }
            }
            for (pid, state, kind) in events {
                self.push(snapshot, pid.0, kind, &state.path, state.size);
            }
        } else {
            for state in current.values() {
                self.known_paths.insert(state.path.clone());
            }
        }
        self.known_fds = current;
        self.initialized = true;
        if self.events.len() > 800 {
            self.events.truncate(800);
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn sample(&mut self, _snapshot: &Snapshot) {}

    #[cfg(target_os = "linux")]
    fn push(&mut self, snapshot: &Snapshot, pid: u32, kind: GlobalFileKind, path: &str, size: u64) {
        let process = snapshot
            .process(pid)
            .map(|process| process.name.clone())
            .or_else(|| {
                std::fs::read_to_string(format!("/proc/{pid}/comm"))
                    .ok()
                    .map(|name| name.trim().to_string())
            })
            .unwrap_or_else(|| pid.to_string());
        let app = snapshot
            .windows
            .get(&pid)
            .map(|window| {
                if !window.app.is_empty() {
                    window.app.clone()
                } else {
                    window.class.clone()
                }
            })
            .filter(|app| !app.is_empty())
            .unwrap_or_else(|| process.clone());
        let name = std::path::Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        let is_dir = std::fs::metadata(path)
            .map(|meta| meta.is_dir())
            .unwrap_or(false);
        self.events.insert(
            0,
            GlobalFileEvent {
                at: crate::timefmt::now(),
                kind,
                pid,
                app,
                process,
                path: path.to_string(),
                name,
                size,
                is_dir,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::GlobalFileKind;

    #[test]
    fn global_file_operation_labels_are_bilingual() {
        assert_eq!(GlobalFileKind::Create.label(crate::i18n::Lang::Zh), "创建");
        assert_eq!(
            GlobalFileKind::Modify.label(crate::i18n::Lang::En),
            "modify"
        );
        assert_eq!(GlobalFileKind::Read.label(crate::i18n::Lang::Zh), "读取");
        assert_eq!(GlobalFileKind::Write.label(crate::i18n::Lang::En), "write");
    }
}
