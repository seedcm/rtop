//! TUI application state: sections, selection, guided commands, actions and
//! mouse/keyboard handling. Rendering lives in [\`crate::ui\`].

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;

use crate::actions::{self, ActionMessage, ServiceAction, Signal};
use crate::collect::{CollectOptions, Collector};
use crate::commands::{self, Command as PaletteCommand};
use crate::config::Config;
use crate::error::Result;
use crate::export::{self, ExportFormat};
use crate::i18n::{Lang, tr};
use crate::model::{FocusInfo, ProcessInfo, Section, ServiceInfo, ServiceScope, Snapshot};
use crate::util::{self, ProcessSort};

/// Active modal layer.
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
pub struct App {
    pub snapshot: Snapshot,
    pub config: Config,
    pub lang: Lang,
    pub dark: bool,
    pub section: Section,
    pub mode: Mode,
    pub detail: bool,
    pub selected: usize,
    pub scroll: usize,
    pub list_height: usize,
    pub hit: HitAreas,

    pub process_filter: String,
    pub service_filter: String,
    pub sort: ProcessSort,
    pub sort_desc: bool,
    pub process_view: Vec<ProcessInfo>,
    pub service_view: Vec<ServiceInfo>,

    pub palette_input: TextInput,
    pub palette_selected: usize,
    pub filter_input: TextInput,
    filter_backup: String,

    pub menu: Option<MenuState>,
    pub confirm: Option<ConfirmState>,
    pub export_index: usize,
    pub text_modal: Option<TextModal>,
    pub help_scroll: usize,

    pub toast: Option<Toast>,
    pub paused: bool,
    pub interval_ms: u64,
    pub watched_pid: Option<u32>,
    pub follow_focus: bool,
    pub history_cpu: VecDeque<f32>,
    pub history_mem: VecDeque<f32>,
    pub last_refresh: Instant,
    pub last_sample_ms: u128,
    pub should_quit: bool,
    pub force_services: bool,
    pub collector: Option<Collector>,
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
            selected: 0,
            scroll: 0,
            list_height: 10,
            hit: HitAreas::default(),
            process_filter: String::new(),
            service_filter: String::new(),
            sort: ProcessSort::Cpu,
            sort_desc: true,
            process_view: Vec::new(),
            service_view: Vec::new(),
            palette_input: TextInput::default(),
            palette_selected: 0,
            filter_input: TextInput::default(),
            filter_backup: String::new(),
            menu: None,
            confirm: None,
            export_index: 0,
            text_modal: None,
            help_scroll: 0,
            toast: None,
            paused: false,
            interval_ms,
            watched_pid,
            follow_focus,
            history_cpu: VecDeque::new(),
            history_mem: VecDeque::new(),
            last_refresh: Instant::now(),
            last_sample_ms: 0,
            should_quit: false,
            force_services: false,
            collector,
        };
        app.rebuild_views();
        app.push_history();
        app.toast_info(app.section_guide(Section::Overview));
        app
    }

    /// Lightweight app for tests and previews (no collector).
    pub fn demo(snapshot: Snapshot, lang: Lang) -> Self {
        let mut config = Config::default();
        config.language = lang.code().to_string();
        config.theme = "dark".to_string();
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

    pub fn rebuild_views(&mut self) {
        let filter = self.process_filter.to_lowercase();
        let mut processes: Vec<ProcessInfo> = self
            .snapshot
            .processes
            .iter()
            .filter(|process| process.matches(&filter))
            .cloned()
            .collect();
        util::sort_processes(&mut processes, self.sort, self.sort_desc);
        self.process_view = processes;

        let filter = self.service_filter.to_lowercase();
        let mut services: Vec<ServiceInfo> = self
            .snapshot
            .services
            .iter()
            .filter(|service| service.matches(&filter))
            .cloned()
            .collect();
        util::sort_services(&mut services);
        self.service_view = services;

        self.clamp_selection();
    }

    pub fn list_len(&self) -> usize {
        match self.section {
            Section::Overview => 0,
            Section::Processes => self.process_view.len(),
            Section::Disks => self.snapshot.disks.len(),
            Section::Network => self.snapshot.networks.len(),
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
            (Section::Processes, Lang::Zh) => "进程：↑↓ 选择 · Enter 详情 · x 操作 · / 搜索 · s 排序 · w 监视 · e 导出".into(),
            (Section::Processes, Lang::En) => "Processes: ↑↓ select · Enter details · x actions · / search · s sort · w watch · e export".into(),
            (Section::Disks, Lang::Zh) => "磁盘：↑↓ 选择 · r 刷新 · e 导出 · ? 帮助".into(),
            (Section::Disks, Lang::En) => "Disks: ↑↓ select · r refresh · e export · ? help".into(),
            (Section::Network, Lang::Zh) => "网络：↑↓ 选择 · r 刷新 · e 导出 · ? 帮助".into(),
            (Section::Network, Lang::En) => "Network: ↑↓ select · r refresh · e export · ? help".into(),
            (Section::Sensors, Lang::Zh) => "传感器：↑↓ 选择 · r 刷新 · e 导出 · ? 帮助".into(),
            (Section::Sensors, Lang::En) => "Sensors: ↑↓ select · r refresh · e export · ? help".into(),
            (Section::Services, Lang::Zh) => "服务：↑↓ 选择 · Enter 详情 · x 启停/自启 · / 搜索 · r 刷新".into(),
            (Section::Services, Lang::En) => "Services: ↑↓ select · Enter details · x start/stop/enable · / search · r refresh".into(),
            (Section::Hardware, Lang::Zh) => "硬件：↑↓ 选择 · e 导出 · ? 帮助".into(),
            (Section::Hardware, Lang::En) => "Hardware: ↑↓ select · e export · ? help".into(),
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
        self.toast_info(self.section_guide(section));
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
        let len = self.list_len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let target = (self.selected as isize + delta).clamp(0, len as isize - 1);
        self.selected = target as usize;
    }

    pub fn move_page(&mut self, direction: isize) {
        let page = self.list_height.saturating_sub(2).max(1) as isize;
        self.move_selection(direction * page);
    }

    pub fn select_first(&mut self) {
        self.selected = 0;
    }

    pub fn select_last(&mut self) {
        self.selected = self.list_len().saturating_sub(1);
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
            _ => {}
        }
        self.rebuild_views();
        self.toast_info(tr(self.lang, "已清除过滤", "Filter cleared"));
    }

    fn apply_live_filter(&mut self) {
        match self.section {
            Section::Processes => self.process_filter = self.filter_input.value.clone(),
            Section::Services => self.service_filter = self.filter_input.value.clone(),
            _ => {}
        }
        self.rebuild_views();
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
        if !matches!(self.section, Section::Processes | Section::Services) {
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
        self.mode = Mode::Export;
        self.export_index = 0;
    }

    pub fn open_text_modal(&mut self, title: impl Into<String>, lines: Vec<String>) {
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

    fn build_overview_menu(&self) -> Option<MenuState> {
        let lang = self.lang;
        let mut choices = Vec::new();
        if let Some(focus) = &self.snapshot.focus {
            if let Some(pid) = focus.pid {
                choices.push(MenuChoice {
                    label: tr(lang, "监视焦点进程", "watch focused process").to_string(),
                    description: format!("PID {pid} · {}", focus.label()),
                    action: MenuAction::Watch(Some(pid)),
                });
            }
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
            Section::Overview => self.build_overview_menu(),
            _ => None,
        };
        match menu {
            Some(menu) => {
                self.menu = Some(menu);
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
        self.mode = Mode::Normal;
        match action {
            MenuAction::Pending(kind) => self.request_action(kind),
            MenuAction::Palette(text) => self.open_palette_with(text),
            MenuAction::Watch(pid) => {
                if pid.is_some() {
                    self.follow_focus = false;
                    self.config.follow_focus = false;
                }
                self.set_watch(pid);
            }
            MenuAction::ToggleFollow => self.toggle_follow_focus(),
            MenuAction::SetSection(section) => self.set_section(section),
        }
    }

    pub fn merge_focus(&mut self, focus: Option<FocusInfo>) {
        self.snapshot.focus = focus;
    }

    pub fn request_action(&mut self, kind: PendingKind) {
        if self.config.confirm_actions {
            let (title, body) = self.describe_action(&kind);
            self.confirm = Some(ConfirmState {
                action: PendingAction { kind, title, body },
            });
            self.mode = Mode::Confirm;
        } else {
            self.execute_action(kind);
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
        }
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
            PendingKind::SysctlSet { key, value } => actions::sysctl_set(key, value),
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

    pub fn set_watch(&mut self, pid: Option<u32>) {
        self.watched_pid = pid;
        self.config.watch_pid = pid;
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

    pub fn toggle_follow_focus(&mut self) {
        self.follow_focus = !self.follow_focus;
        self.config.follow_focus = self.follow_focus;
        if self.follow_focus {
            let focus = self.snapshot.focus.clone();
            match focus.and_then(|focus| focus.pid) {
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
                None => self.toast_warn(tr(
                    self.lang,
                    "焦点跟随已开启，但当前未检测到焦点窗口",
                    "Focus following enabled, but no focused window was detected",
                )),
            }
        } else {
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

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.toast_info(if self.paused {
            tr(self.lang, "已暂停刷新", "Refreshing paused")
        } else {
            tr(self.lang, "已恢复刷新", "Refreshing resumed")
        });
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
        if let Some(rest) = path.strip_prefix("~/") {
            if let Some(home) = std::env::var_os("HOME") {
                return PathBuf::from(home).join(rest);
            }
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

    pub fn execute_command(&mut self, command: PaletteCommand) {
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
        if let Some(collector) = self.collector.as_mut() {
            let options = CollectOptions {
                processes: true,
                services: true,
                include_kernel_threads: self.config.show_kernel_threads,
                process_limit: self.config.process_limit,
                lang: self.lang,
            };
            if self.force_services {
                collector.invalidate_services();
            }
            let started = Instant::now();
            self.snapshot = collector.collect(&options);
            self.last_sample_ms = started.elapsed().as_millis();
        }
        self.force_services = false;
        if self.follow_focus {
            if let Some(pid) = self.snapshot.focus.as_ref().and_then(|focus| focus.pid) {
                self.watched_pid = Some(pid);
                self.config.watch_pid = Some(pid);
            }
        }
        self.rebuild_views();
        self.push_history();
        self.last_refresh = Instant::now();
    }

    pub fn force_next_refresh(&mut self) {
        let interval = Duration::from_millis(self.interval_ms);
        self.last_refresh = Instant::now()
            .checked_sub(interval)
            .unwrap_or_else(Instant::now);
    }

    pub fn tick(&mut self) {
        if let Some(toast) = &self.toast {
            if !toast.visible() {
                self.toast = None;
            }
        }
        if !self.paused && self.last_refresh.elapsed() >= Duration::from_millis(self.interval_ms) {
            self.refresh();
        }
    }

    /// Handle one key event. Returns \`true\` when the app should quit.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return self.should_quit;
        }
        match self.mode {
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
                        self.mode = Mode::Normal;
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
                            _ => {}
                        }
                        self.rebuild_views();
                        self.mode = Mode::Normal;
                    }
                    KeyCode::Enter => {
                        self.mode = Mode::Normal;
                        let count = match self.section {
                            Section::Processes => self.process_view.len(),
                            Section::Services => self.service_view.len(),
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
                        self.mode = Mode::Normal;
                        self.menu = None;
                    }
                    KeyCode::Enter => self.execute_menu_choice(),
                    KeyCode::Up | KeyCode::Char('k') => {
                        if let Some(menu) = self.menu.as_mut() {
                            menu.index = menu.index.saturating_sub(1);
                        }
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if let Some(menu) = self.menu.as_mut() {
                            if choice_count > 0 {
                                menu.index = (menu.index + 1).min(choice_count - 1);
                            }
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
                            self.mode = Mode::Normal;
                            self.execute_action(confirm.action.kind);
                        }
                    }
                    KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                        self.confirm = None;
                        self.mode = Mode::Normal;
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
            Mode::Normal => {}
        }

        // Normal mode.
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            self.should_quit = true;
            return true;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Char('Q') => self.should_quit = true,
            KeyCode::Char('?') | KeyCode::F(1) => self.open_help(),
            KeyCode::Char(':') => self.open_palette(),
            KeyCode::Tab => self.next_section(),
            KeyCode::BackTab => self.previous_section(),
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::PageDown => self.move_page(1),
            KeyCode::PageUp => self.move_page(-1),
            KeyCode::Home | KeyCode::Char('g') => self.select_first(),
            KeyCode::End | KeyCode::Char('G') => self.select_last(),
            KeyCode::Char('1') => self.set_section(Section::Overview),
            KeyCode::Char('2') => self.set_section(Section::Processes),
            KeyCode::Char('3') => self.set_section(Section::Disks),
            KeyCode::Char('4') => self.set_section(Section::Network),
            KeyCode::Char('5') => self.set_section(Section::Sensors),
            KeyCode::Char('6') => self.set_section(Section::Services),
            KeyCode::Char('7') => self.set_section(Section::Hardware),
            KeyCode::Char('/') => self.open_filter(),
            KeyCode::Char('c') => self.clear_filter(),
            KeyCode::Char('s') => self.cycle_sort(),
            KeyCode::Char('v') => self.toggle_sort_direction(),
            KeyCode::Char('x') => self.open_action_menu(),
            KeyCode::Char('e') => self.open_export(),
            KeyCode::Char('w') => {
                let pid = match self.section {
                    Section::Processes => self.selected_process().map(|process| process.pid),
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
            KeyCode::Char('f') => self.toggle_follow_focus(),
            KeyCode::Char('L') => self.set_language(self.lang.toggle()),
            KeyCode::Char('T') => {
                let theme = if self.dark { "light" } else { "dark" };
                self.set_theme(theme);
            }
            KeyCode::Char('p') => self.toggle_pause(),
            KeyCode::Char('r') => {
                self.refresh();
                self.toast_info(format!(
                    "{}: {} ms",
                    tr(self.lang, "已刷新", "Refreshed"),
                    self.last_sample_ms
                ));
            }
            KeyCode::Char('+') | KeyCode::Char('=') => self.adjust_interval(-250),
            KeyCode::Char('-') | KeyCode::Char('_') => self.adjust_interval(250),
            KeyCode::Enter => match self.section {
                Section::Overview => self.set_section(Section::Processes),
                Section::Processes | Section::Services => self.detail = !self.detail,
                _ => {}
            },
            KeyCode::Esc => {
                self.detail = false;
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
                if let Some(rows) = self.hit.rows {
                    if x >= rows.x
                        && x < rows.x.saturating_add(rows.width)
                        && y >= rows.y
                        && y < rows.y.saturating_add(rows.height)
                    {
                        let index = self.hit.row_offset + (y - rows.y) as usize;
                        if index < self.hit.row_count {
                            if index == self.selected
                                && matches!(self.section, Section::Processes | Section::Services)
                            {
                                self.detail = !self.detail;
                            } else {
                                self.selected = index;
                                self.detail = false;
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
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.section, Section::Disks);
        app.handle_key(key(KeyCode::BackTab));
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
