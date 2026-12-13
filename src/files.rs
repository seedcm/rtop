//! File browser and directory comparison workspace used from the disk module.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};

const MAX_SCAN_ENTRIES: usize = 20_000;
const MAX_SEARCH_RESULTS: usize = 500;
const MAX_DEPTH: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilePage {
    Browse,
    Diff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Deleted,
    Modified,
}

impl ChangeKind {
    pub fn label(self, lang: crate::i18n::Lang) -> &'static str {
        match (self, lang) {
            (Self::Added, crate::i18n::Lang::Zh) => "新增",
            (Self::Deleted, crate::i18n::Lang::Zh) => "删除",
            (Self::Modified, crate::i18n::Lang::Zh) => "修改",
            (Self::Added, crate::i18n::Lang::En) => "added",
            (Self::Deleted, crate::i18n::Lang::En) => "deleted",
            (Self::Modified, crate::i18n::Lang::En) => "modified",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileChange {
    pub path: PathBuf,
    pub kind: ChangeKind,
    pub old_size: Option<u64>,
    pub new_size: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Meta {
    is_dir: bool,
    size: u64,
    modified_secs: u64,
    modified_nanos: u32,
    mode: u32,
}

impl Meta {
    fn from_metadata(metadata: &fs::Metadata) -> Self {
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
            .unwrap_or_default();
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            metadata.permissions().mode() & 0o7777
        };
        #[cfg(not(unix))]
        let mode = 0;
        Self {
            is_dir: metadata.is_dir(),
            size: metadata.len(),
            modified_secs: modified.as_secs(),
            modified_nanos: modified.subsec_nanos(),
            mode,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DiffState {
    pub roots: Vec<PathBuf>,
    baseline: BTreeMap<PathBuf, Meta>,
    pub changes: Vec<FileChange>,
    pub running: bool,
    pub started: Instant,
    pub last_scan: Instant,
    pub max_changes: Option<usize>,
    pub max_secs: Option<u64>,
    pub stopped_reason: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PromptKind {
    Filter,
    Find,
    NewFile,
    NewDir,
    Rename,
    Chmod,
    MaxChanges,
    MaxSecs,
}

#[derive(Debug, Clone)]
struct Prompt {
    kind: PromptKind,
    input: String,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub size_approximate: bool,
    pub mode: u32,
    pub modified: Option<u64>,
}

impl FileEntry {
    fn from_path(path: PathBuf) -> Option<Self> {
        let metadata = fs::symlink_metadata(&path).ok()?;
        let name = path.file_name()?.to_string_lossy().into_owned();
        let mode = {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                metadata.permissions().mode() & 0o7777
            }
            #[cfg(not(unix))]
            {
                0
            }
        };
        Some(Self {
            path,
            name,
            is_dir: metadata.is_dir(),
            is_symlink: metadata.file_type().is_symlink(),
            size: metadata.len(),
            size_approximate: false,
            mode,
            modified: metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs()),
        })
    }
}

pub struct FileBrowser {
    pub cwd: PathBuf,
    entries: Vec<FileEntry>,
    filtered: Vec<FileEntry>,
    pub selected: usize,
    pub show_hidden: bool,
    pub filter: String,
    pub page: FilePage,
    prompt: Option<Prompt>,
    confirm_delete: Option<PathBuf>,
    pub root_mode: bool,
    pub status: String,
    pub diff: Option<DiffState>,
    search_results: Option<Vec<FileEntry>>,
    last_reload: Instant,
    pending_root: Option<Vec<String>>,
    pending_editor: Option<(PathBuf, bool)>,
    scope_roots: Vec<PathBuf>,
    dir_sizes: HashMap<PathBuf, (u64, bool, Instant)>,
    pub should_close: bool,
}

impl FileBrowser {
    pub fn open(start: impl Into<PathBuf>) -> Self {
        Self::open_scoped(start, Vec::new())
    }

    /// Open a browser constrained to the given roots. Used by locked popups so
    /// files outside the focused process's cwd/exe cannot be operated on.
    pub fn open_scoped(start: impl Into<PathBuf>, scopes: Vec<PathBuf>) -> Self {
        let scopes: Vec<PathBuf> = scopes
            .into_iter()
            .filter_map(|scope| fs::canonicalize(scope).ok())
            .collect();
        let start = start.into();
        let mut cwd = if start.is_dir() {
            fs::canonicalize(&start).unwrap_or(start)
        } else {
            start
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("/"))
        };
        if !scopes.is_empty() && !is_within(&cwd, &scopes) {
            cwd = scopes[0].clone();
        }
        let mut browser = Self {
            cwd,
            entries: Vec::new(),
            filtered: Vec::new(),
            selected: 0,
            show_hidden: true,
            filter: String::new(),
            page: FilePage::Browse,
            prompt: None,
            confirm_delete: None,
            root_mode: false,
            status: String::new(),
            diff: None,
            search_results: None,
            last_reload: Instant::now(),
            pending_root: None,
            pending_editor: None,
            scope_roots: scopes,
            dir_sizes: HashMap::new(),
            should_close: false,
        };
        browser.reload();
        browser
    }

    pub fn is_scoped(&self) -> bool {
        !self.scope_roots.is_empty()
    }

    fn allowed(&self, path: &Path) -> bool {
        self.scope_roots.is_empty() || is_within(path, &self.scope_roots)
    }

    pub fn search_results_active(&self) -> bool {
        self.search_results.is_some()
    }

    pub fn take_root_request(&mut self) -> Option<Vec<String>> {
        self.pending_root.take()
    }

    pub fn take_editor_request(&mut self) -> Option<(PathBuf, bool)> {
        self.pending_editor.take()
    }

    pub fn visible(&self) -> &[FileEntry] {
        if let Some(results) = &self.search_results {
            results
        } else {
            &self.filtered
        }
    }

    pub fn selected_entry(&self) -> Option<&FileEntry> {
        self.visible().get(self.selected)
    }

    fn set_status(&mut self, text: impl Into<String>) {
        self.status = text.into();
    }

    fn selection_clamp(&mut self) {
        self.selected = self.selected.min(self.visible().len().saturating_sub(1));
    }

    pub fn reload(&mut self) {
        if !self.allowed(&self.cwd) {
            self.status = "不允许访问锁定进程范围外的目录".to_string();
            self.entries.clear();
            self.filtered.clear();
            return;
        }
        match fs::read_dir(&self.cwd) {
            Ok(read_dir) => {
                self.entries = read_dir
                    .flatten()
                    .filter_map(|entry| FileEntry::from_path(entry.path()))
                    .collect();
                let dir_paths: Vec<PathBuf> = self
                    .entries
                    .iter()
                    .filter(|entry| entry.is_dir && !entry.is_symlink)
                    .map(|entry| entry.path.clone())
                    .collect();
                let mut sizes = HashMap::new();
                for path in dir_paths {
                    sizes.insert(path.clone(), self.directory_size(&path));
                }
                for entry in &mut self.entries {
                    if let Some((size, approximate)) = sizes.get(&entry.path) {
                        entry.size = *size;
                        entry.size_approximate = *approximate;
                    }
                }
                self.entries.sort_by(|a, b| {
                    b.is_dir
                        .cmp(&a.is_dir)
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
                self.apply_filter();
                self.set_status(format!("{} 项（目录大小为缓存估算）", self.entries.len()));
            }
            Err(error) => {
                self.entries.clear();
                self.filtered.clear();
                self.set_status(format!("无法读取 {}: {error}", self.cwd.display()));
            }
        }
        self.last_reload = Instant::now();
    }

    fn directory_size(&mut self, path: &Path) -> (u64, bool) {
        const TTL: Duration = Duration::from_secs(30);
        if let Some((size, approximate, at)) = self.dir_sizes.get(path)
            && at.elapsed() < TTL
        {
            return (*size, *approximate);
        }
        let (size, approximate) = compute_directory_size(path);
        self.dir_sizes
            .insert(path.to_path_buf(), (size, approximate, Instant::now()));
        (size, approximate)
    }

    fn apply_filter(&mut self) {
        let filter = self.filter.to_lowercase();
        self.filtered = self
            .entries
            .iter()
            .filter(|entry| self.show_hidden || !entry.name.starts_with('.'))
            .filter(|entry| filter.is_empty() || entry.name.to_lowercase().contains(&filter))
            .cloned()
            .collect();
        self.selection_clamp();
    }

    pub fn tick(&mut self) {
        if self.page == FilePage::Browse && self.last_reload.elapsed() >= Duration::from_secs(1) {
            self.reload();
        }
        if self.page == FilePage::Diff
            && self.diff.as_ref().is_some_and(|diff| diff.running)
            && self
                .diff
                .as_ref()
                .is_some_and(|diff| diff.last_scan.elapsed() >= Duration::from_secs(1))
        {
            self.refresh_diff();
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            self.should_close = true;
            return true;
        }
        if self.prompt.is_some() {
            self.handle_prompt_key(key);
            return false;
        }
        if self.confirm_delete.is_some() {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    if let Some(path) = self.confirm_delete.take() {
                        self.delete_path(&path);
                    }
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                    self.confirm_delete = None;
                }
                _ => {}
            }
            return false;
        }
        match self.page {
            FilePage::Browse => self.handle_browse_key(key),
            FilePage::Diff => self.handle_diff_key(key),
        }
        false
    }

    fn handle_browse_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.should_close = true,
            KeyCode::Esc => {
                if self.search_results.is_some() {
                    self.search_results = None;
                    self.selected = 0;
                } else if !self.filter.is_empty() {
                    self.filter.clear();
                    self.apply_filter();
                } else {
                    self.should_close = true;
                }
            }
            KeyCode::Tab => {
                if self.diff.is_none() {
                    self.start_diff();
                } else {
                    self.page = FilePage::Diff;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.selected = (self.selected + 1).min(self.visible().len().saturating_sub(1))
            }
            KeyCode::Char('g') => self.selected = 0,
            KeyCode::Char('G') => self.selected = self.visible().len().saturating_sub(1),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(20),
            KeyCode::PageDown => {
                self.selected = (self.selected + 20).min(self.visible().len().saturating_sub(1))
            }
            KeyCode::Enter | KeyCode::Right => self.enter_selected(),
            KeyCode::Backspace | KeyCode::Left => self.go_up(),
            KeyCode::Char('.') => {
                self.show_hidden = !self.show_hidden;
                self.apply_filter();
            }
            KeyCode::Char('R') => self.reload(),
            KeyCode::Char('S') => {
                self.root_mode = !self.root_mode;
                self.set_status(if self.root_mode {
                    "ROOT 模式：写操作会弹出 sudo 终端"
                } else {
                    "普通模式"
                });
            }
            KeyCode::Char('n') => self.start_prompt(PromptKind::NewFile, ""),
            KeyCode::Char('N') => self.start_prompt(PromptKind::NewDir, ""),
            KeyCode::Char('r') => {
                if self.selected_entry().is_some() {
                    self.start_prompt(PromptKind::Rename, "");
                }
            }
            KeyCode::Char('d') => {
                if let Some(entry) = self.selected_entry() {
                    self.confirm_delete = Some(entry.path.clone());
                }
            }
            KeyCode::Char('c') => {
                if let Some(_entry) = self.selected_entry() {
                    self.start_prompt(PromptKind::Chmod, "");
                }
            }
            KeyCode::Char('e') => {
                if let Some(entry) = self.selected_entry()
                    && !entry.is_dir
                {
                    if self.allowed(&entry.path) {
                        self.pending_editor = Some((entry.path.clone(), self.root_mode));
                    } else {
                        self.set_status("不允许编辑锁定进程范围外的文件");
                    }
                }
            }
            KeyCode::Char('/') => {
                let filter = self.filter.clone();
                self.start_prompt(PromptKind::Filter, &filter);
            }
            KeyCode::Char('a') => {
                if let Some(entry) = self.selected_entry().cloned() {
                    self.start_diff_path(entry.path);
                }
            }
            KeyCode::Char('F') => self.start_prompt(PromptKind::Find, ""),
            _ => {}
        }
    }

    fn handle_diff_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.should_close = true,
            KeyCode::Esc | KeyCode::Tab => self.page = FilePage::Browse,
            KeyCode::Char('s') => {
                if let Some(diff) = self.diff.as_mut() {
                    diff.running = !diff.running;
                    if diff.running {
                        diff.stopped_reason = None;
                        diff.last_scan = Instant::now();
                        self.refresh_diff();
                    } else {
                        diff.stopped_reason = Some("手动停止".into());
                    }
                }
            }
            KeyCode::Char('r') => self.refresh_diff(),
            KeyCode::Char('a') => {
                if let Some(diff) = self.diff.as_mut() {
                    if !diff.roots.contains(&self.cwd) {
                        let (extra, _) = snapshot(std::slice::from_ref(&self.cwd));
                        diff.baseline.extend(extra);
                        diff.roots.push(self.cwd.clone());
                        self.refresh_diff();
                    }
                } else {
                    self.start_diff();
                }
            }
            KeyCode::Char('c') => {
                if let Some(diff) = self.diff.as_mut() {
                    diff.baseline = snapshot(&diff.roots).0;
                    diff.changes.clear();
                    diff.running = true;
                    diff.started = Instant::now();
                    diff.stopped_reason = None;
                    diff.last_scan = Instant::now();
                }
            }
            KeyCode::Char('m') => self.start_prompt(PromptKind::MaxChanges, ""),
            KeyCode::Char('t') => self.start_prompt(PromptKind::MaxSecs, ""),
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                let len = self
                    .diff
                    .as_ref()
                    .map(|diff| diff.changes.len())
                    .unwrap_or(0);
                self.selected = (self.selected + 1).min(len.saturating_sub(1));
            }
            _ => {}
        }
    }

    fn start_prompt(&mut self, kind: PromptKind, initial: &str) {
        self.prompt = Some(Prompt {
            kind,
            input: initial.to_string(),
        });
    }

    fn handle_prompt_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.prompt = None,
            KeyCode::Enter => self.finish_prompt(),
            KeyCode::Backspace => {
                if let Some(prompt) = self.prompt.as_mut() {
                    prompt.input.pop();
                }
            }
            KeyCode::Char(ch) => {
                if let Some(prompt) = self.prompt.as_mut() {
                    prompt.input.push(ch);
                }
            }
            _ => {}
        }
    }

    fn finish_prompt(&mut self) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        match prompt.kind {
            PromptKind::Filter => {
                self.filter = prompt.input;
                self.apply_filter();
            }
            PromptKind::Find => {
                self.search_results = Some(find_recursive(&self.cwd, &prompt.input));
                self.selected = 0;
                self.set_status(format!("找到 {} 项", self.visible().len()));
            }
            PromptKind::NewFile => self.create_path(&prompt.input, false),
            PromptKind::NewDir => self.create_path(&prompt.input, true),
            PromptKind::Rename => self.rename_selected(&prompt.input),
            PromptKind::Chmod => self.chmod_selected(&prompt.input),
            PromptKind::MaxChanges => {
                if let Some(diff) = self.diff.as_mut() {
                    diff.max_changes = prompt.input.trim().parse::<usize>().ok();
                }
            }
            PromptKind::MaxSecs => {
                if let Some(diff) = self.diff.as_mut() {
                    diff.max_secs = prompt.input.trim().parse::<u64>().ok();
                }
            }
        }
    }

    fn enter_selected(&mut self) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        if !self.allowed(&entry.path) {
            self.set_status("不允许访问锁定进程范围外的路径");
            return;
        }
        if entry.is_dir && !entry.is_symlink {
            self.cwd = entry.path;
            self.filter.clear();
            self.search_results = None;
            self.selected = 0;
            self.reload();
        } else {
            self.set_status(format!("{} · {} 字节", entry.name, entry.size));
        }
    }

    fn go_up(&mut self) {
        if self.search_results.is_some() {
            self.search_results = None;
            self.selected = 0;
            return;
        }
        if let Some(parent) = self.cwd.parent() {
            if !self.allowed(parent) {
                self.set_status("不允许离开锁定进程范围");
                return;
            }
            self.cwd = parent.to_path_buf();
            self.filter.clear();
            self.selected = 0;
            self.reload();
        }
    }

    fn target_path(&self, name: &str) -> Option<PathBuf> {
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return None;
        }
        let path = self.cwd.join(name);
        if self.allowed(&path) {
            Some(path)
        } else {
            None
        }
    }

    fn create_path(&mut self, name: &str, directory: bool) {
        let Some(path) = self.target_path(name) else {
            self.set_status("文件名不能为空或包含 /");
            return;
        };
        if self.root_mode {
            let command = if directory { "mkdir" } else { "touch" };
            self.pending_root = Some(vec![
                "file".into(),
                command.into(),
                path.display().to_string(),
            ]);
            self.set_status("已请求 root 创建，密码窗口即将打开");
        } else if directory {
            match fs::create_dir(&path) {
                Ok(()) => self.reload(),
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    self.pending_root = Some(vec![
                        "file".into(),
                        "mkdir".into(),
                        path.display().to_string(),
                    ]);
                    self.set_status("权限不足，已请求 sudo 创建目录");
                }
                Err(error) => self.set_status(format!("创建目录失败: {error}")),
            }
        } else {
            match fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
            {
                Ok(_) => self.reload(),
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    self.pending_root = Some(vec![
                        "file".into(),
                        "touch".into(),
                        path.display().to_string(),
                    ]);
                    self.set_status("权限不足，已请求 sudo 创建文件");
                }
                Err(error) => self.set_status(format!("创建文件失败: {error}")),
            }
        }
    }

    fn rename_selected(&mut self, name: &str) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        if !self.allowed(&entry.path) {
            self.set_status("不允许修改锁定进程范围外的路径");
            return;
        }
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            self.set_status("新名称不能为空或包含 /");
            return;
        }
        let target = if self.search_results.is_some() {
            entry
                .path
                .parent()
                .map(|parent| parent.join(name))
                .unwrap_or_else(|| self.cwd.join(name))
        } else {
            self.cwd.join(name)
        };
        if !self.allowed(&target) {
            self.set_status("不允许把文件移出锁定进程范围");
            return;
        }
        if self.root_mode {
            self.pending_root = Some(vec![
                "file".into(),
                "mv".into(),
                entry.path.display().to_string(),
                target.display().to_string(),
            ]);
            self.set_status("已请求 root 重命名");
        } else {
            match fs::rename(&entry.path, &target) {
                Ok(()) => self.reload(),
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    self.pending_root = Some(vec![
                        "file".into(),
                        "mv".into(),
                        entry.path.display().to_string(),
                        target.display().to_string(),
                    ]);
                    self.set_status("权限不足，已请求 sudo 重命名");
                }
                Err(error) => self.set_status(format!("重命名失败: {error}")),
            }
        }
    }

    fn chmod_selected(&mut self, mode: &str) {
        let Some(entry) = self.selected_entry().cloned() else {
            return;
        };
        if !self.allowed(&entry.path) {
            self.set_status("不允许修改锁定进程范围外的权限");
            return;
        }
        let Ok(mode) = u32::from_str_radix(mode.trim(), 8) else {
            self.set_status("权限必须是八进制，例如 644");
            return;
        };
        if mode > 0o7777 {
            self.set_status("权限超出 07777");
            return;
        }
        if self.root_mode {
            self.pending_root = Some(vec![
                "file".into(),
                "chmod".into(),
                format!("{mode:o}"),
                entry.path.display().to_string(),
            ]);
            self.set_status("已请求 root 修改权限");
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                match fs::set_permissions(&entry.path, fs::Permissions::from_mode(mode)) {
                    Ok(()) => self.reload(),
                    Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                        self.pending_root = Some(vec![
                            "file".into(),
                            "chmod".into(),
                            format!("{mode:o}"),
                            entry.path.display().to_string(),
                        ]);
                        self.set_status("权限不足，已请求 sudo 修改权限");
                    }
                    Err(error) => self.set_status(format!("修改权限失败: {error}")),
                }
            }
            #[cfg(not(unix))]
            self.set_status("当前平台不支持 chmod");
        }
    }

    fn delete_path(&mut self, path: &Path) {
        if !self.allowed(path) {
            self.set_status("不允许删除锁定进程范围外的路径");
            return;
        }
        if self.root_mode {
            self.pending_root = Some(vec![
                "file".into(),
                "rm".into(),
                "--yes".into(),
                path.display().to_string(),
            ]);
            self.set_status("已请求 root 删除");
            return;
        }
        let metadata = fs::symlink_metadata(path);
        let result = if metadata
            .as_ref()
            .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
        {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        };
        match result {
            Ok(()) => self.reload(),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                self.pending_root = Some(vec![
                    "file".into(),
                    "rm".into(),
                    "--yes".into(),
                    path.display().to_string(),
                ]);
                self.set_status("权限不足，已请求 sudo 删除");
            }
            Err(error) => self.set_status(format!("删除失败: {error}")),
        }
    }

    fn start_diff(&mut self) {
        self.start_diff_path(self.cwd.clone());
    }

    fn start_diff_path(&mut self, root: PathBuf) {
        if !self.allowed(&root) {
            self.set_status("不允许对照锁定进程范围外的路径");
            return;
        }
        let (baseline, truncated) = snapshot(std::slice::from_ref(&root));
        self.diff = Some(DiffState {
            roots: vec![root],
            baseline,
            changes: Vec::new(),
            running: true,
            started: Instant::now(),
            last_scan: Instant::now(),
            max_changes: None,
            max_secs: None,
            stopped_reason: None,
            truncated,
        });
        self.page = FilePage::Diff;
        self.selected = 0;
        self.set_status("文件对照已启动；Tab 返回文件浏览，s 停止/继续");
    }

    pub fn refresh_diff(&mut self) {
        let Some(diff) = self.diff.as_mut() else {
            return;
        };
        let (current, truncated) = snapshot(&diff.roots);
        let mut changes = Vec::new();
        for (path, meta) in &current {
            match diff.baseline.get(path) {
                None => changes.push(FileChange {
                    path: path.clone(),
                    kind: ChangeKind::Added,
                    old_size: None,
                    new_size: Some(meta.size),
                }),
                Some(old) if old != meta => changes.push(FileChange {
                    path: path.clone(),
                    kind: ChangeKind::Modified,
                    old_size: Some(old.size),
                    new_size: Some(meta.size),
                }),
                _ => {}
            }
        }
        for (path, meta) in &diff.baseline {
            if !current.contains_key(path) {
                changes.push(FileChange {
                    path: path.clone(),
                    kind: ChangeKind::Deleted,
                    old_size: Some(meta.size),
                    new_size: None,
                });
            }
        }
        changes.sort_by(|a, b| a.path.to_string_lossy().cmp(&b.path.to_string_lossy()));
        diff.changes = changes;
        diff.truncated = truncated;
        diff.last_scan = Instant::now();
        let mut stop = None;
        if let Some(max) = diff.max_changes
            && diff.changes.len() >= max
        {
            stop = Some(format!("达到变化上限 {max}"));
        }
        if let Some(max) = diff.max_secs
            && diff.started.elapsed() >= Duration::from_secs(max)
        {
            stop = Some(format!("达到记录时长 {max}s"));
        }
        if let Some(reason) = stop {
            diff.running = false;
            diff.stopped_reason = Some(reason);
        }
        let change_count = diff.changes.len();
        if self.page == FilePage::Diff {
            self.selected = self.selected.min(change_count.saturating_sub(1));
        } else {
            self.selection_clamp();
        }
    }

    pub fn prompt_text(&self) -> Option<String> {
        self.prompt.as_ref().map(|prompt| {
            let label = match prompt.kind {
                PromptKind::Filter => "过滤",
                PromptKind::Find => "查找名称",
                PromptKind::NewFile => "新文件名",
                PromptKind::NewDir => "新目录名",
                PromptKind::Rename => "新名称",
                PromptKind::Chmod => "八进制权限",
                PromptKind::MaxChanges => "变化上限",
                PromptKind::MaxSecs => "秒数上限",
            };
            format!("{label}: {}", prompt.input)
        })
    }

    pub fn confirm_text(&self) -> Option<String> {
        self.confirm_delete
            .as_ref()
            .map(|path| format!("删除 {} ?  y/Enter 确认 · n/Esc 取消", path.display()))
    }
}

fn compute_directory_size(root: &Path) -> (u64, bool) {
    const MAX_ENTRIES: usize = 8_000;
    const MAX_DEPTH: usize = 12;
    const BUDGET: Duration = Duration::from_millis(15);
    let started = Instant::now();
    let mut bytes = 0u64;
    let mut visited = 0usize;
    let mut approximate = false;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((path, depth)) = stack.pop() {
        if visited >= MAX_ENTRIES || depth > MAX_DEPTH || started.elapsed() >= BUDGET {
            approximate = true;
            break;
        }
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            approximate = true;
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            let Ok(entries) = fs::read_dir(&path) else {
                approximate = true;
                continue;
            };
            for entry in entries.flatten() {
                visited += 1;
                if visited >= MAX_ENTRIES || started.elapsed() >= BUDGET {
                    approximate = true;
                    break;
                }
                stack.push((entry.path(), depth + 1));
            }
        } else {
            bytes = bytes.saturating_add(metadata.len());
        }
    }
    (bytes, approximate)
}

fn find_recursive(root: &Path, query: &str) -> Vec<FileEntry> {
    let query = query.to_lowercase();
    let mut results = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if results.len() >= MAX_SEARCH_RESULTS || depth > MAX_DEPTH {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if should_skip(&path) {
                continue;
            }
            let Some(file) = FileEntry::from_path(path.clone()) else {
                continue;
            };
            if !query.is_empty() && file.name.to_lowercase().contains(&query) {
                results.push(file.clone());
                if results.len() >= MAX_SEARCH_RESULTS {
                    break;
                }
            }
            if file.is_dir && !file.is_symlink {
                stack.push((path, depth + 1));
            }
        }
    }
    results.sort_by(|a, b| a.path.cmp(&b.path));
    results
}

fn is_within(path: &Path, roots: &[PathBuf]) -> bool {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    roots.iter().any(|root| {
        let root = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        resolved == root || resolved.starts_with(&root)
    })
}

fn should_skip(path: &Path) -> bool {
    matches!(
        path.to_string_lossy().as_ref(),
        "/proc" | "/sys" | "/dev" | "/run" | "/proc/" | "/sys/" | "/dev/" | "/run/"
    )
}

fn snapshot(roots: &[PathBuf]) -> (BTreeMap<PathBuf, Meta>, bool) {
    let mut out = BTreeMap::new();
    let mut truncated = false;
    for root in roots {
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((path, depth)) = stack.pop() {
            if out.len() >= MAX_SCAN_ENTRIES {
                truncated = true;
                break;
            }
            if should_skip(&path) {
                continue;
            }
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            out.insert(path.clone(), Meta::from_metadata(&metadata));
            if metadata.is_dir() && !metadata.file_type().is_symlink() {
                if depth >= MAX_DEPTH {
                    truncated = true;
                    continue;
                }
                if let Ok(entries) = fs::read_dir(&path) {
                    for entry in entries.flatten() {
                        stack.push((entry.path(), depth + 1));
                    }
                }
            }
        }
    }
    (out, truncated)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileDiffExport {
    pub path: String,
    pub kind: String,
    pub old_size: Option<u64>,
    pub new_size: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "rtop-files-{tag}-{}-{}",
            std::process::id(),
            crate::timefmt::now()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn diff_detects_added_modified_and_deleted_files() {
        let dir = temp_dir("diff");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        fs::write(&a, b"one").unwrap();
        let mut browser = FileBrowser::open(&dir);
        browser.start_diff();
        fs::write(&a, b"one plus more").unwrap();
        fs::write(&b, b"new").unwrap();
        browser.refresh_diff();
        let diff = browser.diff.as_ref().unwrap();
        assert!(
            diff.changes
                .iter()
                .any(|change| { change.path == a && change.kind == ChangeKind::Modified })
        );
        assert!(
            diff.changes
                .iter()
                .any(|change| { change.path == b && change.kind == ChangeKind::Added })
        );
        fs::remove_file(&a).unwrap();
        browser.refresh_diff();
        let diff = browser.diff.as_ref().unwrap();
        assert!(
            diff.changes
                .iter()
                .any(|change| { change.path == a && change.kind == ChangeKind::Deleted })
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn directory_sizes_and_hidden_files_are_visible() {
        let dir = temp_dir("sizes-hidden");
        let sub = dir.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("payload.bin"), vec![0u8; 4096]).unwrap();
        fs::write(dir.join(".hidden-file"), b"hidden").unwrap();
        let (size, _) = compute_directory_size(&dir);
        assert!(size >= 4096);
        let browser = FileBrowser::open(&dir);
        assert!(browser.show_hidden);
        assert!(
            browser
                .visible()
                .iter()
                .any(|entry| entry.name == ".hidden-file")
        );
        let sub_entry = browser
            .visible()
            .iter()
            .find(|entry| entry.name == "sub")
            .unwrap();
        assert!(sub_entry.size >= 4096);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scoped_browser_rejects_outside_paths() {
        let scope = temp_dir("scope");
        let outside = temp_dir("outside");
        fs::write(outside.join("secret"), b"x").unwrap();
        let mut browser = FileBrowser::open_scoped(&outside, vec![scope.clone()]);
        assert_eq!(
            browser.cwd,
            fs::canonicalize(&scope).unwrap_or(scope.clone())
        );
        browser.go_up();
        assert_eq!(
            browser.cwd,
            fs::canonicalize(&scope).unwrap_or(scope.clone())
        );
        browser.start_diff_path(outside.clone());
        assert!(browser.diff.is_none());
        let _ = fs::remove_dir_all(&scope);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn recursive_find_and_browser_navigation_work() {
        let dir = temp_dir("find");
        fs::create_dir_all(dir.join("nested")).unwrap();
        fs::write(dir.join("nested").join("target.txt"), b"x").unwrap();
        let results = find_recursive(&dir, "target");
        assert_eq!(results.len(), 1);
        assert!(results[0].path.ends_with("nested/target.txt"));
        let mut browser = FileBrowser::open(&dir);
        assert!(!browser.visible().is_empty());
        browser.selected = 0;
        let _ = fs::remove_dir_all(&dir);
    }
}
