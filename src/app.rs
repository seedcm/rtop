//! TUI application state: sections, selection, guided commands, actions and
//! mouse/keyboard handling. Rendering lives in [\`crate::ui\`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;

use crate::actions::{self, ActionMessage, ServiceAction, Signal};
use crate::collect::{CollectOptions, Collector};
use crate::commands::{self, Command as PaletteCommand};
use crate::config::Config;
use crate::desktop;
use crate::diskops::{self, Filesystem};
use crate::error::Result;
use crate::export::{self, ExportFormat};
use crate::i18n::{Lang, tr};
use crate::memory_view::MemoryState;
use crate::model::{
    DiskInfo, FocusInfo, GpuInfo, LockedFocus, ProcessConnection, ProcessInfo, Section,
    ServiceInfo, ServiceScope, Snapshot,
};
use crate::netops;
use crate::partops;
use crate::util::{self, ProcessSort};

/// Active modal layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaneFocus {
    #[default]
    List,
    Detail,
    Context,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Palette,
    Filter,
    Help,
    ActionMenu,
    Confirm,
    Export,
    Text,
    Input,
    Memory,
    Instances,
    Files,
    Activity,
    Privilege,
    FileOps,
}

/// Severity of a footer toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub level: ToastLevel,
    pub at: Instant,
}

impl Toast {
    fn visible(&self) -> bool {
        self.at.elapsed() < Duration::from_secs(10)
    }
}

/// A single editable line with a character cursor (CJK safe).
#[derive(Debug, Clone, Default)]
pub struct TextInput {
    pub value: String,
    /// Cursor position in characters, not bytes.
    pub cursor: usize,
}

impl TextInput {
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        let cursor = value.chars().count();
        Self { value, cursor }
    }

    pub fn set(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.cursor = self.value.chars().count();
    }

    fn chars(&self) -> Vec<char> {
        self.value.chars().collect()
    }

    fn commit(&mut self, chars: Vec<char>) {
        self.value = chars.into_iter().collect();
        if self.cursor > self.value.chars().count() {
            self.cursor = self.value.chars().count();
        }
    }

    pub fn insert(&mut self, ch: char) {
        let mut chars = self.chars();
        let cursor = self.cursor.min(chars.len());
        chars.insert(cursor, ch);
        self.cursor = cursor + 1;
        self.commit(chars);
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let mut chars = self.chars();
        let cursor = self.cursor.min(chars.len());
        chars.remove(cursor - 1);
        self.cursor = cursor - 1;
        self.commit(chars);
    }

    pub fn delete(&mut self) {
        let mut chars = self.chars();
        if self.cursor >= chars.len() {
            return;
        }
        chars.remove(self.cursor);
        self.commit(chars);
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.value.chars().count());
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.chars().count();
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    /// Handle a basic editing key. Returns false if the key is not an edit.
    pub fn handle_key(&mut self, key: &KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if matches!(key.code, KeyCode::Char('u') | KeyCode::Char('U')) {
                self.clear();
                return true;
            }
            return false;
        }
        match key.code {
            KeyCode::Char(ch) => {
                self.insert(ch);
                true
            }
            KeyCode::Backspace => {
                self.backspace();
                true
            }
            KeyCode::Delete => {
                self.delete();
                true
            }
            KeyCode::Left => {
                self.move_left();
                true
            }
            KeyCode::Right => {
                self.move_right();
                true
            }
            KeyCode::Home => {
                self.home();
                true
            }
            KeyCode::End => {
                self.end();
                true
            }
            _ => false,
        }
    }

    /// Render \`value\` with the cursor cell for single-line inputs.
    pub fn display_with_cursor(&self) -> String {
        let chars = self.chars();
        let cursor = self.cursor.min(chars.len());
        let mut out = String::new();
        for (index, ch) in chars.iter().enumerate() {
            if index == cursor {
                out.push('▏');
            }
            out.push(*ch);
        }
        if cursor == chars.len() {
            out.push('▏');
        }
        out
    }
}

/// Actions reachable from the guided popup.
#[derive(Debug, Clone)]
pub enum MenuAction {
    Pending(PendingKind),
    Palette(String),
    Watch(Option<u32>),
    ToggleFollow,
    SetSection(Section),
    DiskImage(String),
    Memory,
    Files(PathBuf),
    ViewPath(PathBuf),
    OpenPath(PathBuf),
    EditPath(PathBuf),
    OpenDefault(PathBuf),
    OpenWith(PathBuf, String),
    ChooseApp(PathBuf, crate::apps::AppPurpose),
    NetworkCapture(u32),
    ProcessDetail(u32),
    SudoCheck,
}

#[derive(Debug, Clone)]
pub struct MenuChoice {
    pub label: String,
    pub description: String,
    pub action: MenuAction,
}

#[derive(Debug, Clone)]
pub struct MenuState {
    pub title: String,
    pub choices: Vec<MenuChoice>,
    pub index: usize,
}

/// A mutation waiting for confirmation.
#[derive(Debug, Clone)]
pub enum PendingKind {
    Signal {
        pid: u32,
        signal: Signal,
        process_name: String,
    },
    Nice {
        pid: u32,
        nice: i32,
        process_name: String,
    },
    Affinity {
        pid: u32,
        cpus: Vec<usize>,
        process_name: String,
    },
    Service {
        name: String,
        action: ServiceAction,
        scope: ServiceScope,
    },
    SysctlSet {
        key: String,
        value: String,
    },
    DiskMount {
        device: String,
        label: String,
    },
    DiskUnmount {
        device: String,
        label: String,
    },
    DiskFormat {
        device: String,
        filesystem: String,
        label: Option<String>,
        device_label: String,
    },
    DiskDd {
        device: String,
        image: String,
        device_label: String,
    },
    RootRtop {
        args: Vec<String>,
        description: String,
    },
    CloseInstance {
        pid: u32,
        label: String,
    },
    DeletePath {
        path: String,
        is_dir: bool,
    },
    ExecutePath {
        path: String,
    },
}

#[derive(Debug, Clone)]
pub enum InputPurpose {
    DiskImage {
        device: String,
        label: String,
    },
    SaveRecords {
        kind: crate::records::RecordKind,
        return_mode: Mode,
    },
}

#[derive(Debug, Clone)]
pub struct PendingAction {
    pub kind: PendingKind,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct ConfirmState {
    pub action: PendingAction,
}

#[derive(Debug, Clone, Default)]
pub struct TextModal {
    pub title: String,
    pub lines: Vec<String>,
    pub scroll: usize,
}

/// Clickable regions recorded during rendering.
#[derive(Debug, Clone, Default)]
pub struct HitAreas {
    pub tabs: Vec<(Rect, Section)>,
    pub rows: Option<Rect>,
    pub row_offset: usize,
    pub row_count: usize,
}

impl HitAreas {
    pub fn clear(&mut self) {
        self.tabs.clear();
        self.rows = None;
        self.row_offset = 0;
        self.row_count = 0;
    }
}

/// Everything the UI needs.
/// Background sampler request: collection options plus a one-shot cache reset.
#[derive(Debug, Clone)]
pub struct SamplerRequest {
    pub options: CollectOptions,
    pub invalidate_services: bool,
}

#[derive(Debug)]
pub struct SamplerResult {
    pub snapshot: Snapshot,
    pub elapsed: Duration,
}

/// Channels to a dedicated sampling thread. The UI never blocks on /proc,
/// NVML or hwmon again.
#[derive(Debug)]
pub struct SamplerHandle {
    pub requests: Sender<SamplerRequest>,
    pub results: Receiver<SamplerResult>,
}

#[derive(Debug, Clone)]
pub struct AppScope {
    pub root_pid: u32,
    pub app: String,
}

pub struct App {
    pub snapshot: Snapshot,
    pub config: Config,
    pub lang: Lang,
    pub dark: bool,
    pub section: Section,
    pub mode: Mode,
    pub detail: bool,
    pub file_change_detail: bool,
    pub detail_scroll: usize,
    pub detail_actions: Vec<MenuChoice>,
    pub detail_action_index: usize,
    pub pane: PaneFocus,
    pub context_scroll: usize,
    pub selected: usize,
    pub scroll: usize,
    pub list_height: usize,
    pub hit: HitAreas,

    pub process_filter: String,
    /// When set, the process list is narrowed to the application tree rooted
    /// at root_pid; Enter/w enters it, Esc leaves it.
    pub app_scope: Option<AppScope>,
    pub service_filter: String,
    pub sort: ProcessSort,
    pub sort_desc: bool,
    pub process_view: Vec<ProcessInfo>,
    pub service_view: Vec<ServiceInfo>,
    /// TCP/UDP sockets of the locked process (empty when unlocked).
    pub connections: Vec<ProcessConnection>,
    /// PCI addresses of GPUs used by the locked process family.
    pub locked_gpu_pci: Vec<String>,

    pub palette_input: TextInput,
    pub palette_selected: usize,
    pub input: TextInput,
    pub input_title: String,
    pub input_purpose: Option<InputPurpose>,
    pub filter_input: TextInput,
    filter_backup: String,

    pub menu: Option<MenuState>,
    pub menu_return_mode: Option<Mode>,
    pub confirm: Option<ConfirmState>,
    pub export_index: usize,
    pub text_modal: Option<TextModal>,
    pub text_return_mode: Option<Mode>,
    pub help_scroll: usize,

    pub toast: Option<Toast>,
    pub paused: bool,
    pub interval_ms: u64,
    pub watched_pid: Option<u32>,
    /// Keep the watched row selected and scrolled into view across refreshes
    /// until the user starts navigating manually.
    pub pin_watch_selection: bool,
    pub follow_focus: bool,
    /// When present, this panel is pinned to the focus process captured before
    /// the popup opened.
    pub locked: Option<LockedFocus>,
    /// Terminal emulator hosting this TUI; never a useful follow target.
    pub terminal_pid: Option<u32>,
    pub history_cpu: VecDeque<f32>,
    pub history_mem: VecDeque<f32>,
    pub last_refresh: Instant,
    pub last_sample_ms: u128,
    pub should_quit: bool,
    pub force_services: bool,
    pub desktop_enabled: bool,
    pub collector: Option<Collector>,
    pub sampler: Option<SamplerHandle>,
    pub collecting: bool,
    pub memory: Option<MemoryState>,
    pub network_details: Option<netops::NetworkDetails>,
    pub instance: Option<crate::instances::InstanceGuard>,
    pub files: Option<crate::files::FileBrowser>,
    pub fileops: Option<crate::fileops::FileOpsState>,
    pub activity: Option<crate::activity::ActivityMonitor>,
    /// Persistent sampler for the watched PID; feeds Disks/Network/Services/
    /// Hardware context panes without opening the Activity overlay.
    pub watch_activity: Option<crate::activity::ActivityMonitor>,
    pub file_changes: crate::filemon::GlobalFileMonitor,
    pub file_changes_selected: usize,
    pub net_records: Vec<crate::netactivity::NetActivityRecord>,
    pub net_view: Vec<crate::netactivity::NetActivityRecord>,
    pub net_filter: String,
    pub net_sort: crate::netactivity::NetSort,
    pub net_sort_desc: bool,
    pub net_selected: usize,
    pub network_detail: bool,
    pub net_capture_terminals: Vec<u32>,
    pub activity_scroll: usize,
    pub privilege: Option<crate::privilege::PrivilegeReport>,
    pub action_return_mode: Option<Mode>,
    pub instances: Vec<crate::instances::InstanceRecord>,
    pub instance_selected: usize,
    pub instances_loaded: Instant,
    /// Keep asking the background sampler for fresh data after a root action.
    pub refresh_burst_until: Option<Instant>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("section", &self.section)
            .field("mode", &self.mode)
            .field("selected", &self.selected)
            .field("processes", &self.process_view.len())
            .finish()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        #[cfg(unix)]
        for pid in &self.net_capture_terminals {
            unsafe {
                libc::kill(*pid as i32, libc::SIGTERM);
            }
        }
    }
}

impl App {
    pub fn new(snapshot: Snapshot, config: Config, collector: Option<Collector>) -> Self {
        let lang = config.lang();
        let dark = config.dark_mode();
        let interval_ms = config.refresh_ms;
        let watched_pid = config.watch_pid;
        let follow_focus = config.follow_focus;
        let mut app = Self {
            snapshot,
            config,
            lang,
            dark,
            section: Section::Overview,
            mode: Mode::Normal,
            detail: false,
            file_change_detail: false,
            detail_scroll: 0,
            detail_actions: Vec::new(),
            detail_action_index: 0,
            pane: PaneFocus::List,
            context_scroll: 0,
            selected: 0,
            scroll: 0,
            list_height: 10,
            hit: HitAreas::default(),
            process_filter: String::new(),
            app_scope: None,
            service_filter: String::new(),
            sort: ProcessSort::Cpu,
            sort_desc: true,
            process_view: Vec::new(),
            service_view: Vec::new(),
            connections: Vec::new(),
            locked_gpu_pci: Vec::new(),
            palette_input: TextInput::default(),
            palette_selected: 0,
            input: TextInput::default(),
            input_title: String::new(),
            input_purpose: None,
            filter_input: TextInput::default(),
            filter_backup: String::new(),
            menu: None,
            menu_return_mode: None,
            confirm: None,
            export_index: 0,
            text_modal: None,
            text_return_mode: None,
            help_scroll: 0,
            toast: None,
            paused: false,
            interval_ms,
            watched_pid,
            pin_watch_selection: false,
            follow_focus,
            locked: None,
            terminal_pid: crate::focus::terminal_ancestor(),
            history_cpu: VecDeque::new(),
            history_mem: VecDeque::new(),
            last_refresh: Instant::now(),
            last_sample_ms: 0,
            should_quit: false,
            force_services: false,
            desktop_enabled: false,
            collector,
            sampler: None,
            collecting: false,
            memory: None,
            network_details: None,
            instance: None,
            files: None,
            fileops: None,
            activity: None,
            watch_activity: None,
            file_changes: crate::filemon::GlobalFileMonitor::new(),
            file_changes_selected: 0,
            net_records: Vec::new(),
            net_view: Vec::new(),
            net_filter: String::new(),
            net_sort: crate::netactivity::NetSort::Time,
            net_sort_desc: true,
            net_selected: 0,
            network_detail: false,
            net_capture_terminals: Vec::new(),
            activity_scroll: 0,
            privilege: None,
            action_return_mode: None,
            instances: Vec::new(),
            instance_selected: 0,
            instances_loaded: Instant::now(),
            refresh_burst_until: None,
        };
        app.rebuild_views();
        app.push_history();
        app.toast_info(app.section_guide(Section::Overview));
        app
    }

    pub fn attach_sampler(&mut self, sampler: SamplerHandle) {
        self.sampler = Some(sampler);
    }

    fn usable_focus_pid(&self) -> Option<u32> {
        let pid = self.snapshot.focus.as_ref()?.pid?;
        if Some(pid) == self.terminal_pid {
            None
        } else {
            Some(pid)
        }
    }

    fn collect_options(&self) -> CollectOptions {
        CollectOptions {
            processes: true,
            services: true,
            include_kernel_threads: self.config.show_kernel_threads,
            process_limit: self.config.process_limit,
            lang: self.lang,
        }
    }

    /// Pin this app to a process captured before the popup opened.
    pub fn lock_focus(&mut self, locked: LockedFocus) {
        let pid = locked.pid;
        let label = locked.label();
        self.watched_pid = Some(pid);
        self.follow_focus = false;
        self.config.follow_focus = false;
        self.config.watch_pid = Some(pid);
        self.locked = Some(locked);
        self.detail = true;
        self.refresh_locked_process_data();
        self.rebuild_views();
        if let Some(index) = self
            .process_view
            .iter()
            .position(|process| process.pid == pid)
        {
            self.selected = index;
        } else {
            self.selected = 0;
        }
        self.toast_info(format!(
            "{}: {label}",
            tr(
                self.lang,
                "面板已锁定焦点进程",
                "Panel locked to focus process"
            )
        ));
    }

    pub fn is_locked(&self) -> bool {
        self.locked.is_some()
    }

    pub fn open_memory(&mut self) {
        let Some(locked) = &self.locked else {
            self.toast_warn(tr(
                self.lang,
                "请先在焦点窗口上呼出锁定面板，再打开内存编辑",
                "Open a locked panel first, then open the memory editor",
            ));
            return;
        };
        let name = self
            .snapshot
            .process(locked.pid)
            .map(|process| process.name.clone())
            .unwrap_or_else(|| locked.app.clone());
        self.memory = Some(MemoryState::open(locked.pid, name));
        self.mode = Mode::Memory;
        self.toast_warn(tr(
            self.lang,
            "内存修改可能导致目标进程崩溃；写入前请确认地址与类型",
            "Memory edits can crash the target process; verify address and type",
        ));
    }

    pub fn close_memory(&mut self) {
        self.memory = None;
        self.mode = Mode::Normal;
    }

    /// Descendants of a pid in the currently loaded process table.
    pub fn related_pids(&self, root: u32) -> Vec<u32> {
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for process in &self.snapshot.processes {
            if let Some(parent) = process.parent_pid {
                children.entry(parent).or_default().push(process.pid);
            }
        }
        let mut out = Vec::new();
        let mut seen = HashSet::from([root]);
        let mut queue = VecDeque::from([root]);
        while let Some(parent) = queue.pop_front() {
            if let Some(list) = children.get(&parent) {
                for &child in list {
                    if seen.insert(child) {
                        out.push(child);
                        queue.push_back(child);
                    }
                }
            }
        }
        out
    }

    fn refresh_locked_process_data(&mut self) {
        self.connections.clear();
        self.locked_gpu_pci.clear();
        let Some(pid) = self.locked.as_ref().map(|locked| locked.pid) else {
            return;
        };
        self.connections = crate::collect::process_connections(pid);
        // GPU association is intentionally based on the locked process itself.
        // Aggregating all descendants would make a locked PID 1 show every GPU
        // on the machine; a process that does not open a DRM node does not use
        // a GPU for our purposes.
        let mut gpus = crate::collect::process_gpu_pci(pid);
        gpus.sort();
        gpus.dedup();
        self.locked_gpu_pci = gpus;
    }

    /// GPUs the locked process family actually uses. Empty in a locked panel if
    /// none of its processes opened a DRM render/card node.
    pub fn visible_gpus(&self) -> Vec<&GpuInfo> {
        if !self.is_locked() {
            return self.snapshot.hardware.gpus.iter().collect();
        }
        self.snapshot
            .hardware
            .gpus
            .iter()
            .filter(|gpu| {
                gpu.pci_address
                    .as_ref()
                    .is_some_and(|pci| self.locked_gpu_pci.iter().any(|used| used == pci))
            })
            .collect()
    }

    pub fn locked_process(&self) -> Option<&ProcessInfo> {
        let pid = self.locked.as_ref()?.pid;
        self.snapshot.process(pid)
    }

    pub fn locked_label(&self) -> Option<String> {
        self.locked.as_ref().map(LockedFocus::label)
    }

    /// Filesystems that belong to the locked process (its cwd/exe mounts).
    /// In an unlocked panel this is simply every filesystem.
    pub fn visible_disks(&self) -> Vec<&DiskInfo> {
        let Some(locked) = &self.locked else {
            return self.snapshot.disks.iter().collect();
        };
        let Some(process) = self.snapshot.process(locked.pid) else {
            return Vec::new();
        };
        let paths: Vec<&str> = [process.cwd.as_deref(), process.exe.as_deref()]
            .into_iter()
            .flatten()
            .filter(|path| !path.is_empty())
            .collect();
        if paths.is_empty() {
            return Vec::new();
        }
        self.snapshot
            .disks
            .iter()
            .filter(|disk| {
                paths.iter().any(|path| {
                    if disk.mount_point == "/" {
                        path.starts_with('/')
                    } else {
                        path == &disk.mount_point
                            || path.starts_with(&format!(
                                "{}/",
                                disk.mount_point.trim_end_matches('/')
                            ))
                    }
                })
            })
            .collect()
    }

    fn locked_service_unit(&self) -> Option<String> {
        let pid = self.locked.as_ref()?.pid;
        #[cfg(target_os = "linux")]
        {
            let text = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
            for line in text.lines() {
                for part in line.rsplit('/') {
                    if part.ends_with(".service") {
                        return Some(part.to_string());
                    }
                }
            }
            None
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = pid;
            None
        }
    }

    /// Lightweight app for tests and previews (no collector).
    pub fn demo(snapshot: Snapshot, lang: Lang) -> Self {
        let config = Config {
            language: lang.code().to_string(),
            theme: "dark".to_string(),
            ..Default::default()
        };
        let mut app = Self::new(snapshot, config, None);
        app.toast = None;
        app
    }

    fn push_history(&mut self) {
        let cap = self.config.history_points.max(10);
        self.history_cpu.push_back(self.snapshot.cpu.usage_percent);
        self.history_mem
            .push_back(self.snapshot.memory.used_percent());
        while self.history_cpu.len() > cap {
            self.history_cpu.pop_front();
        }
        while self.history_mem.len() > cap {
            self.history_mem.pop_front();
        }
    }

    fn app_scope_for_pid(&self, pid: u32) -> Option<AppScope> {
        let mut current = pid;
        let mut seen = HashSet::new();
        for _ in 0..64 {
            if !seen.insert(current) {
                break;
            }
            if let Some(window) = self.snapshot.windows.get(&current) {
                let app = if !window.app.is_empty() {
                    window.app.clone()
                } else if !window.class.is_empty() {
                    window.class.clone()
                } else {
                    self.snapshot
                        .process(current)
                        .map(|process| process.name.clone())
                        .unwrap_or_else(|| format!("PID {current}"))
                };
                return Some(AppScope {
                    root_pid: current,
                    app,
                });
            }
            let Some(parent) = self
                .snapshot
                .process(current)
                .and_then(|process| process.parent_pid)
            else {
                break;
            };
            current = parent;
        }
        None
    }

    fn app_pids(&self, scope: &AppScope) -> HashSet<u32> {
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for process in &self.snapshot.processes {
            if let Some(parent) = process.parent_pid {
                children.entry(parent).or_default().push(process.pid);
            }
        }
        let mut pids = HashSet::new();
        let mut stack = vec![scope.root_pid];
        while let Some(pid) = stack.pop() {
            if !pids.insert(pid) {
                continue;
            }
            if let Some(list) = children.get(&pid) {
                stack.extend(list.iter().copied());
            }
        }
        pids
    }

    fn enter_app_scope(&mut self) -> bool {
        let Some(pid) = self.selected_process().map(|process| process.pid) else {
            return false;
        };
        let Some(scope) = self.app_scope_for_pid(pid) else {
            return false;
        };
        let count = self.app_pids(&scope).len();
        let app = scope.app.clone();
        self.app_scope = Some(scope);
        self.detail = false;
        self.detail_scroll = 0;
        self.pin_watch_selection = false;
        self.rebuild_views();
        self.toast_info(format!(
            "{}: {app} · {count} {} · Esc {}",
            tr(self.lang, "按应用显示", "Grouped by app"),
            tr(self.lang, "个进程", "processes"),
            tr(self.lang, "返回", "back")
        ));
        true
    }

    fn clear_app_scope(&mut self) -> bool {
        if self.app_scope.take().is_some() {
            self.rebuild_views();
            self.toast_info(tr(self.lang, "已退出应用视图", "Left the application view"));
            true
        } else {
            false
        }
    }

    pub fn rebuild_views(&mut self) {
        let locked_pid = self.locked.as_ref().map(|locked| locked.pid);
        let family: Option<HashSet<u32>> = locked_pid.map(|pid| {
            let mut family = HashSet::from([pid]);
            family.extend(self.related_pids(pid));
            family
        });
        let filter = self.process_filter.to_lowercase();
        let windows = &self.snapshot.windows;
        let app_pids = self.app_scope.as_ref().map(|scope| self.app_pids(scope));
        let mut processes: Vec<ProcessInfo> = self
            .snapshot
            .processes
            .iter()
            .filter(|process| {
                family
                    .as_ref()
                    .is_none_or(|family| family.contains(&process.pid))
            })
            .filter(|process| {
                app_pids
                    .as_ref()
                    .is_none_or(|pids| pids.contains(&process.pid))
            })
            .filter(|process| {
                locked_pid == Some(process.pid)
                    || process.matches(&filter)
                    || windows
                        .get(&process.pid)
                        .is_some_and(|window| window.matches(&filter))
            })
            .cloned()
            .collect();
        util::sort_processes(&mut processes, self.sort, self.sort_desc);
        if let Some(pid) = locked_pid
            && let Some(index) = processes.iter().position(|process| process.pid == pid)
        {
            let main = processes.remove(index);
            processes.insert(0, main);
        }
        self.process_view = processes;

        let locked_unit = if self.locked.is_some() {
            self.locked_service_unit()
        } else {
            None
        };
        let filter = self.service_filter.to_lowercase();
        let mut services: Vec<ServiceInfo> = self
            .snapshot
            .services
            .iter()
            .filter(|service| {
                locked_pid.is_none()
                    || locked_unit
                        .as_deref()
                        .is_some_and(|unit| service.name == unit)
            })
            .filter(|service| service.matches(&filter))
            .cloned()
            .collect();
        util::sort_services(&mut services);
        self.service_view = services;

        self.clamp_selection();
        if self.pin_watch_selection {
            if let Some(pid) = self.watched_pid
                && let Some(index) = self
                    .process_view
                    .iter()
                    .position(|process| process.pid == pid)
            {
                self.selected = index;
                self.scroll = index.saturating_sub(self.list_height.saturating_sub(2) / 2);
            } else {
                self.pin_watch_selection = false;
            }
        }
    }

    pub fn list_len(&self) -> usize {
        match self.section {
            Section::Overview => 0,
            Section::Processes => self.process_view.len(),
            Section::Disks => self.visible_disks().len(),
            Section::Network => {
                if self.is_locked() {
                    self.connections.len()
                } else {
                    self.snapshot.networks.len()
                }
            }
            Section::Sensors => self.snapshot.sensors.len(),
            Section::Services => self.service_view.len(),
            Section::Hardware => self.snapshot.hardware.block_devices.len(),
        }
    }

    fn clamp_selection(&mut self) {
        let len = self.list_len();
        if len == 0 {
            self.selected = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
        if self.selected >= self.snapshot.processes.len().max(len) {
            self.selected = 0;
        }
    }

    pub fn selected_process(&self) -> Option<&ProcessInfo> {
        self.process_view.get(self.selected)
    }

    pub fn selected_service(&self) -> Option<&ServiceInfo> {
        self.service_view.get(self.selected)
    }

    pub fn selected_block_device(&self) -> Option<&crate::model::BlockDevice> {
        self.snapshot.hardware.block_devices.get(self.selected)
    }

    pub fn selected_disk(&self) -> Option<&DiskInfo> {
        self.visible_disks().get(self.selected).copied()
    }

    pub fn selected_network(&self) -> Option<&crate::model::NetInfo> {
        if self.is_locked() {
            None
        } else {
            self.snapshot.networks.get(self.selected)
        }
    }

    pub fn selected_connection(&self) -> Option<&ProcessConnection> {
        if self.is_locked() {
            self.connections.get(self.selected)
        } else {
            None
        }
    }

    fn refresh_network_details(&mut self) {
        self.network_details = self
            .selected_network()
            .and_then(|network| netops::inspect(&network.name).ok());
    }

    pub fn selected_sensor(&self) -> Option<&crate::model::Sensor> {
        self.snapshot.sensors.get(self.selected)
    }

    pub fn watched_process(&self) -> Option<&ProcessInfo> {
        self.watched_pid.and_then(|pid| self.snapshot.process(pid))
    }

    pub fn focused_process(&self) -> Option<&ProcessInfo> {
        self.snapshot.focused_process()
    }

    pub fn current_filter(&self) -> &str {
        match self.section {
            Section::Processes => &self.process_filter,
            Section::Services => &self.service_filter,
            Section::Network => &self.net_filter,
            _ => "",
        }
    }

    pub fn set_toast(&mut self, text: impl Into<String>, level: ToastLevel) {
        self.toast = Some(Toast {
            text: text.into(),
            level,
            at: Instant::now(),
        });
    }

    pub fn toast_info(&mut self, text: impl Into<String>) {
        self.set_toast(text, ToastLevel::Info);
    }

    pub fn toast_warn(&mut self, text: impl Into<String>) {
        self.set_toast(text, ToastLevel::Warn);
    }

    pub fn toast_error(&mut self, text: impl Into<String>) {
        self.set_toast(text, ToastLevel::Error);
    }

    pub fn section_guide(&self, section: Section) -> String {
        let lang = self.lang;
        match (section, lang) {
            (Section::Overview, Lang::Zh) => "概览：1-7 切换分区 · w 监视进程 · f 跟随焦点窗口 · x 操作 · ? 帮助".into(),
            (Section::Overview, Lang::En) => "Overview: 1-7 sections · w watch · f follow focus · x actions · ? help".into(),
            (Section::Processes, Lang::Zh) => "进程：↑↓ 选择 · Enter 详情 · x 操作 · / 搜索 · s 排序 · w 监视/取消 · W 锁定弹窗 · e 导出".into(),
            (Section::Processes, Lang::En) => "Processes: ↑↓ select · Enter details · x actions · / search · s sort · w watch toggle · W lock popup · e export".into(),
            (Section::Disks, Lang::Zh) => "磁盘：↑↓ 选择 · Enter 详情 · x 锁定文件 · F 文件 · r 刷新".into(),
            (Section::Disks, Lang::En) => "Disks: ↑↓ select · Enter details · x scoped files · F files · r refresh".into(),
            (Section::Network, Lang::Zh) => "网络：↑↓ 选择 · Enter 详情 · x 网络/VPN/代理 · r 刷新".into(),
            (Section::Network, Lang::En) => "Network: ↑↓ select · Enter details · x network/VPN/proxy · r refresh".into(),
            (Section::Sensors, Lang::Zh) => "传感器：↑↓ 选择 · Enter 详情 · r 刷新".into(),
            (Section::Sensors, Lang::En) => "Sensors: ↑↓ select · Enter details · r refresh".into(),
            (Section::Services, Lang::Zh) => "服务：↑↓ 选择 · Enter 详情 · x 启停/自启 · / 搜索 · r 刷新".into(),
            (Section::Services, Lang::En) => "Services: ↑↓ select · Enter details · x start/stop/enable · / search · r refresh".into(),
            (Section::Hardware, Lang::Zh) => "硬件：↑↓ 选择 · Enter 详情 · x 磁盘/分区 · F 文件 · r 刷新".into(),
            (Section::Hardware, Lang::En) => "Hardware: ↑↓ select · Enter details · x disk/partition · F files · r refresh".into(),
        }
    }

    pub fn selected_net_record(&self) -> Option<&crate::netactivity::NetActivityRecord> {
        self.net_view.get(self.net_selected)
    }

    fn rebuild_net_view(&mut self) {
        let selected_key = self
            .net_view
            .get(self.net_selected)
            .map(crate::netactivity::NetActivityRecord::key);
        self.net_view = crate::netactivity::filter_and_sort(
            &self.net_records,
            &self.net_filter,
            self.net_sort,
            self.net_sort_desc,
            crate::timefmt::now(),
        );
        if let Some(key) = selected_key.clone()
            && let Some(index) = self.net_view.iter().position(|record| record.key() == key)
        {
            self.net_selected = index;
        } else {
            self.net_selected = 0;
        }
        let new_key = self
            .net_view
            .get(self.net_selected)
            .map(crate::netactivity::NetActivityRecord::key);
        if self.network_detail && selected_key != new_key {
            if let Some(record) = self.net_view.get(self.net_selected).cloned() {
                self.detail_actions = self.network_activity_choices(&record);
                self.detail_action_index = 0;
                self.detail_scroll = 0;
            } else {
                self.detail_actions.clear();
                self.detail_action_index = 0;
            }
        }
    }

    fn cycle_net_sort(&mut self) {
        self.net_sort = self.net_sort.next();
        self.rebuild_net_view();
        self.toast_info(format!(
            "{}: {} {}",
            tr(self.lang, "网络活动排序", "network activity sort"),
            self.net_sort.label(self.lang),
            if self.net_sort_desc { "↓" } else { "↑" }
        ));
    }

    fn toggle_net_sort(&mut self) {
        self.net_sort_desc = !self.net_sort_desc;
        self.rebuild_net_view();
        self.toast_info(format!(
            "{}: {} {}",
            tr(self.lang, "网络活动排序", "network activity sort"),
            self.net_sort.label(self.lang),
            if self.net_sort_desc { "↓" } else { "↑" }
        ));
    }

    fn network_activity_choices(
        &self,
        record: &crate::netactivity::NetActivityRecord,
    ) -> Vec<MenuChoice> {
        vec![
            MenuChoice {
                label: tr(self.lang, "查看进程详情", "process details").into(),
                description: tr(
                    self.lang,
                    "打开该进程详情与网络历史",
                    "open the process details and network history",
                )
                .into(),
                action: MenuAction::ProcessDetail(record.pid),
            },
            MenuChoice {
                label: tr(self.lang, "加入监听", "watch process").into(),
                description: tr(
                    self.lang,
                    "在概览和监视上下文中固定该进程",
                    "pin this process in the overview and context",
                )
                .into(),
                action: MenuAction::Watch(Some(record.pid)),
            },
            MenuChoice {
                label: tr(self.lang, "终止网络访问", "terminate network access").into(),
                description: tr(
                    self.lang,
                    "向该进程发送 SIGTERM（会结束进程，需要确认）",
                    "send SIGTERM to the process (terminates it; confirm)",
                )
                .into(),
                action: MenuAction::Pending(PendingKind::Signal {
                    pid: record.pid,
                    signal: Signal::Term,
                    process_name: record.process.clone(),
                }),
            },
            MenuChoice {
                label: tr(self.lang, "网络抓包", "network capture").into(),
                description: tr(
                    self.lang,
                    "在新终端启动 rtop-netcap-helper（需要 sudo）",
                    "start rtop-netcap-helper in a new terminal (sudo)",
                )
                .into(),
                action: MenuAction::NetworkCapture(record.pid),
            },
            MenuChoice {
                label: tr(self.lang, "编辑网络配置…", "edit network configuration…").into(),
                description: tr(
                    self.lang,
                    "打开命令面板输入 net 配置命令",
                    "open the command palette with net commands",
                )
                .into(),
                action: MenuAction::Palette("net ".to_string()),
            },
            MenuChoice {
                label: tr(self.lang, "获取 sudo 权限（全系统）", "sudo access (all processes)").into(),
                description: tr(
                    self.lang,
                    "授权后采集所有用户的网络连接；无 sudo 时仅显示当前用户",
                    "collect connections for all users; without sudo only the current user is visible",
                )
                .into(),
                action: MenuAction::SudoCheck,
            },
        ]
    }

    fn open_network_activity_detail(&mut self) {
        let Some(record) = self.selected_net_record().cloned() else {
            return;
        };
        self.network_detail = true;
        self.detail = true;
        self.detail_scroll = 0;
        self.detail_actions = self.network_activity_choices(&record);
        self.detail_action_index = 0;
        self.pane = PaneFocus::Detail;
    }

    fn open_network_activity_menu(&mut self) {
        let Some(record) = self.selected_net_record().cloned() else {
            self.toast_warn(tr(
                self.lang,
                "当前没有选中的网络活动",
                "No network activity selected",
            ));
            return;
        };
        let choices = self.network_activity_choices(&record);
        self.menu = Some(MenuState {
            title: format!(
                "{} · {} PID {}",
                tr(self.lang, "网络活动操作", "Network activity actions"),
                record.process,
                record.pid
            ),
            choices,
            index: 0,
        });
        self.menu_return_mode = Some(Mode::Normal);
        self.mode = Mode::ActionMenu;
    }

    fn handle_network_activity_key(&mut self, key: &KeyEvent) -> bool {
        if self.section != Section::Network || self.pane != PaneFocus::Context {
            return false;
        }
        let len = self.net_view.len();
        let changed = match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.net_selected = self.net_selected.saturating_sub(1);
                true
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.net_selected = (self.net_selected + 1).min(len.saturating_sub(1));
                true
            }
            KeyCode::PageUp => {
                self.net_selected = self.net_selected.saturating_sub(10);
                true
            }
            KeyCode::PageDown => {
                self.net_selected = (self.net_selected + 10).min(len.saturating_sub(1));
                true
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.net_selected = 0;
                true
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.net_selected = len.saturating_sub(1);
                true
            }
            KeyCode::Enter => {
                if self.network_detail {
                    self.pane = PaneFocus::Detail;
                } else {
                    self.open_network_activity_detail();
                }
                true
            }
            KeyCode::Char('x') => {
                self.open_network_activity_menu();
                true
            }
            KeyCode::Char('/') => {
                self.open_filter();
                true
            }
            KeyCode::Char('s') => {
                self.cycle_net_sort();
                true
            }
            KeyCode::Char('v') => {
                self.toggle_net_sort();
                true
            }
            KeyCode::Char('c') => {
                self.clear_filter();
                true
            }
            _ => false,
        };
        if changed
            && self.network_detail
            && !matches!(key.code, KeyCode::Enter | KeyCode::Char('x'))
            && let Some(record) = self.selected_net_record().cloned()
        {
            self.detail_actions = self.network_activity_choices(&record);
            self.detail_action_index = 0;
            self.detail_scroll = 0;
        }
        changed
    }

    fn start_network_capture(&mut self, pid: u32) {
        let output = crate::instances::runtime_dir()
            .join("audit")
            .join(format!("net-{pid}-{}.jsonl", crate::timefmt::now()));
        if let Some(parent) = output.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match crate::desktop::spawn_netcap(&self.config, pid, &output, self.lang) {
            Ok(terminal) => {
                self.net_capture_terminals.push(terminal);
                self.toast_info(tr(
                    self.lang,
                    "网络抓包已在新终端启动；输入 sudo 密码后运行",
                    "Network capture started; enter sudo password in the new terminal",
                ));
            }
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(
                    self.lang,
                    "网络抓包启动失败",
                    "Cannot start network capture"
                )
            )),
        }
    }

    fn show_process_from_network(&mut self, pid: u32) {
        self.set_section(Section::Processes);
        if let Some(index) = self
            .process_view
            .iter()
            .position(|process| process.pid == pid)
        {
            self.selected = index;
            self.detail = true;
            self.build_detail_actions();
            self.pane = PaneFocus::Detail;
        } else {
            self.toast_warn(format!(
                "{}: PID {pid}",
                tr(
                    self.lang,
                    "进程已不存在或未在列表中",
                    "Process is gone or not listed"
                )
            ));
        }
    }

    fn global_file_changes_active(&self) -> bool {
        self.section == Section::Disks && self.watched_pid.is_none() && !self.is_locked()
    }

    pub fn selected_file_change(&self) -> Option<&crate::filemon::GlobalFileEvent> {
        self.file_changes.events.get(self.file_changes_selected)
    }

    #[allow(dead_code)]
    fn file_change_path(&self) -> Option<std::path::PathBuf> {
        self.selected_file_change()
            .map(|event| std::path::PathBuf::from(&event.path))
    }

    fn handle_global_file_key(&mut self, key: &KeyEvent) -> bool {
        if self.pane != PaneFocus::Context || !self.global_file_changes_active() {
            return false;
        }
        let len = self.file_changes.events.len();
        let changed = match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.file_changes_selected = self.file_changes_selected.saturating_sub(1);
                true
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.file_changes_selected =
                    (self.file_changes_selected + 1).min(len.saturating_sub(1));
                true
            }
            KeyCode::PageUp => {
                self.file_changes_selected = self.file_changes_selected.saturating_sub(10);
                true
            }
            KeyCode::PageDown => {
                self.file_changes_selected =
                    (self.file_changes_selected + 10).min(len.saturating_sub(1));
                true
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.file_changes_selected = 0;
                true
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.file_changes_selected = len.saturating_sub(1);
                true
            }
            KeyCode::Enter => {
                if self.file_change_detail {
                    self.pane = PaneFocus::Detail;
                } else {
                    self.open_file_change_detail();
                }
                true
            }
            _ => false,
        };
        if changed
            && self.file_change_detail
            && !matches!(key.code, KeyCode::Enter)
            && let Some(event) = self.selected_file_change().cloned()
        {
            self.detail_actions = self.file_change_choices(&event);
            self.detail_action_index = 0;
            self.detail_scroll = 0;
        }
        changed
    }

    fn file_change_choices(&self, event: &crate::filemon::GlobalFileEvent) -> Vec<MenuChoice> {
        let path = std::path::PathBuf::from(&event.path);
        let mut choices = vec![
            MenuChoice {
                label: tr(self.lang, "查看内容", "View contents").into(),
                description: tr(
                    self.lang,
                    "使用系统默认应用或选择应用查看",
                    "view with the system default or choose an app",
                )
                .into(),
                action: MenuAction::ChooseApp(path.clone(), crate::apps::AppPurpose::View),
            },
            MenuChoice {
                label: tr(self.lang, "新窗口打开", "Open in new window").into(),
                description: tr(
                    self.lang,
                    "使用默认应用或选择应用打开",
                    "open with the default or choose an app",
                )
                .into(),
                action: MenuAction::ChooseApp(path.clone(), crate::apps::AppPurpose::Open),
            },
            MenuChoice {
                label: tr(self.lang, "编辑", "Edit").into(),
                description: tr(
                    self.lang,
                    "使用系统默认编辑器或选择应用",
                    "edit with the default or choose an app",
                )
                .into(),
                action: MenuAction::ChooseApp(path.clone(), crate::apps::AppPurpose::Edit),
            },
            MenuChoice {
                label: tr(self.lang, "删除", "Delete").into(),
                description: tr(
                    self.lang,
                    "删除文件或空目录（需确认）",
                    "delete file or empty directory (confirm)",
                )
                .into(),
                action: MenuAction::Pending(PendingKind::DeletePath {
                    path: event.path.clone(),
                    is_dir: event.is_dir,
                }),
            },
        ];
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(&path)
                .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        };
        #[cfg(not(unix))]
        let executable = false;
        if executable {
            choices.push(MenuChoice {
                label: tr(self.lang, "执行", "Execute").into(),
                description: tr(
                    self.lang,
                    "在新终端执行（需确认）",
                    "run in a new terminal (confirm)",
                )
                .into(),
                action: MenuAction::Pending(PendingKind::ExecutePath {
                    path: event.path.clone(),
                }),
            });
        }
        choices
    }

    fn open_file_change_detail(&mut self) {
        let Some(event) = self.selected_file_change().cloned() else {
            return;
        };
        self.file_change_detail = true;
        self.detail = true;
        self.detail_scroll = 0;
        self.detail_actions = self.file_change_choices(&event);
        self.detail_action_index = 0;
        self.pane = PaneFocus::Detail;
    }

    #[allow(dead_code)]
    fn view_file_change(&mut self) {
        let Some(path) = self.file_change_path() else {
            return;
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        if path.is_dir() {
            let lines = std::fs::read_dir(&path)
                .map(|entries| {
                    entries
                        .flatten()
                        .take(2000)
                        .map(|entry| {
                            let name = entry.file_name().to_string_lossy().into_owned();
                            let is_dir =
                                entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
                            format!("{}{}", if is_dir { "▸ " } else { "  " }, name)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_else(|error| vec![format!("无法读取目录: {error}")]);
            self.open_text_modal(
                format!("{} · {}", tr(self.lang, "目录", "directory"), name),
                lines,
            );
            return;
        }
        match std::fs::read(&path) {
            Ok(data) if data.len() <= 256 * 1024 => {
                if data.iter().take(8192).any(|byte| *byte == 0) {
                    self.open_text_modal(
                        name,
                        vec![
                            tr(
                                self.lang,
                                "二进制文件，不支持文本查看",
                                "binary file; text view unavailable",
                            )
                            .to_string(),
                        ],
                    );
                } else {
                    let text = String::from_utf8_lossy(&data);
                    let lines: Vec<String> = text.lines().take(2000).map(str::to_string).collect();
                    self.open_text_modal(
                        format!("{} · {name}", tr(self.lang, "查看", "view")),
                        lines,
                    );
                }
            }
            Ok(_) => self.toast_warn(tr(
                self.lang,
                "文件过大，无法查看",
                "file too large to view",
            )),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "读取失败", "read failed")
            )),
        }
    }

    #[allow(dead_code)]
    fn open_file_change_window(&mut self) {
        let Some(path) = self.file_change_path() else {
            return;
        };
        match crate::desktop::spawn_files_window(&self.config, self.lang, &path) {
            Ok(_) => self.toast_info(tr(
                self.lang,
                "已在新窗口打开路径",
                "Opened the path in a new window",
            )),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "打开失败", "open failed")
            )),
        }
    }

    #[allow(dead_code)]
    fn edit_file_change(&mut self) {
        let Some(path) = self.file_change_path() else {
            return;
        };
        if path.is_dir() {
            self.open_file_change_window();
            return;
        }
        #[cfg(unix)]
        let sudo = {
            use std::os::unix::ffi::OsStrExt;
            let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
                return;
            };
            (unsafe { libc::access(c_path.as_ptr(), libc::W_OK) }) != 0
        };
        #[cfg(not(unix))]
        let sudo = false;
        match crate::desktop::spawn_editor(&self.config, &path, sudo, self.lang) {
            Ok(_) => self.toast_info(tr(self.lang, "已打开编辑器", "Opened editor")),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "编辑失败", "edit failed")
            )),
        }
    }

    fn view_path(&mut self, path: &std::path::Path) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        if path.is_dir() {
            let lines = std::fs::read_dir(path)
                .map(|entries| {
                    entries
                        .flatten()
                        .take(2000)
                        .map(|entry| {
                            let name = entry.file_name().to_string_lossy().into_owned();
                            let is_dir =
                                entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
                            format!("{}{}", if is_dir { "▸ " } else { "  " }, name)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_else(|error| vec![format!("无法读取目录: {error}")]);
            self.open_text_modal(
                format!("{} · {}", tr(self.lang, "目录", "directory"), name),
                lines,
            );
            return;
        }
        match std::fs::read(path) {
            Ok(data) if data.len() <= 256 * 1024 => {
                if data.iter().take(8192).any(|byte| *byte == 0) {
                    self.open_text_modal(
                        name,
                        vec![
                            tr(
                                self.lang,
                                "二进制文件，不支持文本查看",
                                "binary file; text view unavailable",
                            )
                            .to_string(),
                        ],
                    );
                } else {
                    let text = String::from_utf8_lossy(&data);
                    let lines: Vec<String> = text.lines().take(2000).map(str::to_string).collect();
                    self.open_text_modal(
                        format!("{} · {name}", tr(self.lang, "查看", "view")),
                        lines,
                    );
                }
            }
            Ok(_) => self.toast_warn(tr(
                self.lang,
                "文件过大，无法查看",
                "file too large to view",
            )),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "读取失败", "read failed")
            )),
        }
    }

    fn open_path_window(&mut self, path: &std::path::Path) {
        match crate::desktop::spawn_files_window(&self.config, self.lang, path) {
            Ok(_) => self.toast_info(tr(
                self.lang,
                "已在新窗口打开路径",
                "Opened the path in a new window",
            )),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "打开失败", "open failed")
            )),
        }
    }

    fn edit_path(&mut self, path: &std::path::Path) {
        if path.is_dir() {
            self.open_path_window(path);
            return;
        }
        #[cfg(unix)]
        let sudo = {
            use std::os::unix::ffi::OsStrExt;
            let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
                return;
            };
            (unsafe { libc::access(c_path.as_ptr(), libc::W_OK) }) != 0
        };
        #[cfg(not(unix))]
        let sudo = false;
        match crate::desktop::spawn_editor(&self.config, path, sudo, self.lang) {
            Ok(_) => self.toast_info(tr(self.lang, "已打开编辑器", "Opened editor")),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "编辑失败", "edit failed")
            )),
        }
    }

    #[allow(dead_code)]
    fn delete_file_change(&mut self) {
        let Some(event) = self.selected_file_change() else {
            return;
        };
        let path = event.path.clone();
        let is_dir = event.is_dir;
        self.request_action(PendingKind::DeletePath { path, is_dir });
    }

    #[allow(dead_code)]
    fn execute_file_change(&mut self) {
        let Some(event) = self.selected_file_change() else {
            return;
        };
        let path = event.path.clone();
        let meta = std::fs::metadata(&path);
        let executable = meta.as_ref().map(|meta| meta.is_file()).unwrap_or(false) && {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.as_ref()
                    .map(|meta| meta.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false)
            }
            #[cfg(not(unix))]
            {
                true
            }
        };
        if !executable {
            self.toast_warn(tr(
                self.lang,
                "该路径不是可执行文件",
                "The path is not an executable file",
            ));
            return;
        }
        self.request_action(PendingKind::ExecutePath { path });
    }

    fn has_context_pane(&self) -> bool {
        if self.is_locked() {
            return false;
        }
        (self.section == Section::Disks && self.watched_pid.is_none())
            || self.section == Section::Network
            || (self.watched_pid.is_some()
                && matches!(
                    self.section,
                    Section::Disks | Section::Network | Section::Services | Section::Hardware
                ))
    }

    fn available_panes(&self) -> Vec<PaneFocus> {
        let mut panes = vec![PaneFocus::List];
        if self.detail {
            panes.push(PaneFocus::Detail);
        }
        if self.has_context_pane() {
            panes.push(PaneFocus::Context);
        }
        panes
    }

    fn cycle_pane(&mut self, delta: isize) {
        if self.file_change_detail {
            self.pane = match self.pane {
                PaneFocus::Context => PaneFocus::Detail,
                _ => PaneFocus::Context,
            };
            let label = if self.pane == PaneFocus::Context {
                tr(self.lang, "左侧文件列表", "left file list")
            } else {
                tr(self.lang, "右侧详情", "right details")
            };
            self.toast_info(format!("{}: {label}", tr(self.lang, "窗格", "pane")));
            return;
        }
        let panes = self.available_panes();
        if panes.len() < 2 {
            self.toast_info(tr(
                self.lang,
                "当前模块没有其他窗格；Enter 打开详情",
                "No other pane in this module; press Enter for details",
            ));
            return;
        }
        let index = panes
            .iter()
            .position(|pane| *pane == self.pane)
            .unwrap_or(0);
        let next = (index as isize + delta).rem_euclid(panes.len() as isize) as usize;
        self.pane = panes[next];
        let label = match self.pane {
            PaneFocus::List => tr(self.lang, "列表", "list"),
            PaneFocus::Detail => tr(self.lang, "详情", "details"),
            PaneFocus::Context => tr(self.lang, "上下文", "context"),
        };
        self.toast_info(format!("{}: {label}", tr(self.lang, "窗格", "pane")));
    }

    fn scroll_detail(&mut self, delta: isize) {
        self.detail_scroll = (self.detail_scroll as isize + delta).max(0) as usize;
    }

    fn scroll_context(&mut self, delta: isize) {
        self.context_scroll = (self.context_scroll as isize + delta).max(0) as usize;
    }

    fn adjust_detail_width(&mut self, delta: i16) {
        if !self.detail {
            return;
        }
        let next = (self.config.ui.detail_width as i16 + delta).clamp(30, 90) as u16;
        if next == self.config.ui.detail_width {
            self.toast_info(format!(
                "{}: {next}",
                tr(self.lang, "详情宽度已达限制", "Detail width limit")
            ));
            return;
        }
        self.config.ui.detail_width = next;
        match self.config.save() {
            Ok(_) => self.toast_info(format!(
                "{}: {next} · {}",
                tr(self.lang, "详情宽度", "Detail width"),
                tr(self.lang, "已保存到配置", "saved to config")
            )),
            Err(error) => self.toast_warn(format!(
                "{}: {next} · {error}",
                tr(self.lang, "详情宽度", "Detail width")
            )),
        }
    }

    fn adjust_panel_rows(&mut self, delta: i16) {
        let is_global_files =
            self.section == Section::Disks && self.watched_pid.is_none() && !self.is_locked();
        let is_network = self.section == Section::Network && !self.is_locked();
        let is_context = self.watched_pid.is_some()
            && matches!(
                self.section,
                Section::Disks | Section::Network | Section::Services | Section::Hardware
            )
            && !self.is_locked();
        if !is_global_files && !is_context && !is_network {
            self.toast_info(tr(
                self.lang,
                "当前分区没有可调整的信息面板；请到磁盘/网络/服务/硬件查看",
                "No adjustable information panel here; use Disks/Network/Services/Hardware",
            ));
            return;
        }
        let value = if is_global_files {
            &mut self.config.ui.file_changes_rows
        } else if is_network && !is_context {
            &mut self.config.ui.network_rows
        } else {
            &mut self.config.ui.context_rows
        };
        let next = (*value as i16 + delta).clamp(4, 30) as u16;
        if next == *value {
            self.toast_info(format!(
                "{}: {next}",
                tr(self.lang, "面板行数已达限制", "Panel row limit")
            ));
            return;
        }
        *value = next;
        match self.config.save() {
            Ok(_) => self.toast_info(format!(
                "{}: {next} · {}",
                tr(self.lang, "信息面板行数", "Information panel rows"),
                tr(self.lang, "已保存到配置", "saved to config")
            )),
            Err(error) => self.toast_warn(format!(
                "{}: {next} · {error}",
                tr(self.lang, "信息面板行数", "Information panel rows")
            )),
        }
    }

    pub fn set_section(&mut self, section: Section) {
        if self.section == section {
            return;
        }
        self.section = section;
        self.selected = 0;
        self.scroll = 0;
        self.detail = false;
        self.file_change_detail = false;
        self.network_detail = false;
        self.detail_scroll = 0;
        self.detail_actions.clear();
        self.detail_action_index = 0;
        self.pane = PaneFocus::List;
        self.context_scroll = 0;
        if section == Section::Processes {
            self.reveal_watched(false);
        } else if section == Section::Network {
            self.refresh_network_details();
        }
        self.toast_info(self.section_guide(section));
    }

    /// Select the watched process if it is present in the current view.
    fn reveal_watched(&mut self, clear_filter: bool) -> bool {
        let Some(pid) = self.watched_pid else {
            return false;
        };
        if clear_filter && !self.process_filter.is_empty() {
            self.process_filter.clear();
            self.rebuild_views();
        }
        if let Some(index) = self
            .process_view
            .iter()
            .position(|process| process.pid == pid)
        {
            self.selected = index;
            self.scroll = index.saturating_sub(self.list_height.saturating_sub(2) / 2);
            self.pin_watch_selection = true;
            true
        } else {
            self.pin_watch_selection = false;
            false
        }
    }

    /// Jump to the process pinned with `w`, clearing a hiding search filter.
    pub fn jump_to_watched(&mut self) {
        if self.section != Section::Processes {
            self.set_section(Section::Processes);
        }
        if self.reveal_watched(true) {
            return;
        }
        let message = if self.watched_pid.is_some() {
            tr(
                self.lang,
                "监视进程已退出，或不在当前进程数据中",
                "The watched process exited or is not in the process table",
            )
        } else {
            tr(
                self.lang,
                "当前没有监视进程；先按 w 选择",
                "No process is being watched; press w first",
            )
        };
        self.toast_warn(message);
    }

    pub fn next_section(&mut self) {
        let next = self.section.next();
        self.set_section(next);
    }

    pub fn previous_section(&mut self) {
        let previous = self.section.previous();
        self.set_section(previous);
    }

    pub fn move_selection(&mut self, delta: isize) {
        self.detail_scroll = 0;
        self.context_scroll = 0;
        self.pin_watch_selection = false;
        let len = self.list_len();
        let network_before = self.selected;
        if len == 0 {
            self.selected = 0;
            return;
        }
        let target = (self.selected as isize + delta).clamp(0, len as isize - 1);
        self.selected = target as usize;
        if self.section == Section::Network && self.selected != network_before {
            self.refresh_network_details();
        }
    }

    pub fn move_page(&mut self, direction: isize) {
        let page = self.list_height.saturating_sub(2).max(1) as isize;
        self.move_selection(direction * page);
    }

    pub fn select_first(&mut self) {
        self.pin_watch_selection = false;
        self.selected = 0;
        if self.section == Section::Network {
            self.refresh_network_details();
        }
    }

    pub fn select_last(&mut self) {
        self.pin_watch_selection = false;
        self.selected = self.list_len().saturating_sub(1);
        if self.section == Section::Network {
            self.refresh_network_details();
        }
    }

    pub fn cycle_sort(&mut self) {
        self.sort = self.sort.cycle();
        self.rebuild_views();
        self.toast_info(format!(
            "{}: {} {}",
            tr(self.lang, "排序", "Sort"),
            self.sort.label(self.lang),
            if self.sort_desc { "↓" } else { "↑" }
        ));
    }

    pub fn toggle_sort_direction(&mut self) {
        self.sort_desc = !self.sort_desc;
        self.rebuild_views();
        self.toast_info(format!(
            "{}: {} {}",
            tr(self.lang, "排序", "Sort"),
            self.sort.label(self.lang),
            if self.sort_desc { "↓" } else { "↑" }
        ));
    }

    pub fn clear_filter(&mut self) {
        match self.section {
            Section::Processes => self.process_filter.clear(),
            Section::Services => self.service_filter.clear(),
            Section::Network => self.net_filter.clear(),
            _ => {}
        }
        self.rebuild_views();
        self.rebuild_net_view();
        self.toast_info(tr(self.lang, "已清除过滤", "Filter cleared"));
    }

    fn apply_live_filter(&mut self) {
        match self.section {
            Section::Processes => self.process_filter = self.filter_input.value.clone(),
            Section::Services => self.service_filter = self.filter_input.value.clone(),
            Section::Network => self.net_filter = self.filter_input.value.clone(),
            _ => {}
        }
        self.rebuild_views();
        self.rebuild_net_view();
    }

    pub fn open_palette(&mut self) {
        self.mode = Mode::Palette;
        self.palette_input = TextInput::new("");
        self.palette_selected = 0;
    }

    pub fn open_palette_with(&mut self, text: impl Into<String>) {
        self.mode = Mode::Palette;
        self.palette_input = TextInput::new(text);
        self.palette_selected = 0;
    }

    pub fn open_filter(&mut self) {
        if !matches!(
            self.section,
            Section::Processes | Section::Services | Section::Network
        ) {
            self.toast_warn(tr(
                self.lang,
                "此分区不支持过滤（进程/服务支持）",
                "Filtering is only available for processes and services",
            ));
            return;
        }
        self.filter_backup = self.current_filter().to_string();
        self.filter_input = TextInput::new(self.filter_backup.clone());
        self.mode = Mode::Filter;
    }

    pub fn open_help(&mut self) {
        self.mode = Mode::Help;
        self.help_scroll = 0;
    }

    pub fn open_export(&mut self) {
        if self.is_locked() {
            self.toast_warn(tr(
                self.lang,
                "锁定面板不导出全系统快照；请使用独立 rtop 导出",
                "A locked panel does not export the full-system snapshot; use standalone rtop",
            ));
            return;
        }
        self.mode = Mode::Export;
        self.export_index = 0;
    }

    pub fn open_text_modal(&mut self, title: impl Into<String>, lines: Vec<String>) {
        self.text_return_mode = Some(self.mode);
        self.text_modal = Some(TextModal {
            title: title.into(),
            lines,
            scroll: 0,
        });
        self.mode = Mode::Text;
    }

    pub fn build_process_menu(&self, process: &ProcessInfo) -> MenuState {
        let lang = self.lang;
        let mut choices = Vec::new();
        for signal in [
            Signal::Term,
            Signal::Kill,
            Signal::Int,
            Signal::Hup,
            Signal::Stop,
            Signal::Cont,
        ] {
            choices.push(MenuChoice {
                label: signal.short().to_string(),
                description: signal.description(lang).to_string(),
                action: MenuAction::Pending(PendingKind::Signal {
                    pid: process.pid,
                    signal,
                    process_name: process.name.clone(),
                }),
            });
        }
        choices.push(MenuChoice {
            label: "nice…".to_string(),
            description: tr(
                lang,
                "调整进程优先级（命令预填）",
                "change process priority (pre-filled command)",
            )
            .to_string(),
            action: MenuAction::Palette(format!("nice {} ", process.pid)),
        });
        if self.snapshot.capabilities.process_affinity {
            choices.push(MenuChoice {
                label: "affinity…".to_string(),
                description: tr(
                    lang,
                    "绑定进程到指定 CPU（命令预填）",
                    "pin the process to CPUs (pre-filled command)",
                )
                .to_string(),
                action: MenuAction::Palette(format!("affinity {} ", process.pid)),
            });
        }
        choices.push(MenuChoice {
            label: tr(lang, "监视", "watch").to_string(),
            description: tr(
                lang,
                "在概览中固定显示此进程",
                "pin this process in the overview",
            )
            .to_string(),
            action: MenuAction::Watch(Some(process.pid)),
        });
        if self.is_locked() {
            choices.push(MenuChoice {
                label: tr(lang, "内存编辑…", "memory editor…").to_string(),
                description: tr(
                    lang,
                    "查看映射、扫描数值、修改和冻结内存",
                    "maps, scans, writes and freezes for the locked process",
                )
                .to_string(),
                action: MenuAction::Memory,
            });
        }
        MenuState {
            title: format!(
                "{} PID {} · {}",
                tr(lang, "进程操作", "Process actions"),
                process.pid,
                process.name
            ),
            choices,
            index: 0,
        }
    }

    pub fn build_service_menu(&self, service: &ServiceInfo) -> MenuState {
        let lang = self.lang;
        let choices = ServiceAction::ALL
            .iter()
            .map(|action| MenuChoice {
                label: action.verb(lang).to_string(),
                description: action.description(lang).to_string(),
                action: MenuAction::Pending(PendingKind::Service {
                    name: service.name.clone(),
                    action: *action,
                    scope: service.scope,
                }),
            })
            .collect();
        MenuState {
            title: format!(
                "{} {} · {}",
                tr(lang, "服务操作", "Service actions"),
                service.name,
                service.scope.label(lang)
            ),
            choices,
            index: 0,
        }
    }

    fn partition_choices(&self, path: &str) -> Vec<MenuChoice> {
        let lang = self.lang;
        let mut choices = Vec::new();
        let mut add = |label: &str, description: &str, command: String| {
            choices.push(MenuChoice {
                label: label.to_string(),
                description: description.to_string(),
                action: MenuAction::Palette(command),
            });
        };
        add(
            tr(lang, "查看分区表…", "view partition table…"),
            tr(
                lang,
                "只读；分区、类型、文件系统与挂载点",
                "read-only table, types, filesystems and mounts",
            ),
            format!("disk table {path}"),
        );
        add(
            tr(lang, "创建分区…", "create partition…"),
            tr(
                lang,
                "从空闲空间创建；需填写起点/终点（如 50% 100%）",
                "create from free space; enter start/end (e.g. 50% 100%)",
            ),
            format!("disk add {path} "),
        );
        add(
            tr(lang, "删除分区…", "delete partition…"),
            tr(
                lang,
                "危险：删除前先备份分区表",
                "danger: back up the table first",
            ),
            format!("disk delete {path} "),
        );
        add(
            tr(lang, "调整分区大小…", "resize partition…"),
            tr(
                lang,
                "填写分区号与新终点；文件系统需另行扩展",
                "enter partition and new end; filesystem resize is separate",
            ),
            format!("disk resize {path} "),
        );
        add(
            tr(lang, "设置分区标志…", "set partition flag…"),
            tr(
                lang,
                "esp / boot / msftdata / legacy_boot 等",
                "esp / boot / msftdata / legacy_boot",
            ),
            format!("disk flag {path} "),
        );
        add(
            tr(lang, "设置分区类型…", "set partition type…"),
            tr(
                lang,
                "parted 类型代码；用于修复 Windows/ESP 识别",
                "parted type code; fixes Windows/ESP recognition",
            ),
            format!("disk type {path} "),
        );
        add(
            tr(lang, "修复 Windows 分区/ESP…", "repair Windows/ESP…"),
            tr(
                lang,
                "自动识别 NTFS 与 ESP，修正类型和 ESP 标志",
                "detect NTFS + ESP and repair type/ESP flags",
            ),
            format!("disk repair-windows {path}"),
        );
        add(
            tr(lang, "合并相邻分区…", "merge adjacent partitions…"),
            tr(
                lang,
                "危险：删除后一个分区并扩展前一个",
                "danger: remove the next partition and grow the previous",
            ),
            format!("disk merge {path} "),
        );
        add(
            tr(lang, "备份分区表", "back up partition table"),
            tr(
                lang,
                "使用 sfdisk 保存到 ~/.local/state",
                "save with sfdisk under ~/.local/state",
            ),
            format!("disk backup {path}"),
        );
        add(
            tr(lang, "重读分区表", "reload partition table"),
            tr(
                lang,
                "partprobe / 刷新内核分区视图",
                "partprobe / refresh the kernel partition view",
            ),
            format!("disk probe {path}"),
        );
        add(
            tr(
                lang,
                "新建分区表（危险）…",
                "new partition table (dangerous)…",
            ),
            tr(
                lang,
                "gpt/msdos；会擦除现有分区表",
                "gpt/msdos; erases the existing table",
            ),
            format!("disk new-table {path} gpt"),
        );
        choices
    }

    pub fn build_network_menu(&self, interface: &str) -> MenuState {
        let lang = self.lang;
        let mut choices = Vec::new();
        let mut add = |label: &str, description: &str, command: String| {
            choices.push(MenuChoice {
                label: label.to_string(),
                description: description.to_string(),
                action: MenuAction::Palette(command),
            });
        };
        add(
            tr(lang, "查看配置详情…", "view configuration…"),
            tr(
                lang,
                "连接、地址、网关、DNS、VPN、代理",
                "connection, addresses, gateway, DNS, VPN, proxy",
            ),
            format!("net show {interface}"),
        );
        add(
            tr(lang, "重启接口", "restart interface"),
            tr(
                lang,
                "断开再连接；可能短暂断网",
                "disconnect and reconnect; may briefly drop the link",
            ),
            format!("net restart {interface}"),
        );
        add(
            tr(lang, "启用接口", "bring interface up"),
            tr(lang, "nmcli device connect", "nmcli device connect"),
            format!("net up {interface}"),
        );
        add(
            tr(lang, "关闭接口", "take interface down"),
            tr(lang, "nmcli device disconnect", "nmcli device disconnect"),
            format!("net down {interface}"),
        );
        add(
            tr(lang, "修改 DNS…", "change DNS…"),
            tr(lang, "例如 1.1.1.1,8.8.8.8", "e.g. 1.1.1.1,8.8.8.8"),
            format!("net dns {interface} "),
        );
        add(
            tr(lang, "修改 MTU…", "change MTU…"),
            tr(lang, "576–9000；需要 root", "576–9000; needs root"),
            format!("net mtu {interface} "),
        );
        add(
            tr(lang, "切回 DHCP", "switch to DHCP"),
            tr(lang, "清空静态 IPv4 配置", "clear static IPv4 settings"),
            format!("net dhcp {interface}"),
        );
        add(
            tr(lang, "设置静态 IPv4…", "set static IPv4…"),
            tr(lang, "地址/前缀 与 网关", "address/prefix and gateway"),
            format!("net static {interface} "),
        );
        add(
            tr(lang, "VPN 列表", "list VPNs"),
            tr(
                lang,
                "查看已配置的 VPN/WireGuard",
                "list configured VPN/WireGuard profiles",
            ),
            "net vpn list".to_string(),
        );
        add(
            tr(lang, "启动 VPN…", "bring VPN up…"),
            tr(lang, "填写连接名", "enter the connection name"),
            "net vpn up ".to_string(),
        );
        add(
            tr(lang, "停止 VPN…", "bring VPN down…"),
            tr(lang, "填写连接名", "enter the connection name"),
            "net vpn down ".to_string(),
        );
        add(
            tr(lang, "编辑 VPN 连接…", "edit VPN connection…"),
            tr(
                lang,
                "用 nmcli connection edit 修改连接",
                "edit a connection with nmcli connection edit",
            ),
            "net vpn edit ".to_string(),
        );
        add(
            tr(lang, "代理设置…", "proxy settings…"),
            tr(
                lang,
                "查看/设置/关闭连接代理",
                "show/set/disable a connection proxy",
            ),
            "net proxy show".to_string(),
        );
        add(
            tr(lang, "设置代理…", "set proxy…"),
            tr(
                lang,
                "http://host:port 或 socks5://host:port",
                "http://host:port or socks5://host:port",
            ),
            format!("net proxy set {interface} "),
        );
        add(
            tr(lang, "关闭连接代理", "disable connection proxy"),
            tr(
                lang,
                "将该连接的代理恢复为 none",
                "reset the connection proxy to none",
            ),
            format!("net proxy off {interface}"),
        );
        add(
            tr(lang, "关闭 NetworkManager", "disable networking"),
            tr(
                lang,
                "会断开所有连接，请谨慎",
                "drops all connections; use carefully",
            ),
            "net networking off".to_string(),
        );
        add(
            tr(lang, "启用 NetworkManager", "enable networking"),
            "nmcli networking on",
            "net networking on".to_string(),
        );
        add(
            tr(lang, "软件源镜像提示", "mirror source hint"),
            tr(
                lang,
                "显示 mirrorlist 编辑命令",
                "show mirrorlist editing commands",
            ),
            "net mirror".to_string(),
        );
        add(
            tr(lang, "编辑软件源镜像…", "edit mirror list…"),
            tr(
                lang,
                "用 vi 编辑 /etc/pacman.d/mirrorlist",
                "edit /etc/pacman.d/mirrorlist with vi",
            ),
            "net mirror-edit".to_string(),
        );
        MenuState {
            title: format!("{} {interface}", tr(lang, "网络操作", "Network actions")),
            choices,
            index: 0,
        }
    }

    fn locked_file_menu(&self, title: String) -> MenuState {
        let lang = self.lang;
        let path = self
            .locked_file_scopes()
            .first()
            .cloned()
            .unwrap_or_else(|| PathBuf::from("/"));
        MenuState {
            title,
            choices: vec![
                MenuChoice {
                    label: tr(lang, "浏览锁定进程文件…", "browse locked process files…")
                        .to_string(),
                    description: format!(
                        "{} {}",
                        tr(lang, "仅限 cwd/可执行目录", "scoped to cwd/exe"),
                        path.display()
                    ),
                    action: MenuAction::Files(path.clone()),
                },
                MenuChoice {
                    label: tr(lang, "锁定范围文件对照…", "compare locked files…").to_string(),
                    description: tr(
                        lang,
                        "打开后按 Tab 建立对照；不会访问范围外路径",
                        "open then press Tab to baseline; outside paths are blocked",
                    )
                    .to_string(),
                    action: MenuAction::Files(path),
                },
            ],
            index: 0,
        }
    }

    pub fn build_fs_disk_menu(&self, disk: &DiskInfo) -> MenuState {
        if self.is_locked() {
            return self.locked_file_menu(format!(
                "{} {}",
                tr(self.lang, "锁定文件", "Locked files"),
                disk.mount_point
            ));
        }
        let lang = self.lang;
        let mut choices = vec![
            MenuChoice {
                label: tr(lang, "浏览文件…", "browse files…").to_string(),
                description: format!("{} {}", tr(lang, "打开", "open"), disk.mount_point),
                action: MenuAction::Files(PathBuf::from(&disk.mount_point)),
            },
            MenuChoice {
                label: tr(lang, "浏览并对照文件…", "browse + compare files…").to_string(),
                description: tr(
                    lang,
                    "打开目录后按 Tab 建立对照基线",
                    "open the directory, then press Tab to baseline it",
                )
                .to_string(),
                action: MenuAction::Files(PathBuf::from(&disk.mount_point)),
            },
        ];
        choices.extend(self.partition_choices(&disk.name));
        choices.push(MenuChoice {
            label: tr(lang, "磁盘命令…", "disk commands…").to_string(),
            description: format!(
                "{} / rtop disk --help",
                tr(lang, "挂载/格式化/dd/分区", "mount/format/dd/partitions")
            ),
            action: MenuAction::Palette("disk list".to_string()),
        });
        choices.push(MenuChoice {
            label: tr(lang, "硬件块设备/格式化…", "block devices / format…").to_string(),
            description: tr(
                lang,
                "转到硬件分区查看整盘块设备，进行挂载/格式化/dd",
                "open hardware block devices for mount/format/dd",
            )
            .to_string(),
            action: MenuAction::SetSection(Section::Hardware),
        });
        MenuState {
            title: format!("{} {}", tr(lang, "磁盘操作", "Disk actions"), disk.name),
            choices,
            index: 0,
        }
    }
    pub fn build_disk_menu(&self, device: &crate::model::BlockDevice) -> MenuState {
        if self.is_locked() {
            return self.locked_file_menu(format!(
                "{} {}",
                tr(self.lang, "锁定文件", "Locked files"),
                device.path
            ));
        }
        let lang = self.lang;
        let mut choices = Vec::new();
        if device.mountpoints.is_empty() {
            choices.push(MenuChoice {
                label: tr(lang, "挂载", "mount").to_string(),
                description: tr(
                    lang,
                    "通过 udisks 挂载（可能弹出授权）",
                    "mount through udisks (may ask for authorization)",
                )
                .to_string(),
                action: MenuAction::Pending(PendingKind::DiskMount {
                    device: device.path.clone(),
                    label: format!("{} · {}", device.path, util::human_bytes(device.size_bytes)),
                }),
            });
        } else {
            choices.push(MenuChoice {
                label: tr(lang, "卸载", "unmount").to_string(),
                description: format!(
                    "{}: {}",
                    tr(lang, "当前挂载", "mounted at"),
                    device.mountpoints.join(", ")
                ),
                action: MenuAction::Pending(PendingKind::DiskUnmount {
                    device: device.path.clone(),
                    label: format!("{} · {}", device.path, util::human_bytes(device.size_bytes)),
                }),
            });
        }
        let can_format = device.removable
            && !device.is_system
            && !device.children_mounted
            && device.mountpoints.is_empty();
        if can_format {
            for filesystem in [
                Filesystem::Ext4,
                Filesystem::ExFat,
                Filesystem::Vfat,
                Filesystem::Btrfs,
            ] {
                choices.push(MenuChoice {
                    label: format!(
                        "{} {}",
                        tr(lang, "格式化为", "format as"),
                        filesystem.label(lang)
                    ),
                    description: tr(
                        lang,
                        "删除该设备全部数据，需要 sudo",
                        "erase the device; needs sudo",
                    )
                    .to_string(),
                    action: MenuAction::Pending(PendingKind::DiskFormat {
                        device: device.path.clone(),
                        filesystem: filesystem.as_str().to_string(),
                        label: None,
                        device_label: format!(
                            "{} · {}",
                            device.path,
                            util::human_bytes(device.size_bytes)
                        ),
                    }),
                });
            }
            choices.push(MenuChoice {
                label: tr(lang, "写入镜像（dd）…", "write image (dd)…").to_string(),
                description: tr(
                    lang,
                    "选择 ISO/IMG，在新终端中用 sudo dd 写入",
                    "choose an ISO/IMG; runs sudo dd in a new terminal",
                )
                .to_string(),
                action: MenuAction::DiskImage(device.path.clone()),
            });
        } else {
            choices.push(MenuChoice {
                label: tr(lang, "格式化为…", "format as…").to_string(),
                description: if device.is_system {
                    tr(lang, "系统盘/分区已受保护", "system disk is protected").to_string()
                } else if !device.mountpoints.is_empty() {
                    tr(lang, "请先卸载该设备", "unmount the device first").to_string()
                } else {
                    tr(
                        lang,
                        "仅允许格式化可移动设备；可用 rtop disk format --force",
                        "only removable devices are allowed here; use rtop disk format --force",
                    )
                    .to_string()
                },
                action: MenuAction::Palette("disk list".to_string()),
            });
        }
        if let Some(mount) = device.mountpoints.first() {
            choices.push(MenuChoice {
                label: tr(lang, "浏览文件…", "browse files…").to_string(),
                description: format!("{} {mount}", tr(lang, "打开", "open")),
                action: MenuAction::Files(PathBuf::from(mount)),
            });
        }
        choices.extend(self.partition_choices(&device.path));
        choices.push(MenuChoice {
            label: tr(lang, "磁盘命令…", "disk commands…").to_string(),
            description: format!(
                "{} / {}",
                tr(lang, "命令行操作", "CLI actions"),
                "rtop disk --help"
            ),
            action: MenuAction::Palette("disk list".to_string()),
        });
        MenuState {
            title: format!("{} {}", tr(lang, "磁盘操作", "Disk actions"), device.path),
            choices,
            index: 0,
        }
    }

    pub fn open_disk_image_input(&mut self, device: &str) {
        let label = self
            .snapshot
            .hardware
            .block_devices
            .iter()
            .find(|candidate| candidate.path == device)
            .map(|candidate| {
                format!(
                    "{} · {} · {}",
                    candidate.path,
                    util::human_bytes(candidate.size_bytes),
                    candidate.model.as_deref().unwrap_or("—")
                )
            })
            .unwrap_or_else(|| device.to_string());
        self.mode = Mode::Input;
        self.input_title = format!(
            "{} {}",
            tr(self.lang, "写入镜像到", "Write image to"),
            device
        );
        self.input = TextInput::new("");
        self.input_purpose = Some(InputPurpose::DiskImage {
            device: device.to_string(),
            label,
        });
    }

    fn build_overview_menu(&self) -> Option<MenuState> {
        let lang = self.lang;
        let mut choices = Vec::new();
        if let Some(focus) = &self.snapshot.focus
            && let Some(pid) = focus.pid
        {
            choices.push(MenuChoice {
                label: tr(lang, "监视焦点进程", "watch focused process").to_string(),
                description: format!("PID {pid} · {}", focus.label()),
                action: MenuAction::Watch(Some(pid)),
            });
        }
        if let Some(pid) = self.watched_pid {
            choices.push(MenuChoice {
                label: tr(lang, "取消监视", "stop watching").to_string(),
                description: format!("PID {pid}"),
                action: MenuAction::Watch(None),
            });
        }
        choices.push(MenuChoice {
            label: tr(lang, "打开进程分区", "open processes").to_string(),
            description: tr(
                lang,
                "查看全部进程并执行操作",
                "inspect all processes and act on them",
            )
            .to_string(),
            action: MenuAction::SetSection(Section::Processes),
        });
        choices.push(MenuChoice {
            label: tr(lang, "跟随焦点窗口", "follow focused window").to_string(),
            description: tr(
                lang,
                "自动监视焦点窗口所属进程",
                "automatically watch the focused window's process",
            )
            .to_string(),
            action: MenuAction::ToggleFollow,
        });
        if choices.is_empty() {
            return None;
        }
        Some(MenuState {
            title: tr(lang, "概览操作", "Overview actions").to_string(),
            choices,
            index: 0,
        })
    }

    pub fn open_action_menu(&mut self) {
        let menu = match self.section {
            Section::Processes => self.selected_process().map(|p| self.build_process_menu(p)),
            Section::Services => self.selected_service().map(|s| self.build_service_menu(s)),
            Section::Hardware => self
                .selected_block_device()
                .cloned()
                .map(|device| self.build_disk_menu(&device)),
            Section::Disks => self
                .selected_disk()
                .cloned()
                .map(|disk| self.build_fs_disk_menu(&disk)),
            Section::Network => self
                .selected_network()
                .map(|network| self.build_network_menu(&network.name)),
            Section::Overview => self.build_overview_menu(),
            _ => None,
        };
        match menu {
            Some(menu) => {
                self.menu = Some(menu);
                self.menu_return_mode = Some(Mode::Normal);
                self.mode = Mode::ActionMenu;
            }
            None => self.toast_warn(tr(
                self.lang,
                "此分区没有可执行的操作",
                "No actions available in this section",
            )),
        }
    }

    pub fn execute_menu_choice(&mut self) {
        let Some(menu) = self.menu.take() else {
            self.mode = Mode::Normal;
            return;
        };
        if menu.choices.is_empty() {
            self.mode = Mode::Normal;
            return;
        }
        let index = menu.index.min(menu.choices.len() - 1);
        let action = menu.choices[index].action.clone();
        self.mode = self.menu_return_mode.take().unwrap_or(Mode::Normal);
        self.execute_menu_action(action);
    }

    fn execute_menu_action(&mut self, action: MenuAction) {
        match action {
            MenuAction::Pending(kind) => self.request_action(kind),
            MenuAction::Palette(text) => self.open_palette_with(text),
            MenuAction::Files(path) => self.open_files(path),
            MenuAction::Watch(pid) => {
                if pid.is_some() {
                    self.follow_focus = false;
                    self.config.follow_focus = false;
                }
                self.set_watch(pid);
            }
            MenuAction::ToggleFollow => self.toggle_follow_focus(),
            MenuAction::SetSection(section) => self.set_section(section),
            MenuAction::DiskImage(device) => self.open_disk_image_input(&device),
            MenuAction::Memory => self.open_memory(),
            MenuAction::ViewPath(path) => self.view_path(&path),
            MenuAction::OpenPath(path) => self.open_path_window(&path),
            MenuAction::EditPath(path) => self.edit_path(&path),
            MenuAction::OpenDefault(path) => match crate::apps::open_default(&path) {
                Ok(()) => {
                    self.toast_info(tr(self.lang, "已用默认应用打开", "Opened with default app"))
                }
                Err(error) => self.toast_error(format!(
                    "{}: {error}",
                    tr(self.lang, "打开失败", "open failed")
                )),
            },
            MenuAction::OpenWith(path, app) => match crate::apps::open_with(&path, &app) {
                Ok(()) => self.toast_info(tr(
                    self.lang,
                    "已用选定应用打开",
                    "Opened with selected app",
                )),
                Err(error) => self.toast_error(format!(
                    "{}: {error}",
                    tr(self.lang, "打开失败", "open failed")
                )),
            },
            MenuAction::ChooseApp(path, purpose) => {
                self.open_app_chooser(&path, purpose, Mode::Normal);
            }
            MenuAction::NetworkCapture(pid) => self.start_network_capture(pid),
            MenuAction::ProcessDetail(pid) => self.show_process_from_network(pid),
            MenuAction::SudoCheck => match crate::desktop::spawn_sudo_check(&self.config, self.lang)
            {
                Ok(_) => self.toast_info(tr(
                    self.lang,
                    "已打开 sudo 授权终端；授权后网络活动将包含全系统进程",
                    "Opened sudo authorization; system-wide processes appear after authorization",
                )),
                Err(error) => self.toast_error(format!(
                    "{}: {error}",
                    tr(
                        self.lang,
                        "无法打开 sudo 授权",
                        "Cannot open sudo authorization"
                    )
                )),
            },
        }
    }

    pub fn open_app_chooser(
        &mut self,
        path: &std::path::Path,
        purpose: crate::apps::AppPurpose,
        return_mode: Mode,
    ) {
        let entries = crate::apps::available_apps(path);
        let default = entries.iter().find(|entry| entry.is_default).cloned();
        let mut choices = Vec::new();
        if let Some(default) = &default {
            choices.push(MenuChoice {
                label: format!("{}: {}", tr(self.lang, "系统默认", "default"), default.name),
                description: tr(
                    self.lang,
                    "使用当前 MIME 类型的默认应用",
                    "use the default app for this MIME type",
                )
                .to_string(),
                action: MenuAction::OpenWith(path.to_path_buf(), default.id.clone()),
            });
        }
        for entry in entries.iter().filter(|entry| !entry.is_default) {
            choices.push(MenuChoice {
                label: entry.name.clone(),
                description: entry.id.clone(),
                action: MenuAction::OpenWith(path.to_path_buf(), entry.id.clone()),
            });
        }
        match purpose {
            crate::apps::AppPurpose::View => choices.push(MenuChoice {
                label: tr(self.lang, "内置查看器", "built-in viewer").into(),
                description: tr(
                    self.lang,
                    "在 rtop 内查看文本；二进制显示提示",
                    "view text inside rtop; binaries are indicated",
                )
                .into(),
                action: MenuAction::ViewPath(path.to_path_buf()),
            }),
            crate::apps::AppPurpose::Edit => choices.push(MenuChoice {
                label: tr(self.lang, "终端编辑器", "terminal editor").into(),
                description: tr(
                    self.lang,
                    "使用 $EDITOR；无写权限时 sudoedit",
                    "use $EDITOR; sudoedit when not writable",
                )
                .into(),
                action: MenuAction::EditPath(path.to_path_buf()),
            }),
            crate::apps::AppPurpose::Open => choices.push(MenuChoice {
                label: tr(self.lang, "rtop 文件浏览器", "rtop file browser").into(),
                description: tr(
                    self.lang,
                    "在独立 rtop 窗口打开路径",
                    "open the path in a separate rtop window",
                )
                .into(),
                action: MenuAction::OpenPath(path.to_path_buf()),
            }),
        }
        if choices.is_empty() {
            self.toast_warn(tr(self.lang, "没有找到可用应用", "No applications found"));
            return;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        self.menu = Some(MenuState {
            title: format!(
                "{} · {name}",
                tr(self.lang, "选择应用", "Choose application")
            ),
            choices,
            index: 0,
        });
        self.menu_return_mode = Some(return_mode);
        self.mode = Mode::ActionMenu;
    }

    fn build_detail_actions(&mut self) {
        if self.network_detail {
            self.detail_actions = self
                .net_records
                .get(self.net_selected)
                .map(|record| self.network_activity_choices(record))
                .unwrap_or_default();
            self.detail_action_index = 0;
            return;
        }
        if self.file_change_detail {
            self.detail_actions = self
                .selected_file_change()
                .cloned()
                .map(|event| self.file_change_choices(&event))
                .unwrap_or_default();
            self.detail_action_index = 0;
            return;
        }
        let menu = match self.section {
            Section::Processes => self.selected_process().map(|p| self.build_process_menu(p)),
            Section::Services => self.selected_service().map(|s| self.build_service_menu(s)),
            Section::Hardware => self
                .selected_block_device()
                .cloned()
                .map(|device| self.build_disk_menu(&device)),
            Section::Disks => self
                .selected_disk()
                .cloned()
                .map(|disk| self.build_fs_disk_menu(&disk)),
            Section::Network => self
                .selected_network()
                .map(|network| self.build_network_menu(&network.name)),
            _ => None,
        };
        self.detail_actions = menu.map(|menu| menu.choices).unwrap_or_default();
        self.detail_action_index = 0;
    }

    fn execute_detail_action(&mut self) {
        if self.detail_actions.is_empty() {
            return;
        }
        let index = self
            .detail_action_index
            .min(self.detail_actions.len().saturating_sub(1));
        let action = self.detail_actions[index].action.clone();
        self.execute_menu_action(action);
    }

    pub fn merge_focus(&mut self, focus: Option<FocusInfo>) {
        self.snapshot.focus = focus;
    }

    pub fn request_action(&mut self, kind: PendingKind) {
        if let Err(error) = self.validate_disk_action(&kind) {
            self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "磁盘操作被拒绝", "Disk action refused")
            ));
            return;
        }
        if self.config.confirm_actions {
            let (title, body) = self.describe_action(&kind);
            self.confirm = Some(ConfirmState {
                action: PendingAction { kind, title, body },
            });
            self.action_return_mode = Some(self.mode);
            self.mode = Mode::Confirm;
        } else {
            self.execute_action(kind);
        }
    }

    fn validate_disk_action(&self, kind: &PendingKind) -> std::result::Result<(), String> {
        match kind {
            PendingKind::DiskMount { device, .. } => {
                let device = diskops::find_device(&self.snapshot, device)
                    .map_err(|error| error.to_string())?;
                diskops::mount_plan(device)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            PendingKind::DiskUnmount { device, .. } => {
                let device = diskops::find_device(&self.snapshot, device)
                    .map_err(|error| error.to_string())?;
                diskops::unmount_plan(device)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            PendingKind::DiskFormat {
                device,
                filesystem,
                label,
                ..
            } => {
                let filesystem = Filesystem::parse(filesystem)
                    .ok_or_else(|| "unknown filesystem".to_string())?;
                let device = diskops::find_device(&self.snapshot, device)
                    .map_err(|error| error.to_string())?;
                diskops::format_plan(device, filesystem, label.as_deref(), false)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            PendingKind::DiskDd { device, image, .. } => {
                let device = diskops::find_device(&self.snapshot, device)
                    .map_err(|error| error.to_string())?;
                diskops::dd_plan(std::path::Path::new(image), device, false)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            _ => Ok(()),
        }
    }

    pub fn describe_action(&self, kind: &PendingKind) -> (String, String) {
        let lang = self.lang;
        match kind {
            PendingKind::Signal {
                pid,
                signal,
                process_name,
            } => {
                let cmd = self
                    .snapshot
                    .process(*pid)
                    .map(|process| util::truncate_width(process.command_line(), 50))
                    .unwrap_or_default();
                let mut body = format!("PID {pid} · {process_name}");
                if !cmd.is_empty() {
                    body.push('\n');
                    body.push_str(&cmd);
                }
                body.push_str(&format!(
                    "\n\n{} · {}\n\n{}",
                    signal.name(),
                    signal.description(lang),
                    tr(
                        lang,
                        "信号会立即发送，操作不可撤销。",
                        "The signal is sent immediately and cannot be undone."
                    )
                ));
                (tr(lang, "确认发送信号", "Confirm signal").to_string(), body)
            }
            PendingKind::Nice {
                pid,
                nice,
                process_name,
            } => {
                let current = self
                    .snapshot
                    .process(*pid)
                    .and_then(|process| process.nice)
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "?".into());
                (
                    tr(lang, "确认调整 nice", "Confirm nice change").to_string(),
                    format!(
                        "PID {pid} · {process_name}\nnice {current} → {nice}\n\n{}",
                        tr(
                            lang,
                            "降低 nice 值（提高优先级）通常需要 root 权限。",
                            "Lowering nice (raising priority) usually requires root."
                        )
                    ),
                )
            }
            PendingKind::Affinity {
                pid,
                cpus,
                process_name,
            } => (
                tr(lang, "确认 CPU 亲和性", "Confirm CPU affinity").to_string(),
                format!(
                    "PID {pid} · {process_name}\nCPU {cpus:?}\n\n{}",
                    tr(
                        lang,
                        "进程之后只会在这些 CPU 上运行。",
                        "The process will only run on these CPUs afterwards."
                    )
                ),
            ),
            PendingKind::Service {
                name,
                action,
                scope,
            } => (
                tr(lang, "确认服务操作", "Confirm service action").to_string(),
                format!(
                    "{} {name} · {}\n{} · {}\n\n{}",
                    tr(lang, "服务", "Service"),
                    scope.label(lang),
                    action.verb(lang),
                    action.description(lang),
                    if action.is_destructive() {
                        tr(
                            lang,
                            "此操作可能中断正在运行的服务。",
                            "This may interrupt a running service.",
                        )
                    } else {
                        tr(lang, "操作会立即执行。", "The action runs immediately.")
                    }
                ),
            ),
            PendingKind::SysctlSet { key, value } => {
                let current = actions::sysctl_get(key).unwrap_or_else(|_| "?".into());
                (
                    tr(lang, "确认修改内核参数", "Confirm sysctl change").to_string(),
                    format!(
                        "{key}\n{current} → {value}\n\n{}",
                        tr(
                            lang,
                            "写入 /proc/sys 通常需要 root 权限。",
                            "Writing to /proc/sys usually requires root."
                        )
                    ),
                )
            }
            PendingKind::DiskMount { label, .. } => (
                tr(lang, "确认挂载", "Confirm mount").to_string(),
                format!(
                    "{label}\n\n{}\n\n{}",
                    tr(
                        lang,
                        "将通过 udisks 挂载，可能会弹出系统授权对话框。",
                        "The device will be mounted through udisks; an authorization dialog may appear."
                    ),
                    tr(
                        lang,
                        "按 y 确认，n 取消。",
                        "Press y to confirm, n to cancel."
                    )
                ),
            ),
            PendingKind::DiskUnmount { device, label } => (
                tr(lang, "确认卸载", "Confirm unmount").to_string(),
                format!(
                    "{label}\n{}\n\n{}",
                    device,
                    tr(
                        lang,
                        "卸载前请保存正在写入该设备的数据。",
                        "Save any data being written to this device before unmounting."
                    )
                ),
            ),
            PendingKind::DiskFormat {
                device,
                filesystem,
                label,
                device_label,
            } => {
                let fs = Filesystem::parse(filesystem)
                    .map(|fs| fs.label(lang))
                    .unwrap_or(filesystem.as_str());
                let filesystem_text = format!("{}{}", tr(lang, "文件系统: ", "Filesystem: "), fs);
                let mut body = format!(
                    "{device_label}\n{filesystem_text}\n\n{}",
                    tr(
                        lang,
                        "警告：将永久删除该设备上的全部数据，且无法撤销。",
                        "WARNING: all data on this device will be permanently erased."
                    )
                );
                if let Some(label) = label {
                    body.push_str(&format!("\n{} {label}", tr(lang, "卷标:", "Label:")));
                }
                let command = format!("sudo rtop disk format {device} --fs {filesystem} --yes");
                body.push_str(&format!(
                    "\n\n{}\n{command}",
                    tr(
                        lang,
                        "确认后会在新终端中运行（sudo 会请求密码）：",
                        "A new terminal will run this after confirmation (sudo may ask for a password):"
                    )
                ));
                (tr(lang, "确认格式化", "Confirm format").to_string(), body)
            }
            PendingKind::CloseInstance { pid, label } => (
                tr(lang, "确认关闭 rtop 实例", "Close rtop instance").to_string(),
                format!(
                    "{} PID {pid} · {label}\n\n{}",
                    tr(
                        lang,
                        "将结束该实例及其窗口",
                        "This terminates the instance and its window"
                    ),
                    tr(
                        lang,
                        "未保存的修改表/内存编辑状态会丢失。",
                        "Unsaved memory/table state will be lost."
                    )
                ),
            ),
            PendingKind::DeletePath { path, is_dir } => (
                tr(lang, "确认删除文件", "Confirm delete").to_string(),
                format!(
                    "{path}\n\n{}\n{}",
                    tr(
                        lang,
                        if *is_dir {
                            "删除空目录；非空目录会失败。"
                        } else {
                            "文件将被永久删除。"
                        },
                        if *is_dir {
                            "The empty directory is removed; non-empty directories fail."
                        } else {
                            "The file is permanently deleted."
                        }
                    ),
                    tr(lang, "此操作不可撤销。", "This cannot be undone.")
                ),
            ),
            PendingKind::ExecutePath { path } => (
                tr(lang, "确认执行文件", "Confirm execution").to_string(),
                format!(
                    "{path}\n\n{}",
                    tr(
                        lang,
                        "将在新终端中执行该文件；请确认它是可信程序。",
                        "The file runs in a new terminal; only execute trusted programs."
                    )
                ),
            ),
            PendingKind::RootRtop { args, description } => (
                tr(lang, "确认执行 root 操作", "Confirm root operation").to_string(),
                format!(
                    "{description}\n\n{}\nsudo rtop {}\n\n{}",
                    tr(lang, "命令：", "Command:"),
                    args.join(" "),
                    tr(
                        lang,
                        "将在新终端中请求 sudo 密码；完成后会自动刷新状态。",
                        "sudo will be requested in a new terminal; the view refreshes afterwards."
                    )
                ),
            ),
            PendingKind::DiskDd {
                device,
                image,
                device_label,
            } => (
                tr(lang, "确认写入镜像", "Confirm image write").to_string(),
                {
                    let command = format!("sudo rtop disk dd {image} {device} --yes");
                    format!(
                        "{image}\n→ {device_label}\n\n{}\n\n{}\n{command}",
                        tr(
                            lang,
                            "警告：将覆盖目标设备的全部内容，且无法撤销。",
                            "WARNING: the target device will be completely overwritten."
                        ),
                        tr(
                            lang,
                            "确认后会在新终端中运行（sudo 会请求密码）：",
                            "A new terminal will run this after confirmation (sudo may ask for a password):"
                        )
                    )
                },
            ),
        }
    }

    fn run_mount(&self, device: &str) -> Result<ActionMessage> {
        let device = diskops::find_device(&self.snapshot, device)?;
        let plan = diskops::mount_plan(device)?;
        diskops::execute_user(&plan)
    }

    fn run_unmount(&self, device: &str) -> Result<ActionMessage> {
        let device = diskops::find_device(&self.snapshot, device)?;
        let plan = diskops::unmount_plan(device)?;
        diskops::execute_user(&plan)
    }

    pub fn execute_action(&mut self, kind: PendingKind) {
        let lang = self.lang;
        let result: Result<ActionMessage> = match &kind {
            PendingKind::Signal { pid, signal, .. } => actions::send_signal(*pid, *signal),
            PendingKind::Nice { pid, nice, .. } => actions::set_nice(*pid, *nice),
            PendingKind::Affinity { pid, cpus, .. } => actions::set_affinity(*pid, cpus),
            PendingKind::Service {
                name,
                action,
                scope,
            } => actions::run_service_action(name, *action, *scope),
            PendingKind::SysctlSet { key, value } => {
                if crate::desktop::is_root() {
                    actions::sysctl_set(key, value)
                } else {
                    self.after_root_action();
                    crate::desktop::spawn_root_command(
                        &self.config,
                        lang,
                        &[
                            "sysctl".to_string(),
                            "-w".to_string(),
                            format!("{key}={value}"),
                        ],
                        &format!("rtop · sysctl {key}"),
                    )
                    .map(|_| {
                        ActionMessage::new(
                            "已在新终端请求 sudo 写入 sysctl。",
                            "Requested sudo sysctl write in a new terminal.",
                        )
                    })
                }
            }
            PendingKind::DiskMount { device, .. } => self.run_mount(device),
            PendingKind::DiskUnmount { device, .. } => self.run_unmount(device),
            PendingKind::DiskFormat {
                device,
                filesystem,
                label,
                ..
            } => {
                let mut args = vec![
                    "disk".to_string(),
                    "format".to_string(),
                    device.clone(),
                    "--fs".to_string(),
                    filesystem.clone(),
                    "--yes".to_string(),
                    "--lang".to_string(),
                    lang.code().to_string(),
                ];
                if let Some(label) = label {
                    args.push("--label".to_string());
                    args.push(label.clone());
                }
                self.after_root_action();
                desktop::spawn_root_rtop_command(&self.config, lang, &args).map(|_| {
                    ActionMessage::new(
                        "已在新终端中执行格式化；请查看终端输出。",
                        "Formatting was started in a new terminal; check its output.",
                    )
                })
            }
            PendingKind::DiskDd { device, image, .. } => {
                let args = vec![
                    "disk".to_string(),
                    "dd".to_string(),
                    image.clone(),
                    device.clone(),
                    "--yes".to_string(),
                    "--lang".to_string(),
                    lang.code().to_string(),
                ];
                self.after_root_action();
                desktop::spawn_root_rtop_command(&self.config, lang, &args).map(|_| {
                    ActionMessage::new(
                        "已在新终端中执行 dd；请查看终端进度。",
                        "dd was started in a new terminal; watch its progress there.",
                    )
                })
            }
            PendingKind::CloseInstance { pid, .. } => crate::instances::close(*pid).map(|_| {
                ActionMessage::new(
                    "已请求关闭该 rtop 实例。",
                    "Requested that the rtop instance exit.",
                )
            }),
            PendingKind::DeletePath { path, is_dir } => {
                let result = if *is_dir {
                    std::fs::remove_dir(path)
                } else {
                    std::fs::remove_file(path)
                };
                result
                    .map_err(crate::error::Error::Io)
                    .map(|_| ActionMessage::new("已删除选定路径。", "Removed the selected path."))
            }
            PendingKind::ExecutePath { path } => {
                desktop::spawn_executable(&self.config, lang, std::path::Path::new(path))
                    .map(|_| ActionMessage::new("已在新终端中执行。", "Started in a new terminal."))
            }
            PendingKind::RootRtop { args, .. } => {
                self.after_root_action();
                desktop::spawn_root_rtop_command(&self.config, lang, args).map(|_| {
                    ActionMessage::new(
                        "root 命令已在新终端中启动；完成后视图会自动刷新。",
                        "Root command started in a new terminal; the view will refresh automatically.",
                    )
                })
            }
        };
        match result {
            Ok(message) => self.toast_info(message.text(lang).to_string()),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(lang, "操作失败", "Action failed")
            )),
        }
        self.force_services = true;
        self.force_next_refresh();
    }

    fn watch_popup_for(&self, pid: u32) -> Option<crate::instances::InstanceRecord> {
        crate::instances::scan().into_iter().find(|record| {
            record.kind == crate::instances::InstanceKind::Popup
                && record.target_pid == Some(pid)
                && crate::instances::alive(record.pid)
        })
    }

    fn focus_watch_popup(&mut self, pid: u32) -> bool {
        let Some(record) = self.watch_popup_for(pid) else {
            return false;
        };
        let result = if record.minimized {
            crate::instances::restore(&record)
        } else {
            crate::instances::focus(&record)
        };
        match result {
            Ok(_) => true,
            Err(error) => {
                self.toast_warn(format!(
                    "{}: {error}",
                    tr(self.lang, "监视弹窗聚焦失败", "Could not focus watch popup")
                ));
                false
            }
        }
    }

    fn minimize_watch_popup(&mut self, pid: u32) {
        if let Some(record) = self.watch_popup_for(pid)
            && !record.minimized
            && let Err(error) = crate::instances::minimize(&record)
        {
            self.toast_warn(format!(
                "{}: {error}",
                tr(
                    self.lang,
                    "监视弹窗失焦失败",
                    "Could not unfocus watch popup"
                )
            ));
        }
    }

    fn toggle_watch_selected(&mut self) {
        if self.section != Section::Processes {
            self.toast_warn(tr(
                self.lang,
                "请在进程列表选中进程后再按 w",
                "Select a process in the process list before pressing w",
            ));
            return;
        }
        let Some(pid) = self.selected_process().map(|process| process.pid) else {
            return;
        };
        self.follow_focus = false;
        self.config.follow_focus = false;
        if self.watched_pid == Some(pid) {
            self.set_watch(None);
        } else {
            self.set_watch(Some(pid));
        }
    }

    fn watch_popup_target(&self) -> Option<(u32, String, String)> {
        let pid = self.watched_pid?;
        let process = self.snapshot.process(pid)?;
        Some((
            pid,
            process.name.clone(),
            process.command_line().to_string(),
        ))
    }

    fn open_watch_popup(&mut self) {
        if self.watched_pid.is_none() {
            self.toast_warn(tr(
                self.lang,
                "当前没有监视对象；先在进程上按 w",
                "No process is being watched; press w on a process first",
            ));
            return;
        }
        let Some((pid, name, title)) = self.watch_popup_target() else {
            self.toast_warn(tr(
                self.lang,
                "监视对象已退出，无法打开弹窗",
                "The watched process exited; cannot open its popup",
            ));
            return;
        };
        if self.focus_watch_popup(pid) {
            self.toast_info(format!(
                "{} PID {pid}",
                tr(self.lang, "已聚焦监视弹窗", "Focused the watch popup")
            ));
            return;
        }
        match crate::desktop::spawn_popup_locked_for_process(
            &self.config,
            Some(Section::Processes),
            self.lang,
            pid,
            &name,
            &title,
        ) {
            Ok(_) => self.toast_info(format!(
                "{} PID {pid} {name}",
                tr(self.lang, "已打开锁定监视弹窗", "Opened locked watch popup")
            )),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "监视弹窗打开失败", "Could not open watch popup")
            )),
        }
    }

    fn ensure_watch_activity(&mut self) {
        let Some(pid) = self.watched_pid else {
            self.watch_activity = None;
            return;
        };
        // If Enter/w put the process in an application scope, sample the
        // window-owning application root so network/files include renderers
        // and helper processes, not just the selected child.
        let target = self
            .app_scope
            .as_ref()
            .map(|scope| scope.root_pid)
            .unwrap_or(pid);
        if self
            .watch_activity
            .as_ref()
            .is_some_and(|activity| activity.target_pid == target)
        {
            return;
        }
        let name = self
            .snapshot
            .process(target)
            .map(|process| process.name.clone())
            .unwrap_or_else(|| format!("PID {target}"));
        self.watch_activity = Some(crate::activity::ActivityMonitor::new(target, name));
    }

    pub fn set_watch(&mut self, pid: Option<u32>) {
        self.pin_watch_selection = pid.is_some();
        if let Some(locked) = &self.locked {
            self.toast_info(format!(
                "{}: {}",
                tr(
                    self.lang,
                    "面板已锁定，不能更改监视目标",
                    "This panel is locked; the watch target cannot change"
                ),
                locked.label()
            ));
            return;
        }
        let previous = self.watched_pid;
        self.watched_pid = pid;
        self.config.watch_pid = pid;
        if previous != pid
            && let Some(previous) = previous
        {
            self.minimize_watch_popup(previous);
        }
        if let Some(pid) = pid {
            let _ = self.focus_watch_popup(pid);
        }
        self.app_scope = pid.and_then(|pid| self.app_scope_for_pid(pid));
        self.rebuild_views();
        self.ensure_watch_activity();
        match pid {
            Some(pid) => {
                let name = self
                    .snapshot
                    .process(pid)
                    .map(|process| process.name.clone())
                    .unwrap_or_default();
                self.toast_info(format!(
                    "{} PID {pid} {name}",
                    tr(self.lang, "正在监视", "Watching")
                ));
            }
            None => self.toast_info(tr(self.lang, "已取消监视", "Stopped watching")),
        }
    }

    pub fn enable_desktop(&mut self) {
        self.desktop_enabled = true;
    }

    pub fn toggle_follow_focus(&mut self) {
        if let Some(locked) = &self.locked {
            self.toast_info(format!(
                "{}: {}",
                tr(
                    self.lang,
                    "面板已锁定当前焦点进程",
                    "This panel is locked to the current focus process"
                ),
                locked.label()
            ));
            return;
        }
        self.follow_focus = !self.follow_focus;
        self.config.follow_focus = self.follow_focus;
        let explicit_target = self.watched_pid;
        if self.follow_focus {
            match self.usable_focus_pid() {
                Some(pid) => {
                    self.watched_pid = Some(pid);
                    self.config.watch_pid = Some(pid);
                    self.toast_info(format!(
                        "{}: {}",
                        tr(self.lang, "焦点跟随已开启", "Focus following enabled"),
                        self.snapshot
                            .process(pid)
                            .map(|process| process.name.clone())
                            .unwrap_or_else(|| format!("PID {pid}"))
                    ));
                }
                None => {
                    let message = if let Some(pid) = self.watched_pid {
                        format!(
                            "{} PID {pid} · {}",
                            tr(
                                self.lang,
                                "焦点跟随已开启，保留当前监视目标",
                                "Focus following enabled; keeping the selected target"
                            ),
                            tr(
                                self.lang,
                                "切换到其他窗口后自动更新",
                                "it will update when you focus another window"
                            )
                        )
                    } else {
                        tr(
                            self.lang,
                            "焦点跟随已开启；当前焦点是 rtop 所在终端，切换到目标窗口后更新",
                            "Focus following enabled; the current focus is rtop's own terminal, it will update when you focus another window",
                        )
                        .to_string()
                    };
                    self.toast_info(message);
                }
            }
            if self.desktop_enabled && self.config.watch.auto_window {
                // An explicit x -> watch target is the panel's initial anchor.
                // The watch window then follows later focus changes, but it must
                // not start on the terminal that hosts the TUI just because
                // that terminal is what the compositor currently reports.
                let initial_pid = explicit_target.or(self.watched_pid);
                match desktop::spawn_watch(&self.config, self.lang, initial_pid) {
                    Ok(_) => self.toast_info(tr(
                        self.lang,
                        "已打开独立的焦点监视窗口",
                        "Opened the separate focus-watch window",
                    )),
                    Err(error) => self.toast_warn(format!(
                        "{}: {error}",
                        tr(
                            self.lang,
                            "焦点监视窗口打开失败",
                            "Could not open the focus-watch window"
                        )
                    )),
                }
            }
        } else {
            if self.desktop_enabled {
                let _ = desktop::close_window(desktop::WATCH_APP_ID);
            }
            self.toast_info(tr(self.lang, "焦点跟随已关闭", "Focus following disabled"));
        }
    }

    pub fn set_language(&mut self, lang: Lang) {
        self.lang = lang;
        self.config.language = lang.code().to_string();
        self.toast_info(match lang {
            Lang::Zh => "界面语言已切换为中文",
            Lang::En => "Interface language switched to English",
        });
        self.force_next_refresh();
    }

    pub fn set_theme(&mut self, theme: &str) {
        self.config.theme = match theme {
            "dark" | "light" | "auto" => theme.to_string(),
            _ => "auto".to_string(),
        };
        self.dark = self.config.dark_mode();
        self.toast_info(format!(
            "{}: {}",
            tr(self.lang, "主题", "Theme"),
            match self.config.theme.as_str() {
                "dark" => tr(self.lang, "深色", "dark"),
                "light" => tr(self.lang, "浅色", "light"),
                _ => tr(self.lang, "自动", "auto"),
            }
        ));
    }

    pub fn adjust_interval(&mut self, delta_ms: i64) {
        let current = self.interval_ms as i64;
        let next = (current + delta_ms).clamp(
            crate::config::MIN_REFRESH_MS as i64,
            crate::config::MAX_REFRESH_MS as i64,
        ) as u64;
        self.interval_ms = next;
        self.config.refresh_ms = next;
        self.toast_info(format!(
            "{}: {} ms",
            tr(self.lang, "刷新间隔", "Refresh interval"),
            next
        ));
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        if let Some(instance) = self.instance.as_mut() {
            instance.set_paused(paused);
        }
        self.toast_info(if self.paused {
            tr(self.lang, "已暂停刷新", "Refreshing paused")
        } else {
            tr(self.lang, "已恢复刷新", "Refreshing resumed")
        });
    }

    pub fn toggle_pause(&mut self) {
        self.set_paused(!self.paused);
    }

    pub fn attach_instance(&mut self, instance: crate::instances::InstanceGuard) {
        self.instance = Some(instance);
    }

    pub fn open_privilege(&mut self) {
        self.privilege = Some(crate::privilege::PrivilegeReport::detect(self.lang));
        self.mode = Mode::Privilege;
    }

    fn handle_privilege_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc | KeyCode::Char('Y') | KeyCode::Char('q') => {
                self.privilege = None;
                self.mode = Mode::Normal;
            }
            KeyCode::Char('r') | KeyCode::Char('R') => {
                self.privilege = Some(crate::privilege::PrivilegeReport::detect(self.lang));
            }
            KeyCode::Char('s') | KeyCode::Char('S') => {
                if let Err(error) = crate::desktop::spawn_sudo_check(&self.config, self.lang) {
                    self.toast_error(error.to_string());
                } else {
                    self.toast_info(tr(
                        self.lang,
                        "已打开 sudo 授权终端",
                        "Opened the sudo authorization terminal",
                    ));
                }
            }
            KeyCode::Char('m') | KeyCode::Char('M') => {
                match crate::desktop::spawn_memory_setup(&self.config, self.lang) {
                    Ok(_) => self.toast_info(tr(
                        self.lang,
                        "已打开内存 helper 授权终端",
                        "Opened the memory helper authorization terminal",
                    )),
                    Err(error) => self.toast_error(error.to_string()),
                }
            }
            KeyCode::Char('p') | KeyCode::Char('P') => {
                let lines = vec![
                    format!(
                        "polkit: {}",
                        if self.privilege.as_ref().is_some_and(|report| report.polkit) {
                            "pkexec/pkcheck available"
                        } else {
                            "not detected"
                        }
                    ),
                    tr(
                        self.lang,
                        "polkit 操作由桌面认证代理弹窗；若没有 polkit，使用 S 的 sudo 终端。",
                        "polkit operations use the desktop authentication agent; if unavailable, use the S sudo terminal.",
                    )
                    .into(),
                    String::new(),
                    "pkexec --disable-internal-agent true".into(),
                    "systemctl restart <unit>   # 由 polkit agent 授权".into(),
                ];
                self.open_text_modal(
                    tr(self.lang, "polkit 授权", "polkit authorization").to_string(),
                    lines,
                );
            }
            KeyCode::Char('i') | KeyCode::Char('I') => {
                let lines = self
                    .privilege
                    .as_ref()
                    .map(crate::privilege::PrivilegeReport::setup_commands)
                    .unwrap_or_default();
                self.open_text_modal(
                    tr(
                        self.lang,
                        "helper/依赖安装命令",
                        "helper/dependency install commands",
                    )
                    .to_string(),
                    lines,
                );
            }
            _ => {}
        }
        false
    }

    pub fn open_activity(&mut self) {
        let target = self
            .locked
            .as_ref()
            .map(|locked| locked.pid)
            .or(self.watched_pid);
        let Some(pid) = target else {
            self.toast_warn(tr(
                self.lang,
                "请先锁定或监视一个进程，再打开活动记录",
                "Lock or watch a process before opening activity",
            ));
            return;
        };
        let name = self
            .snapshot
            .process(pid)
            .map(|process| process.name.clone())
            .or_else(|| self.locked.as_ref().map(|locked| locked.app.clone()))
            .unwrap_or_else(|| format!("PID {pid}"));
        self.activity = Some(crate::activity::ActivityMonitor::new(pid, name));
        self.activity_scroll = 0;
        self.mode = Mode::Activity;
    }

    fn handle_activity_key(&mut self, key: KeyEvent) -> bool {
        let Some(activity) = self.activity.as_mut() else {
            self.mode = Mode::Normal;
            return false;
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('A') | KeyCode::Char('q') => {
                let stopped = activity.stop_helpers();
                self.activity = None;
                self.mode = Mode::Normal;
                if stopped {
                    self.toast_info(tr(
                        self.lang,
                        "已关闭审计窗口并停止 helper",
                        "Closed audit windows and stopped helpers",
                    ));
                }
            }
            KeyCode::Char('p') => activity.toggle_pause(),
            KeyCode::Char('s') => {
                let kind = crate::records::RecordKind::Activity;
                self.save_default_records(kind);
            }
            KeyCode::Char('S') => {
                let kind = crate::records::RecordKind::Activity;
                self.prompt_save_records(kind, Mode::Activity);
            }
            KeyCode::Char('N') => {
                if activity.netcap_active() {
                    self.toast_info(tr(
                        self.lang,
                        "网络抓包审计已在运行；关闭其 sudo 终端即可停止",
                        "Network capture audit is already running; close its sudo terminal to stop",
                    ));
                } else {
                    let output = crate::instances::runtime_dir().join("audit").join(format!(
                        "net-{}-{}.jsonl",
                        activity.target_pid,
                        crate::timefmt::now()
                    ));
                    if let Some(parent) = output.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match crate::desktop::spawn_netcap(
                        &self.config,
                        activity.target_pid,
                        &output,
                        self.lang,
                    ) {
                        Ok(terminal) => {
                            activity.set_net_terminal(terminal);
                            activity.attach_netcap(output);
                            self.toast_info(tr(
                                self.lang,
                                "网络抓包审计已启动：在新终端输入 sudo 密码",
                                "Network capture audit started; enter the sudo password",
                            ));
                        }
                        Err(error) => self.toast_error(format!(
                            "{}: {error}",
                            tr(self.lang, "网络抓包不可用", "Network capture unavailable")
                        )),
                    }
                }
            }
            KeyCode::Char('E') => {
                if activity.ebpf_active() {
                    self.toast_info(tr(
                        self.lang,
                        "eBPF 审计已在运行；关闭其 sudo 终端即可停止",
                        "eBPF audit is already running; close its sudo terminal to stop",
                    ));
                } else {
                    let output = crate::instances::runtime_dir().join("audit").join(format!(
                        "ebpf-{}-{}.jsonl",
                        activity.target_pid,
                        crate::timefmt::now()
                    ));
                    if let Some(parent) = output.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match crate::desktop::spawn_ebpf(
                        &self.config,
                        activity.target_pid,
                        &output,
                        self.lang,
                    ) {
                        Ok(terminal) => {
                            activity.set_ebpf_terminal(terminal);
                            activity.attach_ebpf(output);
                            self.toast_info(tr(
                                self.lang,
                                "eBPF 审计已启动：在新终端输入 sudo 密码",
                                "eBPF audit started; enter the sudo password",
                            ));
                        }
                        Err(error) => self.toast_error(format!(
                            "{}: {error}",
                            tr(self.lang, "eBPF 不可用", "eBPF unavailable")
                        )),
                    }
                }
            }
            KeyCode::Char('D') => {
                if activity.deep_active() {
                    self.toast_info(tr(
                        self.lang,
                        "深度文件审计已在运行；关闭其 sudo 终端即可停止",
                        "Deep file audit is already running; close its sudo terminal to stop",
                    ));
                } else {
                    let output = crate::instances::runtime_dir().join("audit").join(format!(
                        "{}-{}.jsonl",
                        activity.target_pid,
                        crate::timefmt::now()
                    ));
                    if let Some(parent) = output.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match crate::desktop::spawn_deep_audit(
                        &self.config,
                        activity.target_pid,
                        &output,
                        self.lang,
                    ) {
                        Ok(terminal) => {
                            activity.set_deep_terminal(terminal);
                            activity.attach_deep(output);
                            self.toast_info(tr(
                                self.lang,
                                "深度审计已启动：在新终端输入 sudo 密码",
                                "Deep audit started; enter the sudo password in the new terminal",
                            ));
                        }
                        Err(error) => self.toast_error(format!(
                            "{}: {error}",
                            tr(self.lang, "深度审计不可用", "Deep audit unavailable")
                        )),
                    }
                }
            }
            KeyCode::Char('c') => {
                activity.clear();
                self.activity_scroll = 0;
            }
            KeyCode::Char('r') => activity.sample_now(&self.snapshot),
            KeyCode::Up | KeyCode::Char('k') => {
                self.activity_scroll = self.activity_scroll.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.activity_scroll = self.activity_scroll.saturating_add(1)
            }
            KeyCode::PageUp => self.activity_scroll = self.activity_scroll.saturating_sub(20),
            KeyCode::PageDown => self.activity_scroll = self.activity_scroll.saturating_add(20),
            KeyCode::Char('g') => self.activity_scroll = 0,
            KeyCode::Char('G') => self.activity_scroll = activity.events.len().saturating_sub(1),
            _ => {}
        }
        false
    }

    fn record_pid(&self, kind: crate::records::RecordKind) -> Option<u32> {
        match kind {
            crate::records::RecordKind::Activity => self
                .activity
                .as_ref()
                .map(|activity| activity.target_pid)
                .or(self.watched_pid),
            crate::records::RecordKind::FileOps => self
                .watch_activity
                .as_ref()
                .map(|activity| activity.target_pid)
                .or(self.watched_pid),
            crate::records::RecordKind::FileChanges => Some(0),
        }
    }

    fn save_records_to(
        &mut self,
        kind: crate::records::RecordKind,
        requested: Option<&std::path::Path>,
    ) {
        let Some(pid) = self.record_pid(kind) else {
            self.toast_warn(tr(self.lang, "没有可保存的记录", "No records to save"));
            return;
        };
        let path = match crate::records::resolve_path(kind, pid, requested) {
            Ok(path) => path,
            Err(error) => {
                self.toast_error(format!(
                    "{}: {error}",
                    tr(self.lang, "无法创建保存路径", "Cannot create save path")
                ));
                return;
            }
        };
        if kind == crate::records::RecordKind::FileChanges {
            match crate::records::save_file_changes(&self.file_changes, &path) {
                Ok(()) => self.toast_info(format!(
                    "{}: {}",
                    tr(self.lang, "记录已保存", "Records saved"),
                    path.display()
                )),
                Err(error) => self.toast_error(format!(
                    "{}: {error}",
                    tr(self.lang, "记录保存失败", "Could not save records")
                )),
            }
            return;
        }
        let activity = match kind {
            crate::records::RecordKind::Activity => self.activity.as_ref(),
            crate::records::RecordKind::FileOps => self.watch_activity.as_ref(),
            crate::records::RecordKind::FileChanges => None,
        };
        let Some(activity) = activity else {
            self.toast_warn(tr(self.lang, "没有可保存的记录", "No records to save"));
            return;
        };
        match crate::records::save(kind, activity, self.fileops.as_ref(), &path) {
            Ok(()) => self.toast_info(format!(
                "{}: {}",
                tr(self.lang, "记录已保存", "Records saved"),
                path.display()
            )),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "记录保存失败", "Could not save records")
            )),
        }
    }

    fn save_default_records(&mut self, kind: crate::records::RecordKind) {
        self.save_records_to(kind, None);
    }

    fn prompt_save_records(&mut self, kind: crate::records::RecordKind, return_mode: Mode) {
        let Some(pid) = self.record_pid(kind) else {
            self.toast_warn(tr(self.lang, "没有可保存的记录", "No records to save"));
            return;
        };
        let Ok(path) = crate::records::default_path(kind, pid) else {
            self.toast_error(tr(
                self.lang,
                "无法创建默认保存目录",
                "Cannot create default save directory",
            ));
            return;
        };
        self.input = TextInput::new(path.display().to_string());
        self.input_title = tr(self.lang, "保存记录路径", "Save records to").to_string();
        self.input_purpose = Some(InputPurpose::SaveRecords { kind, return_mode });
        self.mode = Mode::Input;
    }

    pub fn open_fileops(&mut self) {
        let Some(pid) = self.watched_pid else {
            self.toast_warn(tr(
                self.lang,
                "请先在进程上开启监视，再查看文件操作",
                "Watch a process first, then open file operations",
            ));
            return;
        };
        self.ensure_watch_activity();
        let Some(activity) = self.watch_activity.as_ref() else {
            self.toast_warn(tr(
                self.lang,
                "监视活动尚未就绪",
                "The watch activity is not ready yet",
            ));
            return;
        };
        let state = crate::fileops::FileOpsState::open(activity, self.lang);
        if state.entries.is_empty() {
            self.toast_info(format!(
                "{} PID {pid}",
                tr(
                    self.lang,
                    "尚无文件操作记录；等待进程打开或写入文件",
                    "No file operations yet; wait for the process to open or write files"
                )
            ));
        }
        self.fileops = Some(state);
        self.mode = Mode::FileOps;
    }

    fn handle_fileops_key(&mut self, key: KeyEvent) -> bool {
        let Some(state) = self.fileops.as_mut() else {
            self.mode = Mode::Normal;
            return false;
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.fileops = None;
                self.mode = Mode::Normal;
            }
            KeyCode::Up | KeyCode::Char('k') => state.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => state.move_selection(1),
            KeyCode::PageUp => {
                if state.content.is_some() {
                    state.scroll_content(-10);
                } else {
                    state.move_selection(-10);
                }
            }
            KeyCode::PageDown => {
                if state.content.is_some() {
                    state.scroll_content(10);
                } else {
                    state.move_selection(10);
                }
            }
            KeyCode::Home | KeyCode::Char('g') => {
                state.selected = 0;
                state.content = None;
            }
            KeyCode::End | KeyCode::Char('G') => {
                state.selected = state.entries.len().saturating_sub(1);
                state.content = None;
            }
            KeyCode::Enter => state.toggle_content(),
            KeyCode::Char('s') => {
                let kind = crate::records::RecordKind::FileOps;
                self.save_default_records(kind);
            }
            KeyCode::Char('S') => {
                let kind = crate::records::RecordKind::FileOps;
                self.prompt_save_records(kind, Mode::FileOps);
            }
            KeyCode::Char('r') | KeyCode::Char('R') => {
                self.ensure_watch_activity();
                if let Some(activity) = self.watch_activity.as_ref() {
                    self.fileops = Some(crate::fileops::FileOpsState::open(activity, self.lang));
                }
            }
            KeyCode::Char('o') | KeyCode::Char('O') => {
                let Some(path) = state.selected_entry().map(|entry| entry.path.clone()) else {
                    return false;
                };
                match crate::desktop::spawn_files_window(&self.config, self.lang, &path) {
                    Ok(_) => self.toast_info(tr(
                        self.lang,
                        "已在新窗口打开路径",
                        "Opened the path in a new window",
                    )),
                    Err(error) => self.toast_error(format!(
                        "{}: {error}",
                        tr(self.lang, "打开路径失败", "Could not open the path")
                    )),
                }
            }
            _ => {}
        }
        false
    }

    pub fn open_files(&mut self, path: impl Into<std::path::PathBuf>) {
        let path = path.into();
        let name = if path.is_file() {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        } else {
            None
        };
        let mut browser = if self.is_locked() {
            let scopes = self.locked_file_scopes();
            if scopes.is_empty() {
                self.toast_warn(tr(
                    self.lang,
                    "锁定进程没有可浏览的 cwd/可执行文件目录",
                    "The locked process has no browsable cwd or executable directory",
                ));
                return;
            }
            crate::files::FileBrowser::open_scoped(path, scopes)
        } else {
            crate::files::FileBrowser::open(path)
        };
        if let Some(name) = name {
            browser.select_name(&name);
        }
        self.files = Some(browser);
        self.mode = Mode::Files;
    }

    fn locked_file_scopes(&self) -> Vec<PathBuf> {
        let Some(process) = self.locked_process() else {
            return Vec::new();
        };
        let mut scopes = Vec::new();
        if let Some(cwd) = process.cwd.as_deref()
            && !cwd.is_empty()
            && let Ok(path) = std::fs::canonicalize(cwd)
            && path.is_dir()
            && path != std::path::Path::new("/")
        {
            scopes.push(path);
        }
        if let Some(exe) = process.exe.as_deref()
            && let Some(parent) = std::path::Path::new(exe).parent()
            && let Ok(path) = std::fs::canonicalize(parent)
            && path.is_dir()
            && path != std::path::Path::new("/")
            && !scopes.contains(&path)
        {
            scopes.push(path);
        }
        scopes
    }

    fn open_files_from_context(&mut self) {
        if self.is_locked() {
            if let Some(path) = self.locked_file_scopes().first().cloned() {
                self.open_files(path);
            } else {
                self.toast_warn(tr(
                    self.lang,
                    "锁定进程没有可浏览的 cwd/可执行目录",
                    "The locked process has no browsable cwd or executable directory",
                ));
            }
            return;
        }
        let path = match self.section {
            Section::Disks => self.selected_disk().map(|disk| disk.mount_point.clone()),
            Section::Hardware => self.selected_block_device().and_then(|device| {
                device.mountpoints.first().cloned().or_else(|| {
                    self.snapshot
                        .hardware
                        .block_devices
                        .iter()
                        .find(|child| {
                            child.parent.as_deref() == Some(device.name.as_str())
                                && !child.mountpoints.is_empty()
                        })
                        .and_then(|child| child.mountpoints.first().cloned())
                })
            }),
            _ => None,
        };
        match path {
            Some(path) => self.open_files(path),
            None => self.toast_warn(tr(
                self.lang,
                "当前选中对象没有可浏览的挂载点",
                "The selected object has no browsable mountpoint",
            )),
        }
    }

    fn close_files(&mut self) {
        self.files = None;
        self.mode = Mode::Normal;
    }

    fn handle_files_key(&mut self, key: KeyEvent) -> bool {
        let (close, root_request, view_request, editor_request) = {
            let Some(files) = self.files.as_mut() else {
                self.mode = Mode::Normal;
                return false;
            };
            files.handle_key(key);
            (
                files.should_close,
                files.take_root_request(),
                files.take_view_request(),
                files.take_editor_request(),
            )
        };
        if close {
            self.close_files();
            return false;
        }
        if let Some(args) = root_request {
            self.request_action(PendingKind::RootRtop {
                args,
                description: "文件操作（sudo）".to_string(),
            });
            return false;
        }
        if let Some(path) = view_request {
            self.open_app_chooser(&path, crate::apps::AppPurpose::View, Mode::Files);
        }
        if let Some((path, root)) = editor_request {
            if root {
                match crate::desktop::spawn_editor(&self.config, &path, true, self.lang) {
                    Ok(_) => self.toast_info(tr(
                        self.lang,
                        "已在新终端打开 sudo 编辑器；保存后文件浏览器会自动刷新",
                        "Opened the sudo editor; the browser refreshes after saving",
                    )),
                    Err(error) => self.toast_error(format!(
                        "{}: {error}",
                        tr(self.lang, "无法打开编辑器", "Cannot open editor")
                    )),
                }
            } else {
                self.open_app_chooser(&path, crate::apps::AppPurpose::Edit, Mode::Files);
            }
        }
        false
    }

    pub fn open_instances(&mut self) {
        self.refresh_instances();
        self.instance_selected = self
            .instances
            .iter()
            .position(|record| record.pid == std::process::id())
            .unwrap_or(0);
        self.mode = Mode::Instances;
        self.instances_loaded = Instant::now();
    }

    pub fn refresh_instances(&mut self) {
        let selected = self
            .instances
            .get(self.instance_selected)
            .map(|record| record.pid);
        self.instances = crate::instances::scan();
        if let Some(pid) = selected
            && let Some(index) = self.instances.iter().position(|record| record.pid == pid)
        {
            self.instance_selected = index;
        }
        self.instance_selected = self
            .instance_selected
            .min(self.instances.len().saturating_sub(1));
        self.instances_loaded = Instant::now();
    }

    fn instance_selected_record(&self) -> Option<&crate::instances::InstanceRecord> {
        self.instances.get(self.instance_selected)
    }

    fn handle_instances_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc | KeyCode::Char('o') | KeyCode::Char('q') => {
                self.mode = Mode::Normal;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.instance_selected = self.instance_selected.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if !self.instances.is_empty() {
                    self.instance_selected =
                        (self.instance_selected + 1).min(self.instances.len() - 1);
                }
            }
            KeyCode::Char('g') => self.instance_selected = 0,
            KeyCode::Char('G') => {
                self.instance_selected = self.instances.len().saturating_sub(1);
            }
            KeyCode::Char('r') => self.refresh_instances(),
            KeyCode::Char('p') => {
                let Some(record) = self.instance_selected_record().cloned() else {
                    return false;
                };
                if record.pid == std::process::id() {
                    self.set_paused(!self.paused);
                } else if record.paused {
                    match crate::instances::resume(record.pid) {
                        Ok(()) => self.toast_info(tr(self.lang, "已请求恢复", "Resume requested")),
                        Err(error) => self.toast_error(error.to_string()),
                    }
                } else {
                    match crate::instances::pause(record.pid) {
                        Ok(()) => self.toast_info(tr(self.lang, "已请求暂停", "Pause requested")),
                        Err(error) => self.toast_error(error.to_string()),
                    }
                }
                self.refresh_instances();
            }
            KeyCode::Char('m') => {
                let Some(record) = self.instance_selected_record().cloned() else {
                    return false;
                };
                match crate::instances::toggle_minimized(&record) {
                    Ok(updated) => {
                        self.toast_info(if updated.minimized {
                            tr(self.lang, "已最小化", "Minimized")
                        } else {
                            tr(self.lang, "已恢复窗口", "Window restored")
                        });
                        self.refresh_instances();
                    }
                    Err(error) => self.toast_error(format!(
                        "{}: {error}",
                        tr(self.lang, "窗口操作失败", "Window operation failed")
                    )),
                }
            }
            KeyCode::Char('x') => {
                let Some(record) = self.instance_selected_record().cloned() else {
                    return false;
                };
                if record.pid == std::process::id() {
                    self.toast_warn(tr(
                        self.lang,
                        "当前实例请按 q 退出，不能从自身管理器关闭",
                        "Press q to exit the current instance; it cannot close itself here",
                    ));
                } else {
                    self.request_action(PendingKind::CloseInstance {
                        pid: record.pid,
                        label: record.target_label(),
                    });
                }
            }
            _ => {}
        }
        false
    }

    fn handle_instance_command(&mut self) {
        let Some(command) = self
            .instance
            .as_ref()
            .and_then(|instance| instance.take_command())
        else {
            return;
        };
        match command {
            crate::instances::InstanceCommand::Pause => self.set_paused(true),
            crate::instances::InstanceCommand::Resume => self.set_paused(false),
            crate::instances::InstanceCommand::Close => self.should_quit = true,
        }
    }

    pub fn save_config(&mut self) {
        self.config.theme = if self.dark { "dark" } else { "light" }.to_string();
        match self.config.save() {
            Ok(path) => self.toast_info(format!(
                "{}: {}",
                tr(self.lang, "配置已保存", "Configuration saved"),
                path.display()
            )),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "保存配置失败", "Failed to save configuration")
            )),
        }
    }

    fn expand_path(&self, path: &str) -> PathBuf {
        if let Some(rest) = path.strip_prefix("~/")
            && let Some(home) = std::env::var_os("HOME")
        {
            return PathBuf::from(home).join(rest);
        }
        PathBuf::from(path)
    }

    pub fn export_with(&mut self, format: ExportFormat, path: Option<String>) {
        let target = match path {
            Some(path) => self.expand_path(&path),
            None => self
                .config
                .export_dir()
                .join(export::default_filename(format)),
        };
        match export::export_to(&self.snapshot, format, &target, self.lang) {
            Ok(path) => self.toast_info(export::export_message(&path, self.lang)),
            Err(error) => self.toast_error(format!(
                "{}: {error}",
                tr(self.lang, "导出失败", "Export failed")
            )),
        }
    }

    pub fn export_selected_format(&mut self) {
        let format = ExportFormat::ALL
            .get(self.export_index)
            .copied()
            .unwrap_or(ExportFormat::Json);
        self.export_with(format, None);
        self.mode = Mode::Normal;
    }

    fn device_label(&self, path: &str) -> String {
        self.snapshot
            .hardware
            .block_devices
            .iter()
            .find(|device| device.path == path || device.name == path)
            .map(|device| {
                format!(
                    "{} · {} · {}",
                    device.path,
                    util::human_bytes(device.size_bytes),
                    device.model.as_deref().unwrap_or("—")
                )
            })
            .unwrap_or_else(|| path.to_string())
    }

    fn locked_command_error(&self, command: &PaletteCommand) -> Option<String> {
        if !self.is_locked() {
            return None;
        }
        let process_allowed = |pid: u32| {
            let Some(locked) = &self.locked else {
                return false;
            };
            pid == locked.pid || self.related_pids(locked.pid).contains(&pid)
        };
        let denied = |what: &str| {
            Some(format!(
                "{}: {what}",
                tr(
                    self.lang,
                    "锁定面板只允许操作锁定进程；请在独立 rtop 中执行",
                    "A locked panel only operates on its target; use standalone rtop"
                )
            ))
        };
        match command {
            PaletteCommand::Signal { pid, .. }
            | PaletteCommand::Nice { pid, .. }
            | PaletteCommand::Affinity { pid, .. } => {
                if !process_allowed(*pid) {
                    return denied("其他进程");
                }
            }
            PaletteCommand::Service { name, .. } => {
                let unit = self.locked_service_unit();
                if unit.as_deref() != Some(name.as_str()) {
                    return denied("其他 systemd 服务");
                }
            }
            PaletteCommand::Export { .. } => {
                return denied("全系统导出");
            }
            PaletteCommand::DiskList
            | PaletteCommand::DiskMount(_)
            | PaletteCommand::DiskUnmount(_)
            | PaletteCommand::DiskFormat { .. }
            | PaletteCommand::DiskDd { .. }
            | PaletteCommand::DiskTable(_)
            | PaletteCommand::DiskBackup(_)
            | PaletteCommand::DiskPartition(_)
            | PaletteCommand::DiskRepairWindows { .. }
            | PaletteCommand::NetShow(_)
            | PaletteCommand::NetVpnList
            | PaletteCommand::NetProxyShow
            | PaletteCommand::NetAction(_)
            | PaletteCommand::SysctlGet(_)
            | PaletteCommand::SysctlSet { .. }
            | PaletteCommand::SysctlList(_) => {
                return denied("主机磁盘/网络/sysctl");
            }
            _ => {}
        }
        None
    }

    pub fn execute_command(&mut self, command: PaletteCommand) {
        if let Some(error) = self.locked_command_error(&command) {
            self.toast_warn(error);
            return;
        }
        match command {
            PaletteCommand::Help => self.open_help(),
            PaletteCommand::Quit => self.should_quit = true,
            PaletteCommand::Section(section) => self.set_section(section),
            PaletteCommand::Sort { key, descending } => {
                self.sort = key;
                if let Some(descending) = descending {
                    self.sort_desc = descending;
                }
                self.rebuild_views();
                self.toast_info(format!(
                    "{}: {} {}",
                    tr(self.lang, "排序", "Sort"),
                    self.sort.label(self.lang),
                    if self.sort_desc { "↓" } else { "↑" }
                ));
            }
            PaletteCommand::Filter(text) => {
                match self.section {
                    Section::Processes => self.process_filter = text,
                    Section::Services => self.service_filter = text,
                    _ => self.process_filter = text,
                }
                self.rebuild_views();
                self.toast_info(format!(
                    "{}: {}",
                    tr(self.lang, "过滤", "Filter"),
                    self.current_filter()
                ));
            }
            PaletteCommand::ClearFilter => self.clear_filter(),
            PaletteCommand::Export { format, path } => self.export_with(format, path),
            PaletteCommand::Signal { pid, signal } => {
                let name = self
                    .snapshot
                    .process(pid)
                    .map(|process| process.name.clone())
                    .unwrap_or_else(|| format!("PID {pid}"));
                self.request_action(PendingKind::Signal {
                    pid,
                    signal,
                    process_name: name,
                });
            }
            PaletteCommand::Nice { pid, nice } => {
                let name = self
                    .snapshot
                    .process(pid)
                    .map(|process| process.name.clone())
                    .unwrap_or_else(|| format!("PID {pid}"));
                self.request_action(PendingKind::Nice {
                    pid,
                    nice,
                    process_name: name,
                });
            }
            PaletteCommand::Affinity { pid, cpus } => {
                let name = self
                    .snapshot
                    .process(pid)
                    .map(|process| process.name.clone())
                    .unwrap_or_else(|| format!("PID {pid}"));
                self.request_action(PendingKind::Affinity {
                    pid,
                    cpus,
                    process_name: name,
                });
            }
            PaletteCommand::Service {
                name,
                action,
                scope,
            } => {
                let scope = scope.unwrap_or_else(|| {
                    self.snapshot
                        .services
                        .iter()
                        .find(|service| service.name == name)
                        .map(|service| service.scope)
                        .unwrap_or(ServiceScope::System)
                });
                self.request_action(PendingKind::Service {
                    name,
                    action,
                    scope,
                });
            }
            PaletteCommand::DiskList => {
                let lines = self
                    .snapshot
                    .hardware
                    .block_devices
                    .iter()
                    .map(|device| {
                        format!(
                            "{:<18} {:>10} {:<10} {}{}",
                            device.path,
                            util::human_bytes(device.size_bytes),
                            device.kind,
                            if device.mountpoints.is_empty() {
                                tr(self.lang, "未挂载", "unmounted").to_string()
                            } else {
                                device.mountpoints.join(", ")
                            },
                            if device.is_system {
                                format!("  [{}]", tr(self.lang, "系统", "system"))
                            } else if device.removable {
                                format!("  [{}]", tr(self.lang, "可移动", "removable"))
                            } else {
                                String::new()
                            }
                        )
                    })
                    .collect::<Vec<_>>();
                self.open_text_modal(
                    format!("{} · {}", tr(self.lang, "磁盘", "Disks"), lines.len()),
                    lines,
                );
            }
            PaletteCommand::DiskMount(device) => {
                let label = self.device_label(&device);
                self.request_action(PendingKind::DiskMount { device, label });
            }
            PaletteCommand::DiskUnmount(device) => {
                let label = self.device_label(&device);
                self.request_action(PendingKind::DiskUnmount { device, label });
            }
            PaletteCommand::DiskFormat {
                device,
                filesystem,
                label,
            } => {
                let device_label = self.device_label(&device);
                self.request_action(PendingKind::DiskFormat {
                    device,
                    filesystem,
                    label,
                    device_label,
                });
            }
            PaletteCommand::DiskDd { image, device } => {
                let device_label = self.device_label(&device);
                self.request_action(PendingKind::DiskDd {
                    device,
                    image,
                    device_label,
                });
            }
            PaletteCommand::DiskTable(device) => {
                let lines = match partops::rows(&device) {
                    Ok(rows) => rows
                        .into_iter()
                        .map(|row| {
                            format!(
                                "{:<18} {:>10} {:<10} {:<12} {:<18} {}",
                                row.path,
                                util::human_bytes(row.size_bytes),
                                row.kind,
                                row.fstype.as_deref().unwrap_or("—"),
                                row.type_name.as_deref().unwrap_or("—"),
                                if row.mountpoints.is_empty() {
                                    "—".into()
                                } else {
                                    row.mountpoints.join(",")
                                }
                            )
                        })
                        .collect(),
                    Err(error) => vec![error.to_string()],
                };
                self.open_text_modal(
                    format!("{} · {device}", tr(self.lang, "分区表", "Partition table")),
                    lines,
                );
            }
            PaletteCommand::DiskBackup(device) => {
                self.request_action(PendingKind::RootRtop {
                    args: vec!["disk".into(), "backup".into(), device.clone()],
                    description: format!(
                        "{} {device}",
                        tr(self.lang, "备份分区表", "Back up partition table")
                    ),
                });
            }
            PaletteCommand::DiskPartition(action) => {
                let args = partops::cli_args(&action);
                let description = partops::PartitionAction::describe(&action);
                self.request_action(PendingKind::RootRtop { args, description });
            }
            PaletteCommand::DiskRepairWindows {
                device,
                esp,
                windows,
                table,
            } => {
                let rows = partops::rows(&device);
                let (auto_windows, auto_esp) = rows
                    .as_ref()
                    .map(|rows| partops::detect_windows(rows))
                    .unwrap_or((None, None));
                let windows = windows.or(auto_windows);
                let esp = esp.or(auto_esp);
                let table = table.or_else(|| partops::detect_table(&device));
                let Some(table) = table else {
                    self.toast_warn(tr(
                        self.lang,
                        "无法识别分区表类型，请用 :disk repair-windows <盘> --table gpt|msdos",
                        "Cannot detect the partition table; pass --table gpt|msdos",
                    ));
                    return;
                };
                match (windows, esp) {
                    (Some(windows), Some(esp)) => {
                        let action = partops::PartitionAction::RepairWindows {
                            device,
                            esp,
                            windows,
                            table,
                        };
                        self.request_action(PendingKind::RootRtop {
                            args: partops::cli_args(&action),
                            description: format!("{action:?}"),
                        });
                    }
                    _ => self.toast_warn(tr(
                        self.lang,
                        "无法自动识别 ESP/Windows 分区，请用 :disk repair-windows <盘> --esp N --windows N",
                        "Cannot detect ESP/Windows partitions; use :disk repair-windows DEVICE --esp N --windows N",
                    )),
                }
            }
            PaletteCommand::NetShow(interface) => {
                let names = interface
                    .map(|name| vec![name])
                    .unwrap_or_else(netops::interfaces);
                let mut lines = Vec::new();
                for name in names {
                    match netops::inspect(&name) {
                        Ok(details) => {
                            lines.push(format!(
                                "{}: {} · {}{}",
                                details.interface,
                                details.state,
                                details.connection.unwrap_or_else(|| tr(
                                    self.lang,
                                    "未连接",
                                    "no connection"
                                )
                                .into()),
                                details
                                    .gateway
                                    .map(|gateway| format!(" · gw {gateway}"))
                                    .unwrap_or_default()
                            ));
                            if !details.dns.is_empty() {
                                lines.push(format!("  DNS: {}", details.dns.join(", ")));
                            }
                            if !details.addresses.is_empty() {
                                lines.push(format!("  {}", details.addresses.join(", ")));
                            }
                            for vpn in details.vpns {
                                lines.push(format!(
                                    "  VPN: {} ({}{})",
                                    vpn.name,
                                    vpn.kind,
                                    vpn.device
                                        .map(|device| format!(" · {device}"))
                                        .unwrap_or_default()
                                ));
                            }
                            if let Some(proxy) = details.proxy.http.or(details.proxy.https) {
                                lines.push(format!("  proxy: {proxy}"));
                            }
                        }
                        Err(error) => lines.push(format!("{name}: {error}")),
                    }
                }
                self.open_text_modal(
                    tr(self.lang, "网络配置", "Network configuration").to_string(),
                    lines,
                );
            }
            PaletteCommand::NetVpnList => {
                let lines = netops::vpns()
                    .into_iter()
                    .map(|vpn| {
                        format!(
                            "{} · {} {}",
                            vpn.name,
                            vpn.kind,
                            vpn.device.unwrap_or_else(|| "—".into())
                        )
                    })
                    .collect::<Vec<_>>();
                self.open_text_modal(
                    tr(self.lang, "VPN / WireGuard", "VPN / WireGuard").to_string(),
                    lines,
                );
            }
            PaletteCommand::NetProxyShow => {
                let proxy = netops::proxy();
                let lines = serde_json::to_string_pretty(&proxy)
                    .unwrap_or_else(|_| "{}".into())
                    .lines()
                    .map(str::to_string)
                    .collect();
                self.open_text_modal(
                    tr(self.lang, "代理设置", "Proxy settings").to_string(),
                    lines,
                );
            }
            PaletteCommand::Files(path) => {
                let path = path.unwrap_or_else(|| {
                    self.selected_disk()
                        .map(|disk| PathBuf::from(&disk.mount_point))
                        .unwrap_or_else(|| {
                            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
                        })
                });
                self.open_files(path);
            }
            PaletteCommand::NetAction(action) => {
                if matches!(action, netops::NetAction::Mirror) {
                    let message = netops::execute(&action, false)
                        .map(|message| message.text(self.lang).to_string())
                        .unwrap_or_else(|error| error.to_string());
                    self.open_text_modal(
                        tr(self.lang, "软件源镜像", "Package mirrors").to_string(),
                        message.lines().map(str::to_string).collect(),
                    );
                } else {
                    self.request_action(PendingKind::RootRtop {
                        args: netops::cli_args(&action),
                        description: netops::NetAction::describe(&action),
                    });
                }
            }
            PaletteCommand::Refresh(ms) => {
                let next = ms.clamp(crate::config::MIN_REFRESH_MS, crate::config::MAX_REFRESH_MS);
                self.interval_ms = next;
                self.config.refresh_ms = next;
                self.toast_info(format!(
                    "{}: {} ms",
                    tr(self.lang, "刷新间隔", "Refresh interval"),
                    next
                ));
                self.force_next_refresh();
            }
            PaletteCommand::Pause => {
                if !self.paused {
                    self.toggle_pause();
                }
            }
            PaletteCommand::Resume => {
                if self.paused {
                    self.toggle_pause();
                }
            }
            PaletteCommand::Theme(theme) => self.set_theme(&theme),
            PaletteCommand::Language(lang) => self.set_language(lang),
            PaletteCommand::Watch(pid) => {
                if pid.is_some() {
                    self.follow_focus = false;
                    self.config.follow_focus = false;
                }
                self.set_watch(pid);
            }
            PaletteCommand::FollowFocus(on) => {
                if on != self.follow_focus {
                    self.toggle_follow_focus();
                }
            }
            PaletteCommand::SysctlGet(key) => match actions::sysctl_get(&key) {
                Ok(value) => self.toast_info(format!("{key} = {value}")),
                Err(error) => self.toast_error(format!(
                    "{}: {error}",
                    tr(self.lang, "读取失败", "Read failed")
                )),
            },
            PaletteCommand::SysctlSet { key, value } => {
                self.request_action(PendingKind::SysctlSet { key, value });
            }
            PaletteCommand::SysctlList(prefix) => match actions::sysctl_list(&prefix) {
                Ok(entries) => {
                    let lines = entries
                        .into_iter()
                        .map(|(key, value)| format!("{key} = {value}"))
                        .collect::<Vec<_>>();
                    let title = format!(
                        "{}: {}",
                        tr(self.lang, "内核参数", "sysctl"),
                        if prefix.is_empty() {
                            tr(self.lang, "全部", "all")
                        } else {
                            &prefix
                        }
                    );
                    self.open_text_modal(title, lines);
                }
                Err(error) => self.toast_error(format!(
                    "{}: {error}",
                    tr(self.lang, "读取失败", "Read failed")
                )),
            },
            PaletteCommand::SaveConfig => self.save_config(),
        }
    }

    pub fn refresh(&mut self) {
        let options = self.collect_options();
        let invalidate_services = self.force_services;
        if let Some(collector) = self.collector.as_mut() {
            if invalidate_services {
                collector.invalidate_services();
            }
            let started = Instant::now();
            let snapshot = collector.collect(&options);
            self.apply_snapshot(snapshot, started.elapsed());
        }
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot, elapsed: Duration) {
        self.snapshot = snapshot;
        self.last_sample_ms = elapsed.as_millis();
        self.collecting = false;
        self.force_services = false;
        if let Some(pid) = self.locked.as_ref().map(|locked| locked.pid) {
            self.watched_pid = Some(pid);
            self.config.watch_pid = Some(pid);
            self.follow_focus = false;
            self.config.follow_focus = false;
            self.refresh_locked_process_data();
        } else if self.follow_focus
            && let Some(pid) = self.usable_focus_pid()
        {
            self.watched_pid = Some(pid);
            self.config.watch_pid = Some(pid);
        }
        self.rebuild_views();
        if self.section == Section::Network && self.detail {
            self.refresh_network_details();
        }
        self.push_history();
        self.last_refresh = Instant::now();
    }

    fn after_root_action(&mut self) {
        self.refresh_burst_until = Some(Instant::now() + Duration::from_secs(15));
        self.force_next_refresh();
    }

    pub fn force_next_refresh(&mut self) {
        let interval = Duration::from_millis(self.interval_ms);
        self.last_refresh = Instant::now()
            .checked_sub(interval)
            .unwrap_or_else(Instant::now);
    }

    pub fn tick(&mut self) {
        self.handle_instance_command();
        crate::netactivity::update_records(
            &mut self.net_records,
            &self.snapshot,
            crate::timefmt::now(),
        );
        self.rebuild_net_view();
        if let Some(files) = self.files.as_mut() {
            files.tick();
        }
        if let Some(activity) = self.activity.as_mut() {
            activity.tick(&self.snapshot);
        }
        self.ensure_watch_activity();
        if let Some(activity) = self.watch_activity.as_mut() {
            activity.tick(&self.snapshot);
        }
        if self.section == Section::Disks && self.watched_pid.is_none() && !self.is_locked() {
            let selected_key = self
                .file_changes
                .events
                .get(self.file_changes_selected)
                .map(|event| (event.at, event.pid, event.path.clone()));
            self.file_changes.tick(&self.snapshot);
            if let Some(key) = selected_key
                && let Some(index) = self.file_changes.events.iter().position(|event| {
                    event.at == key.0 && event.pid == key.1 && event.path == key.2
                })
            {
                self.file_changes_selected = index;
            } else {
                self.file_changes_selected = self
                    .file_changes_selected
                    .min(self.file_changes.events.len().saturating_sub(1));
            }
        }
        if self.mode == Mode::Instances
            && self.instances_loaded.elapsed() >= Duration::from_millis(500)
        {
            self.refresh_instances();
        }
        if let Some(memory) = self.memory.as_mut() {
            memory.tick();
            if memory.setup_requested {
                memory.setup_requested = false;
                match desktop::spawn_memory_setup(&self.config, self.lang) {
                    Ok(_) => {
                        if let Some(memory) = self.memory.as_mut() {
                            memory.begin_setup_wait();
                        }
                        self.toast_info(tr(
                            self.lang,
                            "已打开权限设置终端；授权后会自动重试",
                            "Opened permission setup; it will retry automatically",
                        ));
                    }
                    Err(error) => self.toast_error(format!(
                        "{}: {error}",
                        tr(
                            self.lang,
                            "无法打开权限设置",
                            "Cannot open permission setup"
                        )
                    )),
                }
            }
        }
        if let Some(toast) = &self.toast
            && !toast.visible()
        {
            self.toast = None;
        }
        // Pick up completed background samples without blocking the event loop.
        let results: Vec<SamplerResult> = self
            .sampler
            .as_ref()
            .map(|sampler| sampler.results.try_iter().collect())
            .unwrap_or_default();
        for result in results {
            self.apply_snapshot(result.snapshot, result.elapsed);
        }
        if let Some(until) = self.refresh_burst_until {
            if Instant::now() < until {
                if self.last_refresh.elapsed() >= Duration::from_secs(2) {
                    self.force_next_refresh();
                }
            } else {
                self.refresh_burst_until = None;
            }
        }
        if self.paused || self.last_refresh.elapsed() < Duration::from_millis(self.interval_ms) {
            return;
        }
        if let Some(sampler) = &self.sampler {
            if self.collecting {
                return;
            }
            let request = SamplerRequest {
                options: self.collect_options(),
                invalidate_services: self.force_services,
            };
            if sampler.requests.send(request).is_ok() {
                self.collecting = true;
                self.last_refresh = Instant::now();
            }
            return;
        }
        if self.collector.is_some() {
            self.refresh();
        }
    }

    /// Handle one key event. Returns \`true\` when the app should quit.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return self.should_quit;
        }
        match self.mode {
            Mode::Instances => return self.handle_instances_key(key),
            Mode::Files => return self.handle_files_key(key),
            Mode::Activity => return self.handle_activity_key(key),
            Mode::Privilege => return self.handle_privilege_key(key),
            Mode::FileOps => return self.handle_fileops_key(key),
            Mode::Help => {
                match key.code {
                    KeyCode::Char('j') | KeyCode::Down => self.help_scroll += 1,
                    KeyCode::Char('k') | KeyCode::Up => {
                        self.help_scroll = self.help_scroll.saturating_sub(1)
                    }
                    KeyCode::PageDown => self.help_scroll += 10,
                    KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(10),
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::F(1) => {
                        self.mode = Mode::Normal
                    }
                    _ => {}
                }
                return self.should_quit;
            }
            Mode::Text => {
                let scroll = self.text_modal.as_mut().map(|modal| &mut modal.scroll);
                match key.code {
                    KeyCode::Char('j') | KeyCode::Down => {
                        if let Some(scroll) = scroll {
                            *scroll += 1;
                        }
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        if let Some(scroll) = scroll {
                            *scroll = scroll.saturating_sub(1);
                        }
                    }
                    KeyCode::PageDown => {
                        if let Some(scroll) = scroll {
                            *scroll += 10;
                        }
                    }
                    KeyCode::PageUp => {
                        if let Some(scroll) = scroll {
                            *scroll = scroll.saturating_sub(10);
                        }
                    }
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter => {
                        self.mode = self.text_return_mode.take().unwrap_or(Mode::Normal);
                        self.text_modal = None;
                    }
                    _ => {}
                }
                return self.should_quit;
            }
            Mode::Palette => {
                let suggestion_count = commands::suggestions(&self.palette_input.value, 8).len();
                match key.code {
                    KeyCode::Esc => self.mode = Mode::Normal,
                    KeyCode::Enter => {
                        let input = self.palette_input.value.clone();
                        match commands::parse(&input) {
                            Ok(command) => {
                                self.mode = Mode::Normal;
                                self.execute_command(command);
                            }
                            Err(error) => {
                                self.toast_error(format!(
                                    "{}: {error}",
                                    tr(self.lang, "命令错误", "Command error")
                                ));
                            }
                        }
                    }
                    KeyCode::Tab => {
                        if let Some(help) =
                            commands::suggestions(&self.palette_input.value, 1).first()
                        {
                            let name = help
                                .usage
                                .trim_start_matches(':')
                                .split_whitespace()
                                .next()
                                .unwrap_or("");
                            self.palette_input.set(format!("{name} "));
                            self.palette_selected = 0;
                        }
                    }
                    KeyCode::Up => {
                        if suggestion_count > 0 {
                            self.palette_selected = self.palette_selected.saturating_sub(1);
                        }
                    }
                    KeyCode::Down => {
                        if suggestion_count > 0 {
                            self.palette_selected =
                                (self.palette_selected + 1).min(suggestion_count - 1);
                        }
                    }
                    _ => {
                        self.palette_input.handle_key(&key);
                        self.palette_selected = 0;
                    }
                }
                return self.should_quit;
            }
            Mode::Filter => {
                match key.code {
                    KeyCode::Esc => {
                        match self.section {
                            Section::Processes => self.process_filter = self.filter_backup.clone(),
                            Section::Services => self.service_filter = self.filter_backup.clone(),
                            Section::Network => self.net_filter = self.filter_backup.clone(),
                            _ => {}
                        }
                        self.rebuild_views();
                        self.rebuild_net_view();
                        self.mode = Mode::Normal;
                    }
                    KeyCode::Enter => {
                        self.mode = Mode::Normal;
                        let count = match self.section {
                            Section::Processes => self.process_view.len(),
                            Section::Services => self.service_view.len(),
                            Section::Network => self.net_view.len(),
                            _ => 0,
                        };
                        self.toast_info(format!("{}: {}", tr(self.lang, "匹配", "matches"), count));
                    }
                    KeyCode::Up => self.move_selection(-1),
                    KeyCode::Down => self.move_selection(1),
                    _ => {
                        if self.filter_input.handle_key(&key) {
                            self.apply_live_filter();
                        }
                    }
                }
                return self.should_quit;
            }
            Mode::ActionMenu => {
                let choice_count = self
                    .menu
                    .as_ref()
                    .map(|menu| menu.choices.len())
                    .unwrap_or(0);
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.mode = self.menu_return_mode.take().unwrap_or(Mode::Normal);
                        self.menu = None;
                    }
                    KeyCode::Enter => self.execute_menu_choice(),
                    KeyCode::Up | KeyCode::Char('k') => {
                        if let Some(menu) = self.menu.as_mut() {
                            menu.index = menu.index.saturating_sub(1);
                        }
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if let Some(menu) = self.menu.as_mut()
                            && choice_count > 0
                        {
                            menu.index = (menu.index + 1).min(choice_count - 1);
                        }
                    }
                    _ => {}
                }
                return self.should_quit;
            }
            Mode::Confirm => {
                match key.code {
                    KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                        if let Some(confirm) = self.confirm.take() {
                            self.mode = self.action_return_mode.take().unwrap_or(Mode::Normal);
                            self.execute_action(confirm.action.kind);
                        }
                    }
                    KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                        self.confirm = None;
                        self.mode = self.action_return_mode.take().unwrap_or(Mode::Normal);
                        self.toast_info(tr(self.lang, "已取消", "Cancelled"));
                    }
                    _ => {}
                }
                return self.should_quit;
            }
            Mode::Export => {
                match key.code {
                    KeyCode::Esc => self.mode = Mode::Normal,
                    KeyCode::Enter => self.export_selected_format(),
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.export_index = self.export_index.saturating_sub(1)
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.export_index = (self.export_index + 1).min(ExportFormat::ALL.len() - 1)
                    }
                    _ => {}
                }
                return self.should_quit;
            }
            Mode::Input => {
                match key.code {
                    KeyCode::Esc => {
                        if let Some(InputPurpose::SaveRecords { return_mode, .. }) =
                            self.input_purpose.take()
                        {
                            self.mode = return_mode;
                        } else {
                            self.mode = Mode::Normal;
                        }
                    }
                    KeyCode::Enter => {
                        let value = self.input.value.trim().to_string();
                        if matches!(self.input_purpose, Some(InputPurpose::SaveRecords { .. })) {
                            if let Some(InputPurpose::SaveRecords { kind, return_mode }) =
                                self.input_purpose.take()
                            {
                                self.mode = return_mode;
                                if value.is_empty() {
                                    self.toast_warn(tr(
                                        self.lang,
                                        "保存路径不能为空",
                                        "Save path cannot be empty",
                                    ));
                                } else {
                                    let path = std::path::PathBuf::from(value);
                                    self.save_records_to(kind, Some(&path));
                                }
                            }
                        } else if value.is_empty() {
                            self.toast_warn(tr(
                                self.lang,
                                "请输入 ISO/IMG 镜像路径",
                                "Enter an ISO/IMG image path",
                            ));
                        } else if let Some(InputPurpose::DiskImage { device, label }) =
                            self.input_purpose.take()
                        {
                            self.mode = Mode::Normal;
                            self.request_action(PendingKind::DiskDd {
                                device,
                                image: value,
                                device_label: label,
                            });
                        }
                    }
                    _ => {
                        self.input.handle_key(&key);
                    }
                }
                return self.should_quit;
            }
            Mode::Memory => {
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
                {
                    self.should_quit = true;
                    return true;
                }
                if let Some(memory) = self.memory.as_mut()
                    && memory.handle_key(key)
                {
                    self.close_memory();
                }
                return self.should_quit;
            }
            Mode::Normal => {}
        }

        // Normal mode.
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            self.should_quit = true;
            return true;
        }
        if self.pane == PaneFocus::Context && self.handle_global_file_key(&key) {
            return self.should_quit;
        }
        if self.pane == PaneFocus::Context
            && self.section == Section::Network
            && self.handle_network_activity_key(&key)
        {
            return self.should_quit;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Char('Q') => self.should_quit = true,
            KeyCode::Char('?') | KeyCode::F(1) => self.open_help(),
            KeyCode::Char(':') => self.open_palette(),
            KeyCode::Tab => self.cycle_pane(1),
            KeyCode::BackTab => self.cycle_pane(-1),
            KeyCode::Right if self.detail => self.adjust_detail_width(-4),
            KeyCode::Left if self.detail => self.adjust_detail_width(4),
            KeyCode::Right => self.next_section(),
            KeyCode::Left => self.previous_section(),
            KeyCode::Char('j') | KeyCode::Down => match self.pane {
                PaneFocus::Detail => {
                    if !self.detail_actions.is_empty() {
                        self.detail_action_index = (self.detail_action_index + 1)
                            .min(self.detail_actions.len().saturating_sub(1));
                    } else {
                        self.scroll_detail(1);
                    }
                }
                PaneFocus::Context => self.scroll_context(1),
                PaneFocus::List => self.move_selection(1),
            },
            KeyCode::Char('k') | KeyCode::Up => match self.pane {
                PaneFocus::Detail => {
                    if !self.detail_actions.is_empty() {
                        self.detail_action_index = self.detail_action_index.saturating_sub(1);
                    } else {
                        self.scroll_detail(-1);
                    }
                }
                PaneFocus::Context => self.scroll_context(-1),
                PaneFocus::List => self.move_selection(-1),
            },
            KeyCode::PageDown => match self.pane {
                PaneFocus::Detail => self.scroll_detail(10),
                PaneFocus::Context => self.scroll_context(10),
                PaneFocus::List => self.move_page(1),
            },
            KeyCode::PageUp => match self.pane {
                PaneFocus::Detail => self.scroll_detail(-10),
                PaneFocus::Context => self.scroll_context(-10),
                PaneFocus::List => self.move_page(-1),
            },
            KeyCode::Home | KeyCode::Char('g') => match self.pane {
                PaneFocus::Detail => self.detail_scroll = 0,
                PaneFocus::Context => self.context_scroll = 0,
                PaneFocus::List => self.select_first(),
            },
            KeyCode::End | KeyCode::Char('G') => match self.pane {
                PaneFocus::Detail => self.detail_scroll = 10_000,
                PaneFocus::Context => self.context_scroll = 10_000,
                PaneFocus::List => self.select_last(),
            },
            KeyCode::Char('1') => self.set_section(Section::Overview),
            KeyCode::Char('2') => self.set_section(Section::Processes),
            KeyCode::Char('3') => self.set_section(Section::Disks),
            KeyCode::Char('4') => self.set_section(Section::Network),
            KeyCode::Char('5') => self.set_section(Section::Sensors),
            KeyCode::Char('6') => self.set_section(Section::Services),
            KeyCode::Char('7') => self.set_section(Section::Hardware),
            KeyCode::Char('/') => self.open_filter(),
            KeyCode::Char('c') => self.clear_filter(),
            KeyCode::Char('[') => self.adjust_panel_rows(-1),
            KeyCode::Char(']') => self.adjust_panel_rows(1),
            KeyCode::Char('s') => {
                if self.section == Section::Disks && self.watched_pid.is_none() && !self.is_locked()
                {
                    self.save_default_records(crate::records::RecordKind::FileChanges);
                } else if self.section == Section::Network
                    && (self.pane == PaneFocus::Context || self.network_detail)
                {
                    self.cycle_net_sort();
                } else {
                    self.cycle_sort();
                }
            }
            KeyCode::Char('S') => {
                if self.section == Section::Disks && self.watched_pid.is_none() && !self.is_locked()
                {
                    self.prompt_save_records(crate::records::RecordKind::FileChanges, Mode::Normal);
                }
            }
            KeyCode::Char('v') => {
                if self.section == Section::Network
                    && (self.pane == PaneFocus::Context || self.network_detail)
                {
                    self.toggle_net_sort();
                } else {
                    self.toggle_sort_direction();
                }
            }
            KeyCode::Char('x') => {
                if self.section == Section::Network
                    && (self.pane == PaneFocus::Context || self.network_detail)
                {
                    self.open_network_activity_menu();
                } else {
                    self.open_action_menu();
                }
            }
            KeyCode::Char('m') => self.open_memory(),
            KeyCode::Char('o') => self.open_instances(),
            KeyCode::Char('e') => self.open_export(),
            KeyCode::Char('w') => {
                if self.section == Section::Processes {
                    self.toggle_watch_selected();
                } else {
                    let pid = match self.section {
                        Section::Overview => self
                            .watched_pid
                            .or_else(|| self.snapshot.focus.as_ref().and_then(|focus| focus.pid)),
                        _ => None,
                    };
                    if pid.is_some() {
                        self.follow_focus = false;
                        self.config.follow_focus = false;
                    }
                    self.set_watch(pid);
                }
            }
            KeyCode::Char('W') => self.open_watch_popup(),
            KeyCode::Char('a') => {
                if self.section == Section::Processes {
                    let _ = self.enter_app_scope();
                }
            }
            KeyCode::Char('f') => self.toggle_follow_focus(),
            KeyCode::Char('F') => self.open_files_from_context(),
            KeyCode::Char('A') => self.open_activity(),
            KeyCode::Char('Y') => self.open_privilege(),
            KeyCode::Char('i') => self.open_fileops(),
            KeyCode::Char('L') => self.set_language(self.lang.toggle()),
            KeyCode::Char('T') => {
                let theme = if self.dark { "light" } else { "dark" };
                self.set_theme(theme);
            }
            KeyCode::Char('p') => self.toggle_pause(),
            KeyCode::Char('r') => {
                if self.collector.is_some() {
                    self.refresh();
                } else {
                    self.force_next_refresh();
                }
                self.toast_info(format!(
                    "{}: {} ms",
                    tr(self.lang, "已刷新", "Refreshed"),
                    self.last_sample_ms
                ));
            }
            KeyCode::Char('+') | KeyCode::Char('=') => self.adjust_interval(-250),
            KeyCode::Char('-') | KeyCode::Char('_') => self.adjust_interval(250),
            KeyCode::Enter => {
                if self.pane == PaneFocus::Detail {
                    if !self.detail_actions.is_empty() {
                        self.execute_detail_action();
                        return self.should_quit;
                    }
                    self.detail = false;
                    self.detail_scroll = 0;
                    self.detail_actions.clear();
                    self.detail_action_index = 0;
                    self.pane = PaneFocus::List;
                    return self.should_quit;
                }
                if self.pane == PaneFocus::Context {
                    return self.should_quit;
                }
                match self.section {
                    Section::Overview => self.set_section(Section::Processes),
                    Section::Processes => {
                        self.detail = !self.detail;
                        self.detail_scroll = 0;
                        if self.detail {
                            self.build_detail_actions();
                            self.pane = PaneFocus::Detail;
                        } else {
                            self.detail_actions.clear();
                            self.detail_action_index = 0;
                            self.pane = PaneFocus::List;
                        }
                    }
                    Section::Services
                    | Section::Disks
                    | Section::Network
                    | Section::Sensors
                    | Section::Hardware => {
                        if self.section == Section::Network {
                            self.refresh_network_details();
                        }
                        self.detail = !self.detail;
                        self.detail_scroll = 0;
                        if self.detail {
                            self.build_detail_actions();
                            self.pane = PaneFocus::Detail;
                        } else {
                            self.detail_actions.clear();
                            self.detail_action_index = 0;
                            self.pane = PaneFocus::List;
                        }
                    }
                }
            }
            KeyCode::Esc => {
                if self.network_detail {
                    self.network_detail = false;
                    self.detail = false;
                    self.detail_scroll = 0;
                    self.detail_actions.clear();
                    self.detail_action_index = 0;
                    self.pane = PaneFocus::List;
                    return self.should_quit;
                }
                if self.file_change_detail {
                    self.file_change_detail = false;
                    self.detail = false;
                    self.detail_scroll = 0;
                    self.detail_actions.clear();
                    self.detail_action_index = 0;
                    self.pane = PaneFocus::List;
                    return self.should_quit;
                }
                if self.pane == PaneFocus::Detail {
                    self.detail = false;
                    self.file_change_detail = false;
                    self.detail_scroll = 0;
                    self.detail_actions.clear();
                    self.detail_action_index = 0;
                    self.pane = PaneFocus::List;
                    return self.should_quit;
                }
                if self.pane == PaneFocus::Context {
                    self.pane = PaneFocus::List;
                    return self.should_quit;
                }
                if self.clear_app_scope() {
                    self.detail = false;
                    self.detail_scroll = 0;
                    return self.should_quit;
                }
                self.detail = false;
                self.detail_scroll = 0;
                self.detail_actions.clear();
                self.detail_action_index = 0;
                if !self.current_filter().is_empty() {
                    self.clear_filter();
                }
            }
            _ => {}
        }
        self.should_quit
    }

    /// Handle mouse clicks and wheel scrolling.
    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        if self.mode != Mode::Normal {
            return;
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => self.move_selection(-3),
            MouseEventKind::ScrollDown => self.move_selection(3),
            MouseEventKind::Down(MouseButton::Left) => {
                let (x, y) = (mouse.column, mouse.row);
                if let Some((_, section)) = self.hit.tabs.iter().find(|(rect, _)| {
                    x >= rect.x
                        && x < rect.x.saturating_add(rect.width)
                        && y >= rect.y
                        && y < rect.y.saturating_add(rect.height)
                }) {
                    let section = *section;
                    self.set_section(section);
                    return;
                }
                if let Some(rows) = self.hit.rows
                    && x >= rows.x
                    && x < rows.x.saturating_add(rows.width)
                    && y >= rows.y
                    && y < rows.y.saturating_add(rows.height)
                {
                    let index = self.hit.row_offset + (y - rows.y) as usize;
                    if index < self.hit.row_count {
                        if index == self.selected
                            && matches!(
                                self.section,
                                Section::Processes
                                    | Section::Services
                                    | Section::Disks
                                    | Section::Network
                                    | Section::Sensors
                                    | Section::Hardware
                            )
                        {
                            self.detail = !self.detail;
                            self.detail_scroll = 0;
                        } else {
                            self.selected = index;
                            self.pin_watch_selection = false;
                            self.detail = false;
                            if self.section == Section::Network {
                                self.refresh_network_details();
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;
    use crate::model::{ProcessInfo, ServiceInfo, Snapshot};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn fixture() -> Snapshot {
        let mut snapshot = Snapshot::new();
        snapshot.host.hostname = "testhost".into();
        snapshot.cpu.logical_cores = 4;
        snapshot.cpu.per_core = (0..4)
            .map(|id| crate::model::CoreInfo {
                id,
                usage_percent: 10.0,
                frequency_mhz: 3_600,
            })
            .collect();
        snapshot.memory.total_bytes = 16 * 1024 * 1024 * 1024;
        snapshot.memory.used_bytes = 8 * 1024 * 1024 * 1024;
        for (pid, name, cpu) in [(1, "alpha", 10.0), (2, "beta", 30.0), (3, "gamma", 20.0)] {
            snapshot.processes.push(ProcessInfo {
                pid,
                name: name.into(),
                user: Some("alice".into()),
                cmd: format!("{name} --flag"),
                cpu_percent: cpu,
                memory_bytes: pid as u64 * 1024 * 1024,
                ..Default::default()
            });
        }
        snapshot.services.push(ServiceInfo {
            name: "sshd".into(),
            description: "OpenSSH".into(),
            active_state: "active".into(),
            sub_state: "running".into(),
            scope: ServiceScope::System,
            ..Default::default()
        });
        snapshot.focus = Some(FocusInfo {
            pid: Some(2),
            app: "kitty".into(),
            title: "term".into(),
            source: "hyprland".into(),
            ..Default::default()
        });
        snapshot
            .hardware
            .block_devices
            .push(crate::model::BlockDevice {
                name: "sdb1".into(),
                path: "/dev/sdb1".into(),
                size_bytes: 8 * 1024 * 1024 * 1024,
                removable: true,
                ..Default::default()
            });
        snapshot
    }

    #[test]
    fn text_input_supports_unicode_editing() {
        let mut input = TextInput::new("进程");
        input.insert('!');
        assert_eq!(input.value, "进程!");
        input.backspace();
        assert_eq!(input.value, "进程");
        input.home();
        input.insert('>');
        assert_eq!(input.value, ">进程");
        input.end();
        input.delete();
        assert_eq!(input.value, ">进程");
        input.clear();
        assert_eq!(input.value, "");
        assert_eq!(input.cursor, 0);
    }

    #[test]
    fn network_activity_filter_and_sort_keys_work() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.section = Section::Network;
        app.pane = PaneFocus::Context;
        app.net_records = vec![
            crate::netactivity::NetActivityRecord {
                app: "Firefox".into(),
                pid: 2,
                process: "firefox".into(),
                remote: "1.1.1.1".into(),
                remote_port: 443,
                active: true,
                ..Default::default()
            },
            crate::netactivity::NetActivityRecord {
                app: "Steam".into(),
                pid: 3,
                process: "steam".into(),
                remote: "2.2.2.2".into(),
                remote_port: 27015,
                active: true,
                ..Default::default()
            },
        ];
        app.rebuild_net_view();
        assert_eq!(app.net_view.len(), 2);
        app.handle_key(key(KeyCode::Char('/')));
        assert_eq!(app.mode, Mode::Filter);
        for ch in "steam".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(app.net_filter, "steam");
        assert_eq!(app.net_view.len(), 1);
        assert_eq!(app.net_view[0].pid, 3);
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.mode, Mode::Normal);
        app.handle_key(key(KeyCode::Char('c')));
        assert_eq!(app.net_filter, "");
        assert_eq!(app.net_view.len(), 2);
        let before = app.net_sort;
        app.handle_key(key(KeyCode::Char('s')));
        assert_ne!(app.net_sort, before);
        let desc = app.net_sort_desc;
        app.handle_key(key(KeyCode::Char('v')));
        assert_ne!(app.net_sort_desc, desc);
    }

    #[test]
    fn network_activity_actions_wire_to_existing_commands() {
        let make = || {
            let mut app = App::demo(fixture(), Lang::Zh);
            app.section = Section::Network;
            app.pane = PaneFocus::Context;
            app.net_records = vec![crate::netactivity::NetActivityRecord {
                app: "beta".into(),
                pid: 2,
                process: "beta".into(),
                remote: "1.1.1.1".into(),
                remote_port: 443,
                active: true,
                first_seen: 1,
                last_seen: 1,
                ..Default::default()
            }];
            app.rebuild_net_view();
            app
        };

        let mut app = make();
        app.handle_key(key(KeyCode::Char('x')));
        app.menu.as_mut().unwrap().index = 0;
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.section, Section::Processes);
        assert!(app.detail);
        assert_eq!(app.pane, PaneFocus::Detail);

        let mut app = make();
        app.handle_key(key(KeyCode::Char('x')));
        app.menu.as_mut().unwrap().index = 1;
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.watched_pid, Some(2));

        let mut app = make();
        app.handle_key(key(KeyCode::Char('x')));
        app.menu.as_mut().unwrap().index = 2;
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.mode, Mode::Confirm);
        app.handle_key(key(KeyCode::Char('n')));

        let mut app = make();
        app.handle_key(key(KeyCode::Char('x')));
        app.menu.as_mut().unwrap().index = 4;
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.mode, Mode::Palette);
        assert_eq!(app.palette_input.value, "net ");
    }

    #[test]
    fn network_activity_cursor_detail_and_x_menu() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.section = Section::Network;
        app.pane = PaneFocus::Context;
        app.net_records = vec![
            crate::netactivity::NetActivityRecord {
                app: "app".into(),
                pid: 10,
                process: "app".into(),
                remote: "1.2.3.4".into(),
                remote_port: 443,
                active: true,
                first_seen: 1,
                last_seen: 1,
                ..Default::default()
            },
            crate::netactivity::NetActivityRecord {
                app: "b".into(),
                pid: 11,
                process: "b".into(),
                remote: "5.6.7.8".into(),
                remote_port: 80,
                active: true,
                first_seen: 1,
                last_seen: 1,
                ..Default::default()
            },
        ];
        app.rebuild_net_view();
        app.handle_key(key(KeyCode::Down));
        assert_eq!(app.net_selected, 1);
        app.handle_key(key(KeyCode::Enter));
        assert!(app.network_detail);
        assert_eq!(app.pane, PaneFocus::Detail);
        assert!(!app.detail_actions.is_empty());
        app.handle_key(key(KeyCode::Char('x')));
        assert_eq!(app.mode, Mode::ActionMenu);
        assert!(
            app.menu
                .as_ref()
                .unwrap()
                .choices
                .iter()
                .any(|choice| choice.label.contains("sudo"))
        );
        app.handle_key(key(KeyCode::Esc));
        assert_eq!(app.mode, Mode::Normal);
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.network_detail);
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.pane, PaneFocus::Context);
    }

    #[test]
    fn global_file_changes_cursor_and_actions() {
        use std::os::unix::fs::PermissionsExt;
        let path =
            std::env::temp_dir().join(format!("rtop-global-action-{}.sh", std::process::id()));
        std::fs::write(
            &path,
            b"#!/bin/sh
exit 0
",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        let mut app = App::demo(fixture(), Lang::Zh);
        app.section = Section::Disks;
        app.watched_pid = None;
        app.pane = PaneFocus::Context;
        for (index, name) in ["a.txt", "b.txt"].iter().enumerate() {
            app.file_changes
                .events
                .push(crate::filemon::GlobalFileEvent {
                    at: 1,
                    kind: crate::filemon::GlobalFileKind::Create,
                    pid: 10 + index as u32,
                    app: "demo".into(),
                    process: "demo".into(),
                    path: path.display().to_string(),
                    name: (*name).into(),
                    size: 4,
                    is_dir: false,
                });
        }
        app.handle_key(key(KeyCode::Down));
        assert_eq!(app.file_changes_selected, 1);
        app.handle_key(key(KeyCode::Up));
        assert_eq!(app.file_changes_selected, 0);
        app.handle_key(key(KeyCode::Enter));
        assert!(app.file_change_detail);
        assert!(app.detail);
        assert_eq!(app.pane, PaneFocus::Detail);
        assert!(!app.detail_actions.is_empty());
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.pane, PaneFocus::Context);
        app.handle_key(key(KeyCode::Down));
        assert_eq!(app.file_changes_selected, 1);
        assert!(!app.detail_actions.is_empty());
        app.handle_key(key(KeyCode::Up));
        assert_eq!(app.file_changes_selected, 0);
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.pane, PaneFocus::Detail);
        app.detail_action_index = 3;
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.mode, Mode::Confirm);
        app.handle_key(key(KeyCode::Char('n')));
        app.detail_action_index = 4;
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.mode, Mode::Confirm);
        app.handle_key(key(KeyCode::Char('n')));
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.detail);
        assert!(!app.file_change_detail);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn navigation_and_sections_work() {
        let mut app = App::demo(fixture(), Lang::Zh);
        assert_eq!(app.section, Section::Overview);
        app.handle_key(key(KeyCode::Char('2')));
        assert_eq!(app.section, Section::Processes);
        assert_eq!(app.process_view.len(), 3);
        app.handle_key(key(KeyCode::Char('j')));
        assert_eq!(app.selected, 1);
        app.handle_key(key(KeyCode::Char('G')));
        assert_eq!(app.selected, 2);
        app.handle_key(key(KeyCode::Char('g')));
        assert_eq!(app.selected, 0);
        app.handle_key(key(KeyCode::Enter));
        assert!(app.detail);
        assert_eq!(app.pane, PaneFocus::Detail);
        assert!(!app.detail_actions.is_empty());
        app.handle_key(key(KeyCode::Down));
        assert_eq!(app.detail_action_index, 1);
        app.handle_key(key(KeyCode::Up));
        assert_eq!(app.detail_action_index, 0);
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.pane, PaneFocus::List);
        app.handle_key(key(KeyCode::BackTab));
        assert_eq!(app.pane, PaneFocus::Detail);
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.detail);
        assert_eq!(app.pane, PaneFocus::List);
        app.handle_key(key(KeyCode::Right));
        assert_eq!(app.section, Section::Disks);
        app.handle_key(key(KeyCode::Left));
        assert_eq!(app.section, Section::Processes);
        app.handle_key(key(KeyCode::Char('3')));
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.pane, PaneFocus::Context);
        app.handle_key(key(KeyCode::BackTab));
        assert_eq!(app.pane, PaneFocus::List);
    }

    #[test]
    fn locked_panel_filters_processes_disks_and_navigation() {
        let mut snapshot = fixture();
        for process in &mut snapshot.processes {
            if process.pid == 2 {
                process.exe = Some("/usr/bin/beta".into());
                process.cwd = Some("/home/alice/work".into());
            }
        }
        snapshot.disks.push(crate::model::DiskInfo {
            name: "/dev/sda1".into(),
            mount_point: "/home".into(),
            fs: "ext4".into(),
            ..Default::default()
        });
        snapshot.disks.push(crate::model::DiskInfo {
            name: "/dev/sdb1".into(),
            mount_point: "/var".into(),
            fs: "ext4".into(),
            ..Default::default()
        });
        snapshot.processes.push(crate::model::ProcessInfo {
            pid: 9,
            parent_pid: Some(2),
            name: "beta-child".into(),
            ..Default::default()
        });
        let mut app = App::demo(snapshot, Lang::Zh);
        app.lock_focus(LockedFocus {
            pid: 2,
            app: "kitty".into(),
            title: "term".into(),
            class: "kitty".into(),
        });
        assert!(app.is_locked());
        assert_eq!(app.process_view.len(), 2);
        assert_eq!(app.process_view[0].pid, 2);
        assert_eq!(app.process_view[1].pid, 9);
        assert_eq!(app.selected, 0);
        assert_eq!(app.visible_disks().len(), 1);
        assert_eq!(app.visible_disks()[0].mount_point, "/home");
        app.connections = vec![crate::model::ProcessConnection {
            protocol: "tcp".into(),
            local: "127.0.0.1:8080".into(),
            remote: "127.0.0.1:5432".into(),
            state: "ESTABLISHED".into(),
            inode: 1,
        }];
        app.set_section(Section::Network);
        assert_eq!(app.list_len(), 1);
        app.set_section(Section::Disks);
        assert_eq!(app.list_len(), 1);
        app.set_section(Section::Processes);
        let watched = app.watched_pid;
        app.handle_key(key(KeyCode::Char('f')));
        assert!(!app.follow_focus);
        assert_eq!(app.watched_pid, watched);
        app.handle_key(key(KeyCode::Right));
        assert_eq!(app.section, Section::Disks);
        app.handle_key(key(KeyCode::Left));
        assert_eq!(app.section, Section::Processes);
    }

    #[test]
    fn sort_filter_and_clear() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.set_section(Section::Processes);
        app.sort = ProcessSort::Cpu;
        app.sort_desc = true;
        app.rebuild_views();
        assert_eq!(app.process_view[0].name, "beta");
        app.handle_key(key(KeyCode::Char('s')));
        assert_eq!(app.sort, ProcessSort::Mem);
        app.handle_key(key(KeyCode::Char('/')));
        assert_eq!(app.mode, Mode::Filter);
        for ch in "alpha".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(app.process_view.len(), 1);
        assert_eq!(app.process_view[0].name, "alpha");
        app.handle_key(key(KeyCode::Esc));
        assert_eq!(app.mode, Mode::Normal);
        assert_eq!(app.process_view.len(), 3);
        app.handle_key(key(KeyCode::Char('c')));
        assert_eq!(app.process_filter, "");
    }

    #[test]
    fn palette_executes_commands() {
        let mut app = App::demo(fixture(), Lang::En);
        app.handle_key(key(KeyCode::Char(':')));
        assert_eq!(app.mode, Mode::Palette);
        for ch in "section disks".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.section, Section::Disks);
        assert_eq!(app.mode, Mode::Normal);
        app.handle_key(key(KeyCode::Char(':')));
        for ch in "lang zh".chars() {
            app.handle_key(key(KeyCode::Char(ch)));
        }
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.lang, Lang::Zh);
    }

    #[test]
    fn help_and_export_overlays_open_and_close() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.handle_key(key(KeyCode::Char('?')));
        assert_eq!(app.mode, Mode::Help);
        app.handle_key(key(KeyCode::Esc));
        assert_eq!(app.mode, Mode::Normal);
        app.handle_key(key(KeyCode::Char('e')));
        assert_eq!(app.mode, Mode::Export);
        app.handle_key(key(KeyCode::Esc));
        assert_eq!(app.mode, Mode::Normal);
    }

    #[test]
    fn action_menu_offers_guided_process_actions() {
        let mut app = App::demo(fixture(), Lang::En);
        app.set_section(Section::Processes);
        app.handle_key(key(KeyCode::Char('x')));
        assert_eq!(app.mode, Mode::ActionMenu);
        let menu = app.menu.as_ref().unwrap();
        assert!(menu.choices.iter().any(|choice| choice.label == "TERM"));
        assert!(
            menu.choices
                .iter()
                .any(|choice| choice.label.starts_with("nice"))
        );
        app.handle_key(key(KeyCode::Esc));
        assert_eq!(app.mode, Mode::Normal);
    }

    #[test]
    fn signal_action_asks_for_confirmation() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.set_section(Section::Processes);
        app.request_action(PendingKind::Signal {
            pid: 2,
            signal: Signal::Term,
            process_name: "beta".into(),
        });
        assert_eq!(app.mode, Mode::Confirm);
        assert!(app.confirm.as_ref().unwrap().action.body.contains("beta"));
        app.handle_key(key(KeyCode::Char('n')));
        assert_eq!(app.mode, Mode::Normal);
        assert!(app.confirm.is_none());
    }

    #[test]
    fn w_popup_target_ignores_current_selection() {
        let mut app = App::demo(fixture(), Lang::En);
        app.set_section(Section::Processes);
        app.set_watch(Some(3));
        app.selected = 0;
        let target = app.watch_popup_target().unwrap();
        assert_eq!(target.0, 3);
        assert_eq!(target.1, "gamma");
    }

    #[test]
    fn enter_shows_all_app_processes_and_esc_returns() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.snapshot.windows.insert(
            2,
            crate::model::WindowInfo {
                app: "Firefox".into(),
                class: "Firefox".into(),
                title: "browser window".into(),
            },
        );
        app.snapshot.processes.push(ProcessInfo {
            pid: 9,
            parent_pid: Some(2),
            name: "content".into(),
            cmd: "firefox -contentproc".into(),
            ..Default::default()
        });
        app.set_section(Section::Processes);
        app.rebuild_views();
        app.selected = app
            .process_view
            .iter()
            .position(|process| process.pid == 9)
            .unwrap();
        app.handle_key(key(KeyCode::Char('a')));
        assert_eq!(app.app_scope.as_ref().map(|scope| scope.root_pid), Some(2));
        assert!(app.process_view.iter().any(|process| process.pid == 2));
        assert!(app.process_view.iter().any(|process| process.pid == 9));
        assert!(!app.process_view.iter().any(|process| process.pid == 1));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.detail);
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.detail);
        assert!(app.app_scope.is_some());
        app.handle_key(key(KeyCode::Esc));
        assert!(app.app_scope.is_none());
        assert!(app.process_view.iter().any(|process| process.pid == 1));
    }

    #[test]
    fn process_filter_matches_window_title_and_class() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.set_section(Section::Processes);
        app.snapshot.windows.insert(
            2,
            crate::model::WindowInfo {
                app: "Firefox".into(),
                class: "Firefox".into(),
                title: "只有窗口标题才有的关键字".into(),
            },
        );
        app.process_filter = "窗口标题才有".into();
        app.rebuild_views();
        assert!(app.process_view.iter().any(|process| process.pid == 2));
        assert!(!app.process_view.iter().any(|process| process.pid == 1));
        app.process_filter = "firefox".into();
        app.rebuild_views();
        assert!(app.process_view.iter().any(|process| process.pid == 2));
    }

    #[test]
    fn set_watch_starts_context_sampler() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.set_watch(Some(3));
        assert_eq!(
            app.watch_activity
                .as_ref()
                .map(|activity| activity.target_pid),
            Some(3)
        );
        app.set_watch(None);
        assert!(app.watch_activity.is_none());
    }

    #[test]
    fn w_toggles_selected_process_watch_off() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.set_section(Section::Processes);
        app.selected = 0;
        let selected = app.selected_process().map(|process| process.pid).unwrap();
        app.handle_key(key(KeyCode::Char('w')));
        assert_eq!(app.watched_pid, Some(selected));
        app.handle_key(key(KeyCode::Char('w')));
        assert_eq!(app.watched_pid, None);
    }

    #[test]
    fn watch_and_follow_focus() {
        let mut app = App::demo(fixture(), Lang::En);
        app.set_section(Section::Processes);
        app.selected = 0; // beta (highest CPU), also the focused pid
        assert_eq!(app.process_view[0].name, "beta");
        app.handle_key(key(KeyCode::Char('w')));
        assert_eq!(app.watched_pid, Some(2));
        assert_eq!(app.watched_process().map(|p| p.name.as_str()), Some("beta"));
        app.handle_key(key(KeyCode::Char('f')));
        assert!(app.follow_focus);
        assert_eq!(app.watched_pid, Some(2));
    }

    #[test]
    fn locked_panel_rejects_global_commands_and_unscoped_files() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.lock_focus(LockedFocus {
            pid: 2,
            app: "kitty".into(),
            title: "term".into(),
            class: "kitty".into(),
        });
        app.execute_command(PaletteCommand::DiskList);
        let toast = app
            .toast
            .as_ref()
            .map(|toast| toast.text.clone())
            .unwrap_or_default();
        assert!(toast.contains("锁定面板"), "{toast}");

        app.execute_command(PaletteCommand::Signal {
            pid: 1,
            signal: Signal::Term,
        });
        let toast = app
            .toast
            .as_ref()
            .map(|toast| toast.text.clone())
            .unwrap_or_default();
        assert!(toast.contains("锁定面板"), "{toast}");

        app.mode = Mode::Normal;
        app.open_export();
        assert_ne!(app.mode, Mode::Export);

        app.open_files("/etc");
        assert!(app.files.is_none());
    }

    #[test]
    fn watched_selection_survives_refresh_sorting() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.set_section(Section::Processes);
        app.set_watch(Some(3));
        app.sort = ProcessSort::Name;
        app.sort_desc = false;
        app.rebuild_views();
        assert_eq!(app.selected_process().map(|process| process.pid), Some(3));
    }

    #[test]
    fn jump_to_watched_clears_hiding_filter_and_selects() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.set_section(Section::Processes);
        app.set_watch(Some(3));
        app.process_filter = "alpha".into();
        app.rebuild_views();
        app.set_section(Section::Overview);
        app.jump_to_watched();
        assert_eq!(app.section, Section::Processes);
        assert!(app.process_filter.is_empty());
        assert_eq!(app.selected_process().map(|process| process.pid), Some(3));
    }

    #[test]
    fn host_terminal_focus_keeps_explicit_watch_target() {
        let mut app = App::demo(fixture(), Lang::En);
        app.terminal_pid = Some(2);
        app.set_watch(Some(3));
        app.toggle_follow_focus();
        assert!(app.follow_focus);
        assert_eq!(app.watched_pid, Some(3));
        app.apply_snapshot(fixture(), Duration::from_millis(1));
        assert_eq!(app.watched_pid, Some(3));
    }

    #[test]
    fn language_and_theme_toggle() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.handle_key(key(KeyCode::Char('L')));
        assert_eq!(app.lang, Lang::En);
        app.handle_key(key(KeyCode::Char('L')));
        assert_eq!(app.lang, Lang::Zh);
        app.handle_key(key(KeyCode::Char('T')));
        assert!(!app.dark);
        app.handle_key(key(KeyCode::Char('T')));
        assert!(app.dark);
    }

    #[test]
    fn mouse_click_selects_tab_and_row() {
        let mut app = App::demo(fixture(), Lang::En);
        app.hit
            .tabs
            .push((Rect::new(0, 1, 12, 1), Section::Services));
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 1,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.section, Section::Services);

        app.hit.rows = Some(Rect::new(0, 10, 80, 5));
        app.hit.row_offset = 0;
        app.hit.row_count = 1;
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 5,
            row: 11,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn disk_menu_and_image_confirmation() {
        let mut app = App::demo(fixture(), Lang::En);
        app.set_section(Section::Hardware);
        app.open_action_menu();
        assert_eq!(app.mode, Mode::ActionMenu);
        let menu = app.menu.as_ref().unwrap();
        assert!(
            menu.choices
                .iter()
                .any(|choice| choice.label.contains("format as"))
        );
        assert!(
            menu.choices
                .iter()
                .any(|choice| choice.label.contains("write image"))
        );
        app.mode = Mode::Normal;
        app.menu = None;

        app.open_disk_image_input("/dev/sdb1");
        assert_eq!(app.mode, Mode::Input);
        let image = std::env::temp_dir().join(format!("rtop-ui-dd-{}", std::process::id()));
        std::fs::write(&image, vec![0u8; 1024]).unwrap();
        app.input = TextInput::new(image.display().to_string());
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.mode, Mode::Confirm);
        assert!(matches!(
            app.confirm.as_ref().unwrap().action.kind,
            PendingKind::DiskDd { .. }
        ));
        app.handle_key(key(KeyCode::Char('n')));
        let _ = std::fs::remove_file(image);
    }

    #[test]
    fn disk_format_requires_removable_media() {
        let mut app = App::demo(fixture(), Lang::Zh);
        app.request_action(PendingKind::DiskFormat {
            device: "/dev/sdb1".into(),
            filesystem: "ext4".into(),
            label: None,
            device_label: "/dev/sdb1".into(),
        });
        assert_eq!(app.mode, Mode::Confirm);
    }

    #[test]
    fn background_sampler_does_not_block_tick() {
        use std::sync::mpsc;
        let mut app = App::demo(fixture(), Lang::Zh);
        let (requests, request_rx) = mpsc::channel();
        let (result_tx, results) = mpsc::channel();
        app.attach_sampler(SamplerHandle { requests, results });
        app.last_refresh = Instant::now() - Duration::from_secs(5);
        app.tick();
        let request = request_rx.try_recv().expect("sample request");
        assert!(request.options.processes);
        assert!(app.collecting);
        result_tx
            .send(SamplerResult {
                snapshot: fixture(),
                elapsed: Duration::from_millis(7),
            })
            .unwrap();
        app.tick();
        assert!(!app.collecting);
        assert_eq!(app.last_sample_ms, 7);
    }

    #[test]
    fn interval_is_clamped() {
        let mut app = App::demo(fixture(), Lang::Zh);
        for _ in 0..100 {
            app.handle_key(key(KeyCode::Char('+')));
        }
        assert_eq!(app.interval_ms, crate::config::MIN_REFRESH_MS);
        for _ in 0..300 {
            app.handle_key(key(KeyCode::Char('-')));
        }
        assert_eq!(app.interval_ms, crate::config::MAX_REFRESH_MS);
    }
}
