//! Process table with filtering, sorting, details and guided actions.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, Wrap};

use crate::app::{App, PaneFocus};
use crate::i18n::tr;
use crate::{timefmt, util};

use super::theme::Theme;
use super::{detail_action_lines, detail_columns, header_row, pane_title, panel, visible_window};

pub fn draw(frame: &mut Frame, area: Rect, app: &mut App) {
    let detail = app.detail && area.width >= 100;
    let areas = if detail {
        let (list, detail) = detail_columns(area, app);
        (list, Some(detail))
    } else {
        (area, None)
    };
    draw_list(frame, areas.0, app);
    if let Some(detail_area) = areas.1 {
        draw_detail(frame, detail_area, app);
    }
}

fn draw_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let watch_banner = app.watched_pid.is_some();
    let rows_area = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(if watch_banner { 1 } else { 0 }),
        Constraint::Min(3),
    ])
    .split(area);
    let total = if app.is_locked() {
        app.process_view.len()
    } else {
        app.snapshot.processes.len()
    };
    let filter = if app.process_filter.is_empty() {
        tr(lang, "无", "none").to_string()
    } else {
        app.process_filter.clone()
    };
    let lock = app
        .locked_label()
        .map(|label| format!("🔒 {}  ·  ", util::truncate_width(&label, 34)))
        .unwrap_or_default();
    let app_info = app
        .app_scope
        .as_ref()
        .map(|scope| {
            format!(
                "{} {} · {} {} · Esc {}  ·  ",
                tr(lang, "应用", "app"),
                util::truncate_width(&scope.app, 24),
                app.process_view.len(),
                tr(lang, "个", "total"),
                tr(lang, "返回", "back")
            )
        })
        .unwrap_or_default();
    let info = if app.is_locked() {
        let main = app.locked.as_ref().map(|locked| locked.pid).unwrap_or(0);
        format!(
            "{lock}{app_info}{} {main}  ·  {} {}（★）  ·  {} {}  ·  {}",
            tr(lang, "主 PID", "main PID"),
            tr(lang, "关联", "related"),
            app.process_view.len(),
            tr(lang, "筛选", "filter"),
            util::truncate_width(&filter, 18),
            tr(lang, "Enter 详情 · x 操作", "Enter details · x actions")
        )
    } else {
        format!(
            "{lock}{app_info}{}: {}  ·  {}: {} {}  ·  {} {}/{}  ·  {}",
            tr(lang, "筛选", "filter"),
            util::truncate_width(&filter, 24),
            tr(lang, "排序", "sort"),
            app.sort.label(lang),
            if app.sort_desc { "↓" } else { "↑" },
            tr(lang, "匹配", "matches"),
            app.process_view.len(),
            total,
            tr(
                lang,
                "Enter 详情 · x 操作 · / 搜索",
                "Enter details · x actions · / search"
            )
        )
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            util::truncate_width(&info, area.width as usize),
            theme.muted_style(),
        )),
        rows_area[0],
    );

    if let Some(pid) = app.watched_pid {
        let name = app
            .snapshot
            .process(pid)
            .map(|process| process.name.as_str())
            .unwrap_or("—");
        let banner = format!(
            "◉ {} PID {pid} {name}  ·  W {}",
            tr(lang, "监视", "WATCHING"),
            tr(lang, "锁定监视弹窗", "lock watch popup")
        );
        frame.render_widget(
            Paragraph::new(Span::styled(
                util::truncate_width(&banner, area.width as usize),
                theme.watched_style(),
            )),
            rows_area[1],
        );
    }
    let table_area = rows_area[2];
    let visible_height = table_area.height.saturating_sub(3) as usize;
    app.list_height = visible_height.max(1);
    let (start, end) = visible_window(
        app.process_view.len(),
        app.selected,
        visible_height.max(1),
        &mut app.scroll,
    );

    let windows = &app.snapshot.windows;
    let max_window_width = app.process_view[start..end]
        .iter()
        .filter(|process| windows.contains_key(&process.pid))
        .map(|process| window_cell(process.pid, windows).chars().count())
        .max()
        .unwrap_or(0);
    let show_window = area.width >= 110 && max_window_width > 0;
    let window_width = (area.width / 4)
        .clamp(18, 40)
        .min((max_window_width as u16).saturating_add(2).max(18));
    let mut rows: Vec<Row> = Vec::new();
    let main_pid = app.locked.as_ref().map(|locked| locked.pid);
    for (index, process) in app.process_view[start..end].iter().enumerate() {
        let selected = start + index == app.selected;
        let is_main = main_pid == Some(process.pid);
        let is_watched = app.watched_pid == Some(process.pid);
        let style = if selected {
            theme.selected_style()
        } else if is_watched {
            theme.watched_style()
        } else if is_main {
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        let cpu_style = Style::new().fg(theme.level(process.cpu_percent));
        let mem = process.mem_percent(app.snapshot.total_memory());
        let mut cells = vec![
            Cell::from(process.pid.to_string()),
            Cell::from(process.user.clone().unwrap_or_else(|| "—".into())),
            Cell::from(process.nice.map(util::signed).unwrap_or_else(|| "-".into())),
            Cell::from(process.status_letter()),
            Cell::from(if is_watched {
                Span::styled("◉", theme.watched_style())
            } else {
                Span::raw(" ")
            }),
            Cell::from(Span::styled(
                format!("{:.1}", process.cpu_percent),
                cpu_style,
            )),
            Cell::from(Span::styled(
                format!("{mem:.1}"),
                Style::new().fg(theme.level(mem)),
            )),
            Cell::from(util::human_bytes(process.memory_bytes)),
            Cell::from(util::process_time(process.run_time_secs)),
        ];
        if show_window {
            cells.push(Cell::from(window_cell(process.pid, windows)));
        }
        cells.push(Cell::from(format!(
            "{}{}{}",
            if is_main { "★ " } else { "" },
            if is_watched { "◉ " } else { "" },
            process.command_line()
        )));
        rows.push(Row::new(cells).style(style));
    }

    let mut widths = vec![
        Constraint::Length(7),
        Constraint::Length(10),
        Constraint::Length(4),
        Constraint::Length(2),
        Constraint::Length(3),
        Constraint::Length(6),
        Constraint::Length(6),
        Constraint::Length(9),
        Constraint::Length(8),
    ];
    let mut headers = vec![
        "PID",
        tr(lang, "用户", "USER"),
        "NI",
        "S",
        "W",
        "CPU%",
        "MEM%",
        "RSS",
        "TIME+",
    ];
    if show_window {
        widths.push(Constraint::Length(window_width));
        headers.push(tr(lang, "应用/窗口", "APP/WINDOW"));
    }
    widths.push(Constraint::Min(10));
    headers.push(tr(lang, "命令", "COMMAND"));
    let header = header_row(headers, &theme);
    let watch_note = app
        .watched_pid
        .map(|pid| format!(" · {} {pid}", tr(lang, "监视", "watch")))
        .unwrap_or_default();
    let title = if let Some(scope) = &app.app_scope {
        format!(
            "{} {} · {} {} · Esc {}",
            tr(lang, "应用", "app"),
            util::truncate_width(&scope.app, 34),
            app.process_view.len(),
            tr(lang, "个进程", "processes"),
            tr(lang, "返回", "back")
        )
    } else if let Some(locked) = &app.locked {
        format!(
            "{} · {} · {} {}{watch_note}",
            tr(lang, "关联进程", "Related processes"),
            util::truncate_width(locked.short_title(), 34),
            app.process_view.len(),
            tr(lang, "个", "total")
        )
    } else {
        format!(
            "{} · {}{watch_note}",
            tr(lang, "进程", "Processes"),
            app.process_view.len()
        )
    };
    let table = Table::new(rows, widths)
        .header(header)
        .block(panel(title, &theme))
        .column_spacing(1);
    frame.render_widget(table, table_area);

    app.hit.rows = Some(Rect::new(
        table_area.x.saturating_add(1),
        table_area.y.saturating_add(2),
        table_area.width.saturating_sub(2),
        visible_height as u16,
    ));
    app.hit.row_offset = start;
    app.hit.row_count = end.saturating_sub(start);

    if app.process_view.is_empty() {
        let message = if app.is_locked() {
            format!(
                "{} {}",
                tr(
                    lang,
                    "锁定的进程已退出或不可见:",
                    "the locked process exited or is not visible:"
                ),
                app.locked
                    .as_ref()
                    .map(|locked| locked.label())
                    .unwrap_or_default()
            )
        } else if app.process_filter.is_empty() {
            tr(lang, "没有进程数据", "no process data").to_string()
        } else {
            format!(
                "{} {:?}",
                tr(lang, "没有匹配的进程:", "no processes match:"),
                app.process_filter
            )
        };
        let inner = Rect::new(
            table_area.x + 1,
            table_area.y + 3,
            table_area.width.saturating_sub(2),
            table_area.height.saturating_sub(4),
        );
        frame.render_widget(
            Paragraph::new(Span::styled(message, theme.muted_style())),
            inner,
        );
    }
}

fn window_cell(
    pid: u32,
    windows: &std::collections::HashMap<u32, crate::model::WindowInfo>,
) -> String {
    windows
        .get(&pid)
        .map(|window| {
            if window.class.is_empty() {
                window.title.clone()
            } else if window.title.is_empty() {
                window.class.clone()
            } else {
                format!("{} · {}", window.class, window.title)
            }
        })
        .unwrap_or_else(|| "—".into())
}

fn draw_detail(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let block = panel(
        pane_title(
            app,
            PaneFocus::Detail,
            tr(lang, "进程详情", "Process details"),
        ),
        &theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(process) = app.selected_process() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "未选择进程", "no process selected"),
                theme.muted_style(),
            )),
            inner,
        );
        return;
    };
    let width = inner.width.saturating_sub(1) as usize;
    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled(
            process.name.clone(),
            theme.text_style().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  {}", process.status_letter()),
            theme.muted_style(),
        ),
    ]));
    lines.push(Line::from(Span::styled(
        format!(
            "PID {}  ·  {} {}  ·  {} {}",
            process.pid,
            tr(lang, "父", "ppid"),
            process
                .parent_pid
                .map(|pid| pid.to_string())
                .unwrap_or_else(|| "—".into()),
            tr(lang, "用户", "user"),
            process.user.as_deref().unwrap_or("—")
        ),
        theme.muted_style(),
    )));
    if let Some(window) = app.snapshot.windows.get(&process.pid) {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", tr(lang, "应用/窗口", "app/window")),
                theme.muted_style(),
            ),
            Span::styled(window.label(), theme.text_style()),
        ]));
    }
    lines.push(Line::from(vec![
        Span::styled("CPU ", theme.muted_style()),
        Span::styled(
            format!("{:.1}%  ", process.cpu_percent),
            Style::new().fg(theme.level(process.cpu_percent)),
        ),
        Span::styled("MEM ", theme.muted_style()),
        Span::styled(
            format!(
                "{:.1}%  {}",
                process.mem_percent(app.snapshot.total_memory()),
                util::human_bytes(process.memory_bytes)
            ),
            theme.text_style(),
        ),
    ]));
    lines.push(Line::from(Span::styled(
        format!(
            "nice {}  ·  {} {}  ·  VSZ {}",
            process.nice.map(util::signed).unwrap_or_else(|| "—".into()),
            tr(lang, "线程", "threads"),
            process
                .threads
                .map(|threads| threads.to_string())
                .unwrap_or_else(|| "—".into()),
            util::human_bytes(process.virtual_memory_bytes)
        ),
        theme.muted_style(),
    )));
    lines.push(Line::from(Span::styled(
        format!(
            "{} {}  ·  {} {}",
            tr(lang, "启动", "started"),
            timefmt::format_ts_short(process.start_time),
            tr(lang, "运行", "runtime"),
            util::human_duration(process.run_time_secs, lang)
        ),
        theme.muted_style(),
    )));
    lines.push(Line::from(Span::styled(
        format!(
            "{} {}  ·  {} {}",
            tr(lang, "读", "read"),
            util::human_bytes(process.disk_read_bytes),
            tr(lang, "写", "write"),
            util::human_bytes(process.disk_write_bytes)
        ),
        theme.muted_style(),
    )));
    if let Some(exe) = &process.exe {
        lines.push(Line::from(Span::styled(
            format!("EXE {exe}"),
            theme.muted_style(),
        )));
    }
    if let Some(cwd) = &process.cwd {
        lines.push(Line::from(Span::styled(
            format!("CWD {cwd}"),
            theme.muted_style(),
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(lang, "命令", "Command"),
        theme.title_style(),
    )));
    for line in wrap_text(process.command_line(), width.max(10)) {
        lines.push(Line::from(Span::styled(line, theme.text_style())));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(
            lang,
            "↑↓ 选择操作 · Enter 执行 · PgUp/PgDn 信息 · Esc 关闭",
            "↑↓ select · Enter run · PgUp/PgDn info · Esc close",
        ),
        theme.info_style(),
    )));
    let lines: Vec<Line> = detail_action_lines(app, lang, &theme)
        .into_iter()
        .chain(lines)
        .collect();
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((app.detail_scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if util::truncate_width(&candidate, width) != candidate {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current = util::truncate_width(word, width);
        } else {
            current = candidate;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}
