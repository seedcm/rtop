//! ratatui rendering: frame layout, header, tabs, stats, footer and overlays.

pub mod activity;
pub mod filechanges;
pub mod fileops;
pub mod files;
pub mod hardware;
pub mod instances;
pub mod memory;
pub mod modals;
pub mod netactivity;
pub mod overview;
pub mod privilege;
pub mod processes;
pub mod resources;
pub mod services;
pub mod theme;
pub mod watch_context;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph, Row};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, HitAreas, Mode, PaneFocus};
use crate::i18n::{Lang, tr};
use crate::model::Section;
use crate::{timefmt, util};
use theme::Theme;

pub fn draw(frame: &mut Frame, app: &mut App) {
    app.hit = HitAreas::default();
    let area = frame.area();
    if app.mode == Mode::Memory {
        memory::draw(frame, app);
        return;
    }
    if app.mode == Mode::Files {
        files::draw(frame, app);
        return;
    }
    if app.mode == Mode::Activity {
        activity::draw(frame, app);
        return;
    }
    if app.mode == Mode::Privilege {
        privilege::draw(frame, app);
        return;
    }
    if app.mode == Mode::FileOps {
        fileops::draw(frame, app);
        return;
    }
    if area.height < 6 || area.width < 32 {
        frame.render_widget(
            Paragraph::new(tr(
                app.lang,
                "终端太小：请调整窗口大小（至少 32x6）",
                "Terminal too small: resize to at least 32x6",
            )),
            area,
        );
        return;
    }

    let show_stats = area.height >= 14;
    let show_warning = !app.snapshot.warnings.is_empty() && area.height >= 17;
    let hints = hints_for(app);
    let hint_rows = if area.height >= 12 {
        hint_chunks(&hints, area.width.saturating_sub(2) as usize)
            .len()
            .min(area.height.saturating_sub(9).clamp(1, 4) as usize)
            .max(1)
    } else {
        1
    };
    let footer_height = hint_rows as u16 + u16::from(area.height >= 12);

    let mut constraints = vec![Constraint::Length(1), Constraint::Length(1)];
    if show_stats {
        constraints.push(Constraint::Length(1));
    }
    if show_warning {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Min(3));
    constraints.push(Constraint::Length(footer_height));
    let chunks = Layout::vertical(constraints).split(area);
    let mut index = 0;

    draw_header(frame, chunks[index], app);
    index += 1;
    draw_tabs(frame, chunks[index], app);
    index += 1;
    if show_stats {
        draw_stats(frame, chunks[index], app);
        index += 1;
    }
    if show_warning {
        draw_warning(frame, chunks[index], app);
        index += 1;
    }
    draw_body(frame, chunks[index], app);
    index += 1;
    draw_footer(frame, chunks[index], app);

    match app.mode {
        Mode::Help => modals::help(frame, app),
        Mode::Palette => modals::palette(frame, app),
        Mode::Filter => modals::filter(frame, app),
        Mode::ActionMenu => modals::action_menu(frame, app),
        Mode::Confirm => modals::confirm(frame, app),
        Mode::Export => modals::export(frame, app),
        Mode::Text => modals::text_modal(frame, app),
        Mode::Input => modals::input(frame, app),
        Mode::Instances => instances::draw(frame, app),
        Mode::Activity
        | Mode::Files
        | Mode::FileOps
        | Mode::Privilege
        | Mode::Memory
        | Mode::Normal => {}
    }
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let columns = Layout::horizontal([Constraint::Min(24), Constraint::Length(21)]).split(area);
    let host = &app.snapshot.host;
    let os = if host.os_version.is_empty() {
        host.os_name.clone()
    } else {
        host.os_version.clone()
    };
    let mut spans = vec![
        Span::styled(" RTOP ", theme.accent_style()),
        Span::styled(format!("{} ", crate::VERSION), theme.muted_style()),
        Span::styled(host.hostname.clone(), theme.text_style()),
        Span::styled("  ·  ", theme.muted_style()),
        Span::styled(format!("{os} {}", host.kernel), theme.muted_style()),
        Span::styled("  ·  ", theme.muted_style()),
        Span::styled(
            format!(
                "{} {}",
                tr(lang, "已运行", "up"),
                util::human_duration(app.snapshot.uptime_secs, lang)
            ),
            theme.muted_style(),
        ),
    ];
    if app.paused {
        spans.push(Span::styled(
            format!("  ⏸ {}", tr(lang, "已暂停", "PAUSED")),
            theme.warn_style(),
        ));
    }
    if let Some(locked) = &app.locked {
        spans.push(Span::styled(
            format!("  🔒 {}", util::truncate_width(locked.short_title(), 40)),
            theme.accent_style(),
        ));
    } else if let Some(pid) = app.watched_pid {
        let name = app
            .snapshot
            .process(pid)
            .map(|process| process.name.as_str())
            .unwrap_or("");
        spans.push(Span::styled(
            format!("  {} {pid} {name}", tr(lang, "监视", "watch")),
            theme.info_style(),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), columns[0]);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(timefmt::format_clock(timefmt::now()), theme.text_style()),
            Span::styled(
                format!("  {} ", if app.lang == Lang::Zh { "中文" } else { "EN" }),
                theme.muted_style(),
            ),
        ]))
        .alignment(ratatui::layout::Alignment::Right),
        columns[1],
    );
}

fn draw_tabs(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = Theme::new(app.dark);
    let mut x = area.x;
    let right = area.x.saturating_add(area.width);
    for (index, section) in Section::ALL.iter().enumerate() {
        let label = format!(" {} {} ", index + 1, section.title(app.lang));
        let width = UnicodeWidthStr::width(label.as_str()) as u16;
        if x.saturating_add(width) > right {
            break;
        }
        let rect = Rect::new(x, area.y, width, 1);
        let style = if app.section == *section {
            Style::new()
                .fg(if app.dark {
                    ratatui::style::Color::Black
                } else {
                    ratatui::style::Color::White
                })
                .bg(theme.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            theme.muted_style()
        };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), rect);
        app.hit.tabs.push((rect, *section));
        x = x.saturating_add(width);
        if x < right {
            frame.render_widget(
                Paragraph::new(Span::styled("│", theme.border_style())),
                Rect::new(x, area.y, 1, 1),
            );
            x = x.saturating_add(1);
        }
    }
}

fn draw_stats(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let snapshot = &app.snapshot;
    let mut spans = Vec::new();
    spans.push(Span::styled("CPU ", theme.muted_style()));
    spans.extend(bar_spans(snapshot.cpu.usage_percent, 10, &theme));
    spans.push(Span::styled(
        format!(" {:>5.1}%", util::clamp_percent(snapshot.cpu.usage_percent)),
        Style::new().fg(theme.level(snapshot.cpu.usage_percent)),
    ));
    spans.push(Span::styled("   RAM ", theme.muted_style()));
    spans.extend(bar_spans(snapshot.memory.used_percent(), 10, &theme));
    spans.push(Span::styled(
        format!(" {:>5.1}%", snapshot.memory.used_percent()),
        Style::new().fg(theme.level(snapshot.memory.used_percent())),
    ));
    if snapshot.memory.swap_total_bytes > 0 {
        spans.push(Span::styled("   SWAP ", theme.muted_style()));
        spans.extend(bar_spans(snapshot.memory.swap_used_percent(), 6, &theme));
        spans.push(Span::styled(
            format!(" {:>4.0}%", snapshot.memory.swap_used_percent()),
            theme.muted_style(),
        ));
    }
    spans.push(Span::styled(
        format!(
            "   LOAD {:.2} {:.2} {:.2}",
            snapshot.load.one, snapshot.load.five, snapshot.load.fifteen
        ),
        theme.muted_style(),
    ));
    if let Some(temperature) = snapshot.cpu.temperature_c {
        spans.push(Span::styled(
            format!("   {temperature:.0}°C"),
            Style::new().fg(theme.temperature(temperature)),
        ));
    }
    if let Some(process) = app.locked_process() {
        spans.push(Span::styled(
            format!("   PID {} ", process.pid),
            theme.info_style(),
        ));
        spans.push(Span::styled(
            format!("CPU {:.1}%", process.cpu_percent),
            Style::new().fg(theme.level(process.cpu_percent)),
        ));
        spans.push(Span::styled(
            format!("   RSS {}", util::human_bytes(process.memory_bytes)),
            theme.muted_style(),
        ));
    } else {
        spans.push(Span::styled(
            format!(
                "   {} {}",
                snapshot.processes.len(),
                tr(lang, "进程", "proc")
            ),
            theme.muted_style(),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_warning(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let warning = app.snapshot.warnings.first().cloned().unwrap_or_default();
    let extra = app.snapshot.warnings.len().saturating_sub(1);
    let mut text = format!("! {warning}");
    if extra > 0 {
        text.push_str(&format!("  (+{extra} {})", tr(app.lang, "条", "more")));
    }
    frame.render_widget(
        Paragraph::new(Span::styled(
            util::truncate_width(&text, area.width as usize),
            theme.warn_style(),
        )),
        area,
    );
}

fn draw_body(frame: &mut Frame, area: Rect, app: &mut App) {
    let show_context = app.watched_pid.is_some()
        && area.height >= 18
        && matches!(
            app.section,
            Section::Disks | Section::Network | Section::Services | Section::Hardware
        );
    let show_global_files = !app.detail
        && app.section == Section::Disks
        && app.watched_pid.is_none()
        && !app.is_locked()
        && area.height >= 18;
    if show_context {
        let context_rows = app
            .config
            .ui
            .context_rows
            .min(area.height.saturating_sub(6))
            .max(4);
        let rows =
            Layout::vertical([Constraint::Min(6), Constraint::Length(context_rows)]).split(area);
        draw_section(frame, rows[0], app);
        watch_context::draw(frame, rows[1], app, app.section);
    } else if show_global_files {
        let panel_rows = app
            .config
            .ui
            .file_changes_rows
            .min(area.height.saturating_sub(6))
            .max(4);
        let rows =
            Layout::vertical([Constraint::Min(6), Constraint::Length(panel_rows)]).split(area);
        draw_section(frame, rows[0], app);
        filechanges::draw(frame, rows[1], app);
    } else {
        draw_section(frame, area, app);
    }
}

fn draw_section(frame: &mut Frame, area: Rect, app: &mut App) {
    match app.section {
        Section::Overview => overview::draw(frame, area, app),
        Section::Processes => processes::draw(frame, area, app),
        Section::Disks => resources::draw_disks(frame, area, app),
        Section::Network => resources::draw_network(frame, area, app),
        Section::Sensors => resources::draw_sensors(frame, area, app),
        Section::Services => services::draw(frame, area, app),
        Section::Hardware => hardware::draw(frame, area, app),
    }
}

fn normal_hints(app: &App) -> Vec<(&'static str, &'static str)> {
    let section = app.section;
    let lang = app.lang;
    let mut hints: Vec<(&'static str, &'static str)> = vec![
        ("1-7", tr(lang, "分区", "sections")),
        (
            "←→",
            if app.detail {
                tr(lang, "左加宽/右缩窄", "left wide/right narrow")
            } else {
                tr(lang, "切换分区", "switch section")
            },
        ),
    ];
    if section != Section::Overview {
        hints.push(("↑↓", tr(lang, "选择", "select")));
    }
    match section {
        Section::Overview => {
            hints.push(("Enter", tr(lang, "进程", "processes")));
            hints.push(("f", tr(lang, "跟随焦点", "follow focus")));
            hints.push(("x", tr(lang, "操作", "actions")));
        }
        Section::Processes => {
            hints.push(("Enter", tr(lang, "详情", "details")));
            hints.push(("a", tr(lang, "应用进程", "app processes")));
            hints.push(("x", tr(lang, "操作", "actions")));
            hints.push(("/", tr(lang, "搜索", "search")));
            hints.push(("s", tr(lang, "排序", "sort")));
            hints.push(("w", tr(lang, "监视/取消", "watch toggle")));
            if app.app_scope.is_some() {
                hints.push(("Esc", tr(lang, "退出应用", "leave app")));
            }
            hints.push(("f", tr(lang, "跟随焦点", "follow focus")));
        }
        Section::Disks => {
            hints.push(("Enter", tr(lang, "详情", "details")));
            hints.push((
                "x",
                if app.is_locked() {
                    tr(lang, "锁定文件入口", "scoped file entries")
                } else {
                    tr(lang, "磁盘/分区操作", "disk/partition actions")
                },
            ));
            hints.push(("F", tr(lang, "文件", "files")));
            if app.watched_pid.is_none() && !app.is_locked() {
                hints.push(("s", tr(lang, "保存变化", "save changes")));
                hints.push(("S", tr(lang, "另存", "save as")));
            }
            hints.push(("r", tr(lang, "刷新", "refresh")));
        }
        Section::Network => {
            hints.push(("Enter", tr(lang, "详情", "details")));
            hints.push(("x", tr(lang, "网络/VPN 操作", "network/VPN actions")));
            hints.push(("/", tr(lang, "过滤", "filter")));
            hints.push(("s", tr(lang, "排序", "sort")));
            hints.push(("v", tr(lang, "反向", "reverse")));
            hints.push(("c", tr(lang, "清空", "clear")));
            hints.push(("r", tr(lang, "刷新", "refresh")));
        }
        Section::Sensors => {
            hints.push(("Enter", tr(lang, "详情", "details")));
            hints.push(("r", tr(lang, "刷新", "refresh")));
        }
        Section::Services => {
            hints.push(("Enter", tr(lang, "详情", "details")));
            hints.push(("x", tr(lang, "启停/自启", "actions")));
            hints.push(("/", tr(lang, "搜索", "search")));
            hints.push(("r", tr(lang, "刷新", "refresh")));
        }
        Section::Hardware => {
            hints.push(("Enter", tr(lang, "详情", "details")));
            hints.push((
                "x",
                if app.is_locked() {
                    tr(lang, "锁定文件入口", "scoped file entries")
                } else {
                    tr(lang, "磁盘/分区操作", "disk/partition actions")
                },
            ));
            hints.push(("F", tr(lang, "文件", "files")));
            hints.push(("r", tr(lang, "刷新", "refresh")));
        }
    }
    if app.pane == PaneFocus::Context
        && app.section == Section::Disks
        && app.watched_pid.is_none()
        && !app.is_locked()
        && !app.file_change_detail
    {
        hints.push(("Enter", tr(lang, "详情/操作", "details/actions")));
    } else if app.detail {
        hints.push(("PgUp/PgDn", tr(lang, "滚动详情", "scroll details")));
    }
    let adjustable_panel =
        (app.section == Section::Disks && app.watched_pid.is_none() && !app.is_locked())
            || (app.section == Section::Network && !app.is_locked())
            || (app.watched_pid.is_some()
                && !app.is_locked()
                && matches!(
                    app.section,
                    Section::Disks | Section::Network | Section::Services | Section::Hardware
                ));
    if adjustable_panel {
        hints.push(("[", tr(lang, "减少面板", "panel -")));
        hints.push(("]", tr(lang, "增加面板", "panel +")));
    }
    if app.is_locked() {
        hints.push(("m", tr(lang, "内存编辑", "memory")));
    }
    if app.watched_pid.is_some() {
        hints.push(("W", tr(lang, "锁定弹窗", "lock popup")));
        hints.push(("i", tr(lang, "文件操作", "file ops")));
    }
    if app.locked.is_some() || app.watched_pid.is_some() {
        hints.push(("A", tr(lang, "活动记录", "activity")));
    }
    if app.file_change_detail {
        hints.push(("Tab", tr(lang, "左右窗口", "left/right pane")));
        hints.push((
            "↑↓",
            if app.pane == PaneFocus::Context {
                tr(lang, "选择文件", "select file")
            } else {
                tr(lang, "选择动作", "select action")
            },
        ));
        hints.push((
            "Enter",
            if app.pane == PaneFocus::Context {
                tr(lang, "进入详情", "enter details")
            } else {
                tr(lang, "执行", "run")
            },
        ));
        hints.push(("Esc", tr(lang, "退出详情", "exit details")));
    } else {
        hints.push(("Tab", tr(lang, "切换窗格", "switch pane")));
    }
    hints.push(("Y", tr(lang, "权限中心", "privileges")));
    hints.push(("o", tr(lang, "rtop 实例", "rtop instances")));
    if !app.is_locked() {
        hints.push(("e", tr(lang, "导出", "export")));
    }
    hints.push(("?", tr(lang, "帮助", "help")));
    hints.push(("q", tr(lang, "退出", "quit")));
    hints
}

fn hints_for(app: &App) -> Vec<(&'static str, &'static str)> {
    let lang = app.lang;
    match app.mode {
        Mode::Normal => normal_hints(app),
        Mode::Palette => vec![
            ("Tab", tr(lang, "补全", "complete")),
            ("Enter", tr(lang, "执行", "run")),
            ("Esc", tr(lang, "关闭", "close")),
        ],
        Mode::Filter => vec![
            ("Enter", tr(lang, "应用", "apply")),
            ("Esc", tr(lang, "取消", "cancel")),
            ("↑↓", tr(lang, "选择", "select")),
        ],
        Mode::Help | Mode::Text => vec![
            ("↑↓", tr(lang, "滚动", "scroll")),
            ("Esc", tr(lang, "关闭", "close")),
        ],
        Mode::ActionMenu => vec![
            ("↑↓", tr(lang, "选择", "select")),
            ("Enter", tr(lang, "执行", "run")),
            ("Esc", tr(lang, "关闭", "close")),
        ],
        Mode::Confirm => vec![
            ("y/Enter", tr(lang, "确认", "confirm")),
            ("n/Esc", tr(lang, "取消", "cancel")),
        ],
        Mode::Export => vec![
            ("↑↓", tr(lang, "选择格式", "choose format")),
            ("Enter", tr(lang, "导出", "export")),
            ("Esc", tr(lang, "取消", "cancel")),
        ],
        Mode::Input => vec![
            ("Enter", tr(lang, "确认", "confirm")),
            ("Esc", tr(lang, "取消", "cancel")),
        ],
        Mode::Instances => vec![
            ("↑↓", tr(lang, "选择", "select")),
            ("p", tr(lang, "暂停/恢复", "pause/resume")),
            ("m", tr(lang, "最小化/恢复", "minimize/restore")),
            ("x", tr(lang, "关闭", "close")),
            ("r", tr(lang, "刷新", "refresh")),
            ("Esc", tr(lang, "关闭", "close")),
        ],
        Mode::Memory | Mode::Files | Mode::Activity | Mode::Privilege | Mode::FileOps => vec![],
    }
}

fn hint_item_width(key: &str, description: &str) -> usize {
    UnicodeWidthStr::width(key)
        .saturating_add(UnicodeWidthStr::width(description))
        .saturating_add(3)
}

fn hint_chunks(
    hints: &[(&'static str, &'static str)],
    width: usize,
) -> Vec<Vec<(&'static str, &'static str)>> {
    let width = width.max(1);
    let mut chunks: Vec<Vec<(&'static str, &'static str)>> = Vec::new();
    let mut current: Vec<(&'static str, &'static str)> = Vec::new();
    let mut used = 0usize;
    for &(key, description) in hints {
        let item = hint_item_width(key, description);
        let separator = usize::from(!current.is_empty()) * 3;
        if !current.is_empty() && used.saturating_add(separator).saturating_add(item) > width {
            chunks.push(std::mem::take(&mut current));
            used = 0;
        }
        if !current.is_empty() {
            used = used.saturating_add(3);
        }
        current.push((key, description));
        used = used.saturating_add(item);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn draw_footer(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let hints = hints_for(app);
    let chunks = hint_chunks(&hints, area.width.saturating_sub(2) as usize);
    let status_row = area.height > 1;
    let max_hint_rows = area.height.saturating_sub(u16::from(status_row)) as usize;
    let hint_rows = chunks.len().min(max_hint_rows.max(1));
    let mut constraints: Vec<Constraint> = (0..hint_rows).map(|_| Constraint::Length(1)).collect();
    if status_row {
        constraints.push(Constraint::Length(1));
    }
    let rows = Layout::vertical(constraints).split(area);
    for (index, chunk) in chunks.iter().take(hint_rows).enumerate() {
        frame.render_widget(Paragraph::new(hint_line(chunk, &theme)), rows[index]);
    }
    if !status_row {
        return;
    }
    let status_index = rows.len().saturating_sub(1);
    let columns =
        Layout::horizontal([Constraint::Min(20), Constraint::Length(34)]).split(rows[status_index]);
    let (message, color) = if let Some(toast) = &app.toast {
        (
            util::truncate_width(&toast.text, columns[0].width.saturating_sub(1) as usize),
            theme.toast_color(toast.level),
        )
    } else if app.mode == Mode::Normal {
        (
            tr(
                lang,
                "按 : 输入命令 · 按 ? 查看全部按键与命令说明",
                "Press : for commands · ? for all keys and command help",
            )
            .to_string(),
            theme.muted,
        )
    } else {
        (String::new(), theme.muted)
    };
    frame.render_widget(
        Paragraph::new(Span::styled(message, Style::new().fg(color))),
        columns[0],
    );
    let status = format!(
        "{}{} · {}P/{}S · {} · {}ms",
        if app.lang == Lang::Zh { "中文" } else { "EN" },
        if app.paused {
            tr(lang, " · 暂停", " · paused")
        } else {
            ""
        },
        app.process_view.len(),
        app.service_view.len(),
        match app.pane {
            PaneFocus::List => tr(lang, "列表", "list"),
            PaneFocus::Detail => tr(lang, "详情", "details"),
            PaneFocus::Context => tr(lang, "上下文", "context"),
        },
        app.last_sample_ms
    );
    frame.render_widget(
        Paragraph::new(Span::styled(status, theme.muted_style()))
            .alignment(ratatui::layout::Alignment::Right),
        columns[1],
    );
}

/// Wrap an already-joined shortcut string on " · " boundaries.
pub fn wrap_hint_text(width: usize, text: &str) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    for item in text.split(" · ") {
        let separator = if current.is_empty() { 0 } else { 3 };
        let item_width = UnicodeWidthStr::width(item);
        if !current.is_empty()
            && UnicodeWidthStr::width(current.as_str()) + separator + item_width > width
        {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push_str(" · ");
        }
        current.push_str(item);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    for line in &mut lines {
        *line = util::truncate_width(line.as_str(), width);
    }
    lines
}

pub fn detail_action_lines(app: &App, lang: Lang, theme: &Theme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if app.detail_actions.is_empty() {
        return lines;
    }
    lines.push(Line::from(Span::styled(
        tr(
            lang,
            "操作 · ↑↓ 选择 · Enter 执行",
            "Actions · ↑↓ select · Enter run",
        ),
        theme.title_style(),
    )));
    for (index, choice) in app.detail_actions.iter().enumerate() {
        let selected = index == app.detail_action_index;
        let style = if selected {
            theme.selected_style()
        } else {
            theme.text_style()
        };
        lines.push(Line::from(vec![
            Span::styled(if selected { "▶ " } else { "  " }, theme.accent_style()),
            Span::styled(choice.label.clone(), style),
            Span::styled(format!("  {}", choice.description), theme.muted_style()),
        ]));
    }
    lines.push(Line::from(""));
    lines
}

pub fn detail_columns(area: Rect, app: &App) -> (Rect, Rect) {
    let max_width = area.width.saturating_sub(40).max(30);
    let detail_width = app.config.ui.detail_width.clamp(30, max_width);
    let columns =
        Layout::horizontal([Constraint::Min(40), Constraint::Length(detail_width)]).split(area);
    (columns[0], columns[1])
}

pub fn pane_title(app: &App, pane: PaneFocus, title: impl Into<String>) -> String {
    let title = title.into();
    if app.pane == pane {
        format!("▶ {title}")
    } else {
        title
    }
}

fn hint_line(hints: &[(&str, &str)], theme: &Theme) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, (key, description)) in hints.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", theme.muted_style()));
        }
        spans.push(Span::styled(
            format!(" {key} "),
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(format!(" {description}"), theme.muted_style()));
    }
    Line::from(spans)
}

/// Coloured bar spans: filled blocks plus a dim remainder.
pub fn bar_spans(percent: f32, width: usize, theme: &Theme) -> Vec<Span<'static>> {
    let percent = util::clamp_percent(percent) / 100.0;
    let filled = ((percent * width as f32).round() as usize).min(width);
    let color = theme.level(percent * 100.0);
    vec![
        Span::styled("█".repeat(filled), Style::new().fg(color)),
        Span::styled(
            "░".repeat(width.saturating_sub(filled)),
            theme.muted_style(),
        ),
    ]
}

pub fn panel<'a>(title: impl Into<String>, theme: &Theme) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme.border_style())
        .title(Line::from(vec![
            Span::raw(" "),
            Span::styled(title.into(), theme.title_style()),
            Span::raw(" "),
        ]))
}

pub fn header_row(cells: Vec<&str>, theme: &Theme) -> Row<'static> {
    Row::new(
        cells
            .into_iter()
            .map(|cell| ratatui::widgets::Cell::from(cell.to_string()))
            .collect::<Vec<_>>(),
    )
    .style(Style::new().fg(theme.muted).add_modifier(Modifier::BOLD))
}

/// Clamp a manual scroll offset so the selection stays visible.
pub fn visible_window(
    total: usize,
    selected: usize,
    height: usize,
    scroll: &mut usize,
) -> (usize, usize) {
    let height = height.max(1);
    if total == 0 {
        *scroll = 0;
        return (0, 0);
    }
    let selected = selected.min(total - 1);
    if selected < *scroll {
        *scroll = selected;
    }
    if selected >= *scroll + height {
        *scroll = selected + 1 - height;
    }
    *scroll = (*scroll).min(total.saturating_sub(1));
    let end = (*scroll + height).min(total).max(*scroll);
    (*scroll, end)
}

/// Tiny unicode sparkline for the last `width` percentages.
pub fn sparkline(values: impl IntoIterator<Item = f32>, width: usize) -> String {
    const CHARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let values: Vec<f32> = values.into_iter().collect();
    let width = width.max(1);
    let start = values.len().saturating_sub(width);
    values[start..]
        .iter()
        .map(|value| {
            let value = if value.is_finite() {
                value.clamp(0.0, 100.0)
            } else {
                0.0
            };
            let index = ((value / 100.0 * 7.0).round() as usize).min(7);
            CHARS[index]
        })
        .collect()
}

pub fn empty_state(lang: Lang, what: &str) -> Paragraph<'static> {
    Paragraph::new(Span::styled(
        format!("\n  {} {what}", tr(lang, "暂无数据：", "No data:")),
        Style::new().fg(ratatui::style::Color::DarkGray),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_keeps_selection_visible() {
        let mut scroll = 0;
        assert_eq!(visible_window(100, 0, 10, &mut scroll), (0, 10));
        assert_eq!(visible_window(100, 15, 10, &mut scroll), (6, 16));
        assert_eq!(visible_window(100, 3, 10, &mut scroll), (3, 13));
        assert_eq!(visible_window(100, 99, 10, &mut scroll), (90, 100));
        assert_eq!(visible_window(0, 0, 10, &mut scroll), (0, 0));
        assert_eq!(visible_window(3, 2, 10, &mut scroll), (0, 3));
    }

    #[test]
    fn sparklines_are_bounded_and_coloured() {
        let text = sparkline([0.0, 25.0, 50.0, 75.0, 100.0], 10);
        assert_eq!(text.chars().count(), 5);
        assert_eq!(text.chars().next(), Some('▁'));
        assert_eq!(text.chars().last(), Some('█'));
        let long = sparkline((0..100).map(|value| value as f32), 10);
        assert_eq!(long.chars().count(), 10);
        let nan = sparkline([f32::NAN], 5);
        assert_eq!(nan, "▁");
    }

    #[test]
    fn bars_have_requested_width() {
        let theme = Theme::new(true);
        let spans = bar_spans(50.0, 10, &theme);
        let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
        assert_eq!(UnicodeWidthStr::width(text.as_str()), 10);
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use crate::actions::Signal;
    use crate::app::{App, PendingKind};
    use crate::model::{
        BatteryInfo, BlockDevice, CoreInfo, DiskInfo, FocusInfo, GpuInfo, HardwareInfo, NetInfo,
        ProcessInfo, Sensor, SensorKind, ServiceInfo, ServiceScope, Snapshot,
    };
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn fixture() -> Snapshot {
        let mut snapshot = Snapshot::new();
        snapshot.generated_at = 1_700_000_000;
        snapshot.uptime_secs = 90_061;
        snapshot.host.hostname = "testhost".into();
        snapshot.host.os_name = "Linux".into();
        snapshot.host.os_version = "Arch Linux".into();
        snapshot.host.kernel = "6.12.1".into();
        snapshot.host.arch = "x86_64".into();
        snapshot.host.user = "alice".into();
        snapshot.host.shell = "/bin/zsh".into();
        snapshot.host.desktop = "Hyprland".into();
        snapshot.host.timezone = "UTC+08:00".into();
        snapshot.host.boot_time = 1_699_909_939;
        snapshot.cpu.model = "AMD Ryzen 9 7950X".into();
        snapshot.cpu.vendor = "AMD".into();
        snapshot.cpu.physical_cores = 16;
        snapshot.cpu.logical_cores = 4;
        snapshot.cpu.usage_percent = 42.5;
        snapshot.cpu.frequency_mhz = 4_200;
        snapshot.cpu.governor = Some("performance".into());
        snapshot.cpu.temperature_c = Some(52.0);
        snapshot.cpu.per_core = (0..4)
            .map(|id| CoreInfo {
                id,
                usage_percent: 10.0 * id as f32,
                frequency_mhz: 4_200,
            })
            .collect();
        snapshot.memory.total_bytes = 16 * 1024 * 1024 * 1024;
        snapshot.memory.used_bytes = 8 * 1024 * 1024 * 1024;
        snapshot.memory.available_bytes = 8 * 1024 * 1024 * 1024;
        snapshot.memory.cached_bytes = Some(2 * 1024 * 1024 * 1024);
        snapshot.memory.buffers_bytes = Some(512 * 1024 * 1024);
        snapshot.memory.swap_total_bytes = 4 * 1024 * 1024 * 1024;
        snapshot.memory.swap_used_bytes = 512 * 1024 * 1024;
        snapshot.load.one = 1.2;
        snapshot.load.five = 1.0;
        snapshot.load.fifteen = 0.9;
        snapshot.load.runnable = 3;
        snapshot.load.total_threads = 1_234;
        snapshot.disks.push(DiskInfo {
            name: "nvme0n1p2".into(),
            mount_point: "/".into(),
            fs: "ext4".into(),
            kind: "SSD".into(),
            total_bytes: 500 * 1024 * 1024 * 1024,
            used_bytes: 200 * 1024 * 1024 * 1024,
            available_bytes: 300 * 1024 * 1024 * 1024,
            ..Default::default()
        });
        snapshot.networks.push(NetInfo {
            name: "wlan0".into(),
            mac: "aa:bb:cc:dd:ee:ff".into(),
            addresses: vec!["192.0.2.10/24".into()],
            received_bytes: 1_000_000,
            transmitted_bytes: 500_000,
            received_per_sec: 2048.0,
            transmitted_per_sec: 1024.0,
            mtu: 1500,
            speed_mbps: Some(866),
            state: "up".into(),
            ..Default::default()
        });
        for (index, kind) in [SensorKind::Temperature, SensorKind::Fan]
            .into_iter()
            .enumerate()
        {
            snapshot.sensors.push(Sensor {
                id: format!("sensor{index}"),
                label: format!("Package id {index}"),
                kind,
                value: if kind == SensorKind::Temperature {
                    52.0
                } else {
                    1200.0
                },
                unit: kind.default_unit().into(),
                max: Some(100.0),
                critical: Some(105.0),
                source: "hwmon:coretemp".into(),
                ..Default::default()
            });
        }
        for (pid, name, cpu) in [(1, "alpha", 10.0), (2, "beta", 30.0), (3, "gamma", 20.0)] {
            snapshot.processes.push(ProcessInfo {
                pid,
                parent_pid: Some(1),
                name: name.into(),
                user: Some("alice".into()),
                cmd: format!("/usr/bin/{name} --flag"),
                exe: Some(format!("/usr/bin/{name}")),
                cwd: Some("/home/alice".into()),
                status: "sleep".into(),
                cpu_percent: cpu,
                memory_bytes: pid as u64 * 256 * 1024 * 1024,
                virtual_memory_bytes: 1024 * 1024 * 1024,
                start_time: 1_699_999_000,
                run_time_secs: 3_600,
                nice: Some(0),
                threads: Some(8),
                ..Default::default()
            });
        }
        snapshot.services.push(ServiceInfo {
            name: "sshd".into(),
            description: "OpenSSH Daemon".into(),
            active_state: "active".into(),
            sub_state: "running".into(),
            unit_file_state: Some("enabled".into()),
            scope: ServiceScope::System,
            ..Default::default()
        });
        snapshot.services.push(ServiceInfo {
            name: "broken".into(),
            description: "Broken unit".into(),
            active_state: "failed".into(),
            sub_state: "failed".into(),
            unit_file_state: Some("disabled".into()),
            scope: ServiceScope::System,
            ..Default::default()
        });
        snapshot.hardware = HardwareInfo {
            product: Some("ThinkPad X1".into()),
            vendor: Some("LENOVO".into()),
            board: Some("21HM".into()),
            board_vendor: Some("LENOVO".into()),
            bios_vendor: Some("LENOVO".into()),
            bios_version: Some("N3WET21W".into()),
            bios_date: Some("2024-01-01".into()),
            chassis: Some("Notebook (10)".into()),
            gpus: vec![GpuInfo {
                name: "Intel Iris Xe".into(),
                driver: Some("i915".into()),
                pci_address: Some("0000:00:02.0".into()),
                ..Default::default()
            }],
            batteries: vec![BatteryInfo {
                name: "BAT0".into(),
                status: "Discharging".into(),
                capacity_percent: Some(73),
                power_now_w: Some(12.5),
                energy_now_wh: Some(45.0),
                energy_full_wh: Some(60.0),
                ..Default::default()
            }],
            block_devices: vec![BlockDevice {
                name: "nvme0n1".into(),
                path: "/dev/nvme0n1".into(),
                size_bytes: 1_024_000_000_000,
                model: Some("Samsung SSD".into()),
                rotational: Some(false),
                kind: "NVMe".into(),
                ..Default::default()
            }],
        };
        snapshot.focus = Some(FocusInfo {
            pid: Some(2),
            app: "kitty".into(),
            title: "~/src".into(),
            class: "kitty".into(),
            source: "hyprland".into(),
        });
        snapshot
    }

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| super::draw(frame, app))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        // Wide CJK glyphs occupy a second cell that shows up as a space in the
        // test buffer; strip whitespace so substring assertions are stable.
        out.chars().filter(|ch| !ch.is_whitespace()).collect()
    }

    #[test]
    fn renders_every_section_in_both_languages() {
        for lang in [crate::i18n::Lang::Zh, crate::i18n::Lang::En] {
            for (section, marker) in [
                (Section::Overview, "Ryzen"),
                (Section::Processes, "TIME+"),
                (Section::Disks, "ext4"),
                (Section::Network, "wlan0"),
                (Section::Sensors, "coretemp"),
                (Section::Services, "sshd"),
                (Section::Hardware, "nvme0n1"),
            ] {
                let mut app = App::demo(fixture(), lang);
                app.set_section(section);
                let text = render(&mut app, 120, 40);
                assert!(
                    text.contains(marker),
                    "section {:?} lang {:?} missing {marker:?}:\n{text}",
                    section,
                    lang
                );
                assert!(!text.contains("panicked"));
            }
        }
    }

    #[test]
    fn renders_overlays() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::Zh);
        app.open_help();
        let text = render(&mut app, 120, 40);
        assert!(text.contains("帮助"));
        assert!(text.contains("命令面板"));

        app.mode = Mode::Normal;
        app.set_section(Section::Processes);
        app.open_palette();
        let text = render(&mut app, 120, 40);
        assert!(text.contains("命令"));
        assert!(text.contains("section"));

        app.mode = Mode::Normal;
        app.open_filter();
        let text = render(&mut app, 120, 40);
        assert!(text.contains("搜索"));

        app.mode = Mode::Normal;
        app.open_action_menu();
        let text = render(&mut app, 120, 40);
        assert!(text.contains("TERM"));
        assert!(text.contains("优雅退出"));

        app.mode = Mode::Instances;
        app.instances.clear();
        let text = render(&mut app, 120, 40);
        assert!(text.contains("rtop实例"));
        assert!(text.contains("当前系统所有rtop交互进程"));

        app.mode = Mode::Files;
        app.files = Some(crate::files::FileBrowser::open("/tmp"));
        let text = render(&mut app, 120, 40);
        assert!(text.contains("rtopfiles"));
        app.files = None;
        app.mode = Mode::Normal;

        app.watched_pid = Some(2);
        app.open_activity();
        let text = render(&mut app, 120, 40);
        assert!(text.contains("rtopactivity"));
        app.mode = Mode::Normal;
        app.activity = None;

        app.open_privilege();
        let text = render(&mut app, 130, 40);
        assert!(text.contains("权限与依赖中心"));
        app.privilege = None;
        app.mode = Mode::Normal;

        app.mode = Mode::Normal;
        app.request_action(PendingKind::Signal {
            pid: 2,
            signal: Signal::Term,
            process_name: "beta".into(),
        });
        let text = render(&mut app, 120, 40);
        assert!(text.contains("确认发送信号"));
        assert!(text.contains("beta"));
    }

    #[test]
    fn renders_export_and_text_modals() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::En);
        app.open_export();
        let text = render(&mut app, 120, 40);
        assert!(text.contains("Exportsnapshot"));
        assert!(text.contains("JSON"));

        app.mode = Mode::Normal;
        app.open_text_modal("sysctl", vec!["vm.swappiness = 60".into()]);
        let text = render(&mut app, 120, 40);
        assert!(text.contains("sysctl"));
        assert!(text.contains("vm.swappiness"));
    }

    #[test]
    fn renders_disk_image_input() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::Zh);
        app.open_disk_image_input("/dev/nvme0n1");
        let text = render(&mut app, 120, 40);
        assert!(text.contains("写入镜像"));
        assert!(text.contains("/dev/nvme0n1"));
        assert!(text.contains("Enter"));
    }

    #[test]
    fn renders_locked_panel_across_all_sections() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::Zh);
        app.lock_focus(crate::model::LockedFocus {
            pid: 2,
            app: "kitty".into(),
            title: "term".into(),
            class: "kitty".into(),
        });
        let text = render(&mut app, 120, 40);
        assert!(text.contains("🔒") || text.contains("锁定"));
        assert!(text.contains("beta"));
        for section in Section::ALL {
            app.set_section(section);
            let _ = render(&mut app, 120, 40);
        }
    }

    #[test]
    fn renders_locked_network_connections() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::Zh);
        app.lock_focus(crate::model::LockedFocus {
            pid: 2,
            app: "kitty".into(),
            title: "term".into(),
            class: "kitty".into(),
        });
        app.connections = vec![crate::model::ProcessConnection {
            protocol: "tcp".into(),
            local: "127.0.0.1:8080".into(),
            remote: "127.0.0.1:5432".into(),
            state: "ESTABLISHED".into(),
            inode: 42,
        }];
        app.set_section(Section::Network);
        let text = render(&mut app, 120, 40);
        assert!(text.contains("TCP/UDP"));
        assert!(text.contains("ESTABLISHED"));
        assert!(text.contains("127.0.0.1:8080"));
    }

    #[test]
    fn renders_resource_details() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::Zh);
        for (section, title) in [
            (Section::Disks, "磁盘详情"),
            (Section::Network, "网络详情"),
            (Section::Sensors, "传感器详情"),
            (Section::Hardware, "块设备详情"),
        ] {
            app.section = section;
            app.selected = 0;
            app.detail = true;
            let text = render(&mut app, 120, 40);
            assert!(text.contains(title), "{section:?}: {text}");
        }
    }

    #[test]
    fn rendered_watched_process_highlight() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::Zh);
        app.set_section(Section::Processes);
        app.set_watch(Some(2));
        let text = render(&mut app, 120, 40);
        assert!(text.contains("◉"));
        assert!(text.contains("监视2"));
        assert!(text.contains("锁定监视弹窗"));
    }

    #[test]
    fn renders_memory_workspace() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::Zh);
        app.lock_focus(crate::model::LockedFocus {
            pid: 2,
            app: "kitty".into(),
            title: "term".into(),
            class: "kitty".into(),
        });
        app.open_memory();
        assert_eq!(app.mode, Mode::Memory);
        let text = render(&mut app, 120, 40);
        assert!(text.contains("rtopmemory"));
        for page in crate::memory_view::MemoryPage::ALL {
            app.memory.as_mut().unwrap().page = page;
            let _ = render(&mut app, 120, 40);
        }
        app.close_memory();
        assert_eq!(app.mode, Mode::Normal);
    }

    #[test]
    fn records_click_targets() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::Zh);
        app.set_section(Section::Processes);
        let _ = render(&mut app, 120, 40);
        assert_eq!(app.hit.tabs.len(), 7);
        assert!(app.hit.rows.is_some());
        assert!(app.hit.row_count >= 1);
    }

    #[test]
    fn hint_chunks_wrap_to_narrow_width() {
        let hints = vec![
            ("Enter", "open details"),
            ("w", "watch toggle"),
            ("W", "lock popup"),
            ("i", "file operations"),
            ("q", "quit"),
        ];
        let chunks = hint_chunks(&hints, 24);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|chunk| !chunk.is_empty()));
    }

    #[test]
    fn small_terminals_do_not_panic() {
        let mut app = App::demo(fixture(), crate::i18n::Lang::Zh);
        let text = render(&mut app, 30, 5);
        assert!(text.contains("终端太小"));
        let _ = render(&mut app, 70, 12);
        app.mode = Mode::Instances;
        let _ = render(&mut app, 40, 12);
        app.mode = Mode::Files;
        app.files = Some(crate::files::FileBrowser::open("/tmp"));
        let _ = render(&mut app, 40, 12);
        app.files = None;
        app.mode = Mode::Normal;
        let _ = render(&mut app, 100, 24);
    }
}
