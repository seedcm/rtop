//! Watched-file operation details: paths, metadata and content diffs.

use std::path::{Path, PathBuf};

use crate::activity::{ActivityKind, ActivityMonitor};
use crate::files::{ContentDiff, content_diff_bytes};

#[derive(Debug, Clone)]
pub struct FileMeta {
    pub size: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub user: String,
    pub group: String,
    pub modified: i64,
    pub accessed: i64,
    pub changed: i64,
    pub inode: u64,
    pub links: u64,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub readonly: bool,
}

impl FileMeta {
    pub fn read(path: &Path) -> Option<Self> {
        let link_meta = std::fs::symlink_metadata(path).ok()?;
        let meta = std::fs::metadata(path).unwrap_or_else(|_| link_meta.clone());
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let uid = meta.uid();
            let gid = meta.gid();
            Some(Self {
                size: meta.size(),
                mode: meta.mode(),
                uid,
                gid,
                user: lookup_user(uid).unwrap_or_else(|| uid.to_string()),
                group: lookup_group(gid).unwrap_or_else(|| gid.to_string()),
                modified,
                accessed: meta.atime(),
                changed: meta.ctime(),
                inode: meta.ino(),
                links: meta.nlink(),
                is_dir: meta.is_dir(),
                is_symlink: link_meta.file_type().is_symlink(),
                readonly: meta.permissions().readonly(),
            })
        }
        #[cfg(not(unix))]
        {
            Some(Self {
                size: meta.len(),
                mode: 0,
                uid: 0,
                gid: 0,
                user: String::new(),
                group: String::new(),
                modified,
                accessed: modified,
                changed: modified,
                inode: 0,
                links: 1,
                is_dir: meta.is_dir(),
                is_symlink: link_meta.file_type().is_symlink(),
                readonly: meta.permissions().readonly(),
            })
        }
    }

    pub fn mode_string(&self) -> String {
        format!("{:04o}", self.mode & 0o7777)
    }

    pub fn kind_label(&self) -> &'static str {
        if self.is_symlink {
            "符号链接"
        } else if self.is_dir {
            "目录"
        } else {
            "文件"
        }
    }

    pub fn attributes(&self) -> String {
        format!(
            "{} · {} · inode {} · links {}{}",
            self.kind_label(),
            if self.readonly { "只读" } else { "可写" },
            self.inode,
            self.links,
            if self.is_symlink { " · 链接" } else { "" }
        )
    }
}

#[derive(Debug, Clone)]
pub struct FileOpEntry {
    pub at: i64,
    pub kind: ActivityKind,
    pub path: PathBuf,
    pub meta: Option<FileMeta>,
    pub baseline: Option<Vec<u8>>,
}

impl FileOpEntry {
    pub fn operation(&self, lang: crate::i18n::Lang) -> &'static str {
        match self.kind {
            ActivityKind::FileWrite => match lang {
                crate::i18n::Lang::Zh => "修改/写入",
                crate::i18n::Lang::En => "write",
            },
            ActivityKind::FileClose => match lang {
                crate::i18n::Lang::Zh => "关闭",
                crate::i18n::Lang::En => "close",
            },
            ActivityKind::FileRead => match lang {
                crate::i18n::Lang::Zh => "读取",
                crate::i18n::Lang::En => "read",
            },
            _ => match lang {
                crate::i18n::Lang::Zh => "打开",
                crate::i18n::Lang::En => "open",
            },
        }
    }
}

#[derive(Debug)]
pub struct FileOpsState {
    pub entries: Vec<FileOpEntry>,
    pub selected: usize,
    pub content: Option<ContentDiff>,
    pub content_scroll: usize,
    pub error: String,
}

impl FileOpsState {
    pub fn open(activity: &ActivityMonitor, _lang: crate::i18n::Lang) -> Self {
        let mut entries = Vec::new();
        let mut seen_paths = std::collections::HashSet::new();
        for event in &activity.events {
            let Some(path) = event.path.as_ref() else {
                continue;
            };
            if !matches!(
                event.kind,
                ActivityKind::FileOpen
                    | ActivityKind::FileRead
                    | ActivityKind::FileWrite
                    | ActivityKind::FileClose
            ) {
                continue;
            }
            seen_paths.insert(path.clone());
            entries.push(FileOpEntry {
                at: event.at,
                kind: event.kind,
                path: PathBuf::from(path),
                meta: FileMeta::read(Path::new(path)),
                baseline: activity.baselines.get(path).cloned(),
            });
        }
        for (path, access) in &activity.active_files {
            if seen_paths.contains(path) {
                continue;
            }
            entries.push(FileOpEntry {
                at: crate::timefmt::now(),
                kind: if *access == 0 {
                    ActivityKind::FileRead
                } else {
                    ActivityKind::FileWrite
                },
                path: PathBuf::from(path),
                meta: FileMeta::read(Path::new(path)),
                baseline: activity.baselines.get(path).cloned(),
            });
        }
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.at));
        entries.truncate(300);
        Self {
            entries,
            selected: 0,
            content: None,
            content_scroll: 0,
            error: String::new(),
        }
    }

    pub fn selected_entry(&self) -> Option<&FileOpEntry> {
        self.entries.get(self.selected)
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let next = (self.selected as isize + delta)
            .clamp(0, self.entries.len().saturating_sub(1) as isize);
        if next as usize != self.selected {
            self.selected = next as usize;
            self.content = None;
            self.content_scroll = 0;
        }
    }

    pub fn toggle_content(&mut self) {
        if self.content.is_some() {
            self.content = None;
            return;
        }
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let Some(meta) = &entry.meta else {
            return;
        };
        if meta.is_dir {
            self.error = "目录没有可显示的文本内容".into();
            return;
        }
        let Ok(current) = std::fs::read(&entry.path) else {
            self.error = "文件已不可读或已删除".into();
            return;
        };
        let note = if entry.baseline.is_some() {
            Some("基线为监视首次观察到的可写内容")
        } else {
            Some("监视开始前无内容基线；以下为当前内容")
        };
        let Some(baseline) = entry.baseline.as_deref() else {
            self.content = Some(current_content(&entry.path, &current, note));
            return;
        };
        self.content = Some(content_diff_bytes(
            &entry.path,
            Some(baseline),
            &current,
            note,
        ));
    }

    pub fn scroll_content(&mut self, delta: isize) {
        let max = self
            .content
            .as_ref()
            .map(|content| content.lines.len().saturating_sub(1))
            .unwrap_or(0);
        let next = (self.content_scroll as isize + delta).clamp(0, max as isize);
        self.content_scroll = next as usize;
    }
}

fn current_content(path: &Path, current: &[u8], note: Option<&str>) -> ContentDiff {
    if current.iter().take(8192).any(|byte| *byte == 0) {
        return ContentDiff {
            path: path.to_path_buf(),
            lines: vec![crate::files::ContentLine {
                kind: crate::files::ContentLineKind::Notice,
                text: "二进制文件，仅显示元数据/操作信息".into(),
            }],
            truncated: false,
        };
    }
    let text = String::from_utf8_lossy(current);
    let mut lines: Vec<crate::files::ContentLine> = text
        .lines()
        .take(2500)
        .map(|line| crate::files::ContentLine {
            kind: crate::files::ContentLineKind::Context,
            text: line.to_string(),
        })
        .collect();
    if let Some(note) = note {
        lines.insert(
            0,
            crate::files::ContentLine {
                kind: crate::files::ContentLineKind::Notice,
                text: note.to_string(),
            },
        );
    }
    ContentDiff {
        path: path.to_path_buf(),
        lines,
        truncated: text.lines().count() > 2500,
    }
}

#[cfg(unix)]
fn lookup_user(uid: u32) -> Option<String> {
    let text = std::fs::read_to_string("/etc/passwd").ok()?;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() > 2 && fields[2].parse::<u32>().ok() == Some(uid) {
            return Some(fields[0].to_string());
        }
    }
    None
}

#[cfg(unix)]
fn lookup_group(gid: u32) -> Option<String> {
    let text = std::fs::read_to_string("/etc/group").ok()?;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() > 2 && fields[2].parse::<u32>().ok() == Some(gid) {
            return Some(fields[0].to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::ActivityEvent;

    #[test]
    fn file_operation_uses_baseline_for_content_diff() {
        let path =
            std::env::temp_dir().join(format!("rtop-fileops-test-{}.txt", std::process::id()));
        std::fs::write(
            &path,
            b"one
two
",
        )
        .unwrap();
        let mut activity = ActivityMonitor::new(1, "test".into());
        let path_text = path.display().to_string();
        activity.baselines.insert(
            path_text.clone(),
            b"one
two
"
            .to_vec(),
        );
        activity.events.push(ActivityEvent {
            at: crate::timefmt::now(),
            kind: ActivityKind::FileWrite,
            pid: Some(1),
            detail: "write".into(),
            path: Some(path_text),
        });
        let mut state = FileOpsState::open(&activity, crate::i18n::Lang::Zh);
        assert_eq!(state.entries.len(), 1);
        std::fs::write(
            &path,
            b"one
changed
",
        )
        .unwrap();
        state.toggle_content();
        let content = state.content.as_ref().unwrap();
        assert!(content.lines.iter().any(|line| {
            line.kind == crate::files::ContentLineKind::Added && line.text == "changed"
        }));
        assert!(content.lines.iter().any(|line| {
            line.kind == crate::files::ContentLineKind::Removed && line.text == "two"
        }));
        let _ = std::fs::remove_file(path);
    }
}
