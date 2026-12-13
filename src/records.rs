//! Persistent activity/file-operation record exports.

use std::path::{Path, PathBuf};

use crate::activity::ActivityMonitor;
use crate::error::{Error, Result};
use crate::fileops::FileOpsState;
use crate::timefmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordKind {
    Activity,
    FileOps,
    FileChanges,
}

impl RecordKind {
    pub fn stem(self) -> &'static str {
        match self {
            Self::Activity => "activity",
            Self::FileOps => "fileops",
            Self::FileChanges => "filechanges",
        }
    }
}

pub fn default_path(kind: RecordKind, pid: u32) -> Result<PathBuf> {
    let base = if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
        PathBuf::from(data)
    } else if let Some(home) = std::env::var_os("HOME") {
        PathBuf::from(home).join(".local").join("share")
    } else {
        std::env::temp_dir()
    };
    let dir = base.join("rtop").join("records");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join(format!("{}-{}-{}.json", kind.stem(), pid, timefmt::now())))
}

pub fn resolve_path(kind: RecordKind, pid: u32, requested: Option<&Path>) -> Result<PathBuf> {
    let path = match requested {
        Some(path) if path.is_dir() => path.join(
            default_path(kind, pid)?
                .file_name()
                .map(|name| name.to_os_string())
                .unwrap_or_else(|| "rtop-record.json".into()),
        ),
        Some(path) => path.to_path_buf(),
        None => default_path(kind, pid)?,
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(path)
}

pub fn save_activity(activity: &ActivityMonitor, path: &Path) -> Result<()> {
    let events: Vec<_> = activity
        .events
        .iter()
        .map(|event| {
            serde_json::json!({
                "at": event.at,
                "time": timefmt::format_ts(event.at),
                "kind": format!("{:?}", event.kind),
                "pid": event.pid,
                "path": event.path,
                "detail": event.detail,
            })
        })
        .collect();
    let files: Vec<_> = activity
        .active_files
        .iter()
        .map(|(path, access)| serde_json::json!({"path": path, "access": access}))
        .collect();
    let value = serde_json::json!({
        "schema": 1,
        "kind": "activity",
        "generated_at": timefmt::now(),
        "generated": timefmt::format_ts(timefmt::now()),
        "target_pid": activity.target_pid,
        "target_name": activity.target_name,
        "events": events,
        "active_files": files,
        "connections": activity.current_connections,
    });
    let text = serde_json::to_string_pretty(&value)?;
    std::fs::write(path, text)?;
    Ok(())
}

pub fn save_file_changes(monitor: &crate::filemon::GlobalFileMonitor, path: &Path) -> Result<()> {
    let events: Vec<_> = monitor
        .events
        .iter()
        .map(|event| {
            serde_json::json!({
                "at": event.at,
                "time": timefmt::format_ts(event.at),
                "kind": format!("{:?}", event.kind),
                "operation": event.kind.label(crate::i18n::Lang::Zh),
                "pid": event.pid,
                "app": event.app,
                "process": event.process,
                "path": event.path,
                "name": event.name,
                "size": event.size,
                "is_dir": event.is_dir,
            })
        })
        .collect();
    let value = serde_json::json!({
        "schema": 1,
        "kind": "filechanges",
        "generated_at": timefmt::now(),
        "generated": timefmt::format_ts(timefmt::now()),
        "events": events,
    });
    std::fs::write(path, serde_json::to_string_pretty(&value)?)?;
    Ok(())
}

pub fn save_fileops(state: &FileOpsState, activity: &ActivityMonitor, path: &Path) -> Result<()> {
    let entries: Vec<_> = state
        .entries
        .iter()
        .map(|entry| {
            let meta = entry.meta.as_ref().map(|meta| {
                serde_json::json!({
                    "size": meta.size,
                    "mode": meta.mode_string(),
                    "uid": meta.uid,
                    "gid": meta.gid,
                    "user": meta.user,
                    "group": meta.group,
                    "modified": meta.modified,
                    "accessed": meta.accessed,
                    "changed": meta.changed,
                    "inode": meta.inode,
                    "links": meta.links,
                    "type": meta.kind_label(),
                    "readonly": meta.readonly,
                    "is_symlink": meta.is_symlink,
                })
            });
            let current = std::fs::read(&entry.path)
                .ok()
                .filter(|data| {
                    data.len() <= 256 * 1024 && !data.iter().take(8192).any(|byte| *byte == 0)
                })
                .map(|data| String::from_utf8_lossy(&data).into_owned());
            serde_json::json!({
                "at": entry.at,
                "time": timefmt::format_ts(entry.at),
                "operation": format!("{:?}", entry.kind),
                "path": entry.path,
                "meta": meta,
                "baseline_bytes": entry.baseline.as_ref().map(Vec::len),
                "current_text": current,
            })
        })
        .collect();
    let value = serde_json::json!({
        "schema": 1,
        "kind": "fileops",
        "generated_at": timefmt::now(),
        "generated": timefmt::format_ts(timefmt::now()),
        "target_pid": activity.target_pid,
        "target_name": activity.target_name,
        "entries": entries,
    });
    std::fs::write(path, serde_json::to_string_pretty(&value)?)?;
    Ok(())
}

pub fn save(
    kind: RecordKind,
    activity: &ActivityMonitor,
    fileops: Option<&FileOpsState>,
    path: &Path,
) -> Result<()> {
    match kind {
        RecordKind::Activity => save_activity(activity, path),
        RecordKind::FileOps => {
            let state = fileops.ok_or_else(|| Error::invalid("no file operation records"))?;
            save_fileops(state, activity, path)
        }
        RecordKind::FileChanges => Err(Error::invalid("file changes require the global monitor")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_changes_record_is_written_as_json() {
        let path =
            std::env::temp_dir().join(format!("rtop-filechanges-{}.json", std::process::id()));
        let mut monitor = crate::filemon::GlobalFileMonitor::new();
        monitor.events.push(crate::filemon::GlobalFileEvent {
            at: timefmt::now(),
            kind: crate::filemon::GlobalFileKind::Create,
            pid: 7,
            app: "demo".into(),
            process: "demo-proc".into(),
            path: "/tmp/demo.txt".into(),
            name: "demo.txt".into(),
            size: 12,
            is_dir: false,
        });
        save_file_changes(&monitor, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"process\": \"demo-proc\""));
        assert!(text.contains("demo.txt"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn activity_record_is_written_as_json() {
        let path = std::env::temp_dir().join(format!("rtop-record-{}.json", std::process::id()));
        let mut activity = ActivityMonitor::new(42, "demo".into());
        activity.events.push(crate::activity::ActivityEvent {
            at: timefmt::now(),
            kind: crate::activity::ActivityKind::Info,
            pid: Some(42),
            detail: "hello".into(),
            path: None,
        });
        save_activity(&activity, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"target_pid\": 42"));
        assert!(text.contains("hello"));
        let _ = std::fs::remove_file(path);
    }
}
