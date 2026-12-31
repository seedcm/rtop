//! Rolling application network activity list and side detail.

use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, Wrap};

use crate::app::{App, PaneFocus};
use crate::i18n::tr;
use crate::netactivity::NetActivityRecord;
use crate::{timefmt, util};

use super::theme::Theme;
use super::{detail_action_lines, header_row, pane_title, panel};

fn remote_endpoint(record: &NetActivityRecord) -> String {
    if record.remote_port == 0 {
        record.remote.clone()
    } else {
        format!("{}:{}", record.remote, record.remote_port)
    }
}

fn local_endpoint(record: &NetActivityRecord) -> String {
    format!("{}:{}", record.local, record.local_port)
}

fn state_label(record: &NetActivityRecord, lang: crate::i18n::Lang) -> &'static str {
    if record.active {
        tr(lang, "活动", "active")
    } else {
        tr(lang, "结束", "ended")
    }
}

fn window_start(selected: usize, len: usize, visible: usize) -> usize {
    if len == 0 || visible == 0 {
        return 0;
    }
    selected
        .saturating_sub(visible / 2)
        .min(len.saturating_sub(visible))
}

pub fn draw_list(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let compact = area.width < 115;
    let visible = area.height.saturating_sub(3).max(1) as usize;
    let total = app.net_records.len();
    let start = window_start(app.net_selected, app.net_view.len(), visible);
    let now = timefmt::now();
    let mut rows = Vec::new();
    for (index, record) in app.net_view.iter().enumerate().skip(start).take(visible) {
        let selected =
            (app.pane == PaneFocus::Context || app.network_detail) && index == app.net_selected;
        let style = if selected {
            theme.selected_style()
        } else {
            Style::new()
        };
        let duration = util::human_duration(record.duration(now) as u64, lang);
        let mut cells = vec![
            Cell::from(timefmt::format_clock(record.last_seen)),
            Cell::from(record.app.clone()),
            Cell::from(record.pid.to_string()),
        ];
        if !compact {
            cells.push(Cell::from(record.process.clone()));
        }
        cells.push(Cell::from(record.local_port.to_string()));
        cells.push(Cell::from(remote_endpoint(record)));
        cells.push(Cell::from(util::human_rate(record.send_rate)));
        cells.push(Cell::from(util::human_rate(record.recv_rate)));
        cells.push(Cell::from(duration));
        if !compact {
            cells.push(Cell::from(record.protocol.clone()));
            cells.push(Cell::from(Span::styled(
                state_label(record, lang),
                if record.active {
                    theme.ok_style()
                } else {
                    theme.muted_style()
                },
            )));
        }
        rows.push(Row::new(cells).style(style));
    }
    let widths = if compact {
        vec![
            Constraint::Length(8),
            Constraint::Min(12),
            Constraint::Length(7),
            Constraint::Length(8),
            Constraint::Min(20),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(8),
        ]
    } else {
        vec![
            Constraint::Length(8),
            Constraint::Min(13),
            Constraint::Length(7),
            Constraint::Min(13),
            Constraint::Length(8),
            Constraint::Min(22),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(5),
            Constraint::Length(6),
        ]
    };
    let headers = if compact {
        vec![
            tr(lang, "时间", "TIME"),
            tr(lang, "应用", "APP"),
            "PID",
            tr(lang, "本地端口", "LPORT"),
            tr(lang, "远端 IP:端口", "REMOTE"),
            tr(lang, "上行/s", "UP/s"),
            tr(lang, "下行/s", "DOWN/s"),
            tr(lang, "持续", "AGE"),
        ]
    } else {
        vec![
            tr(lang, "时间", "TIME"),
            tr(lang, "应用", "APP"),
            "PID",
            tr(lang, "进程", "PROCESS"),
            tr(lang, "本地端口", "LPORT"),
            tr(lang, "远端 IP:端口", "REMOTE"),
            tr(lang, "上行/s", "UP/s"),
            tr(lang, "下行/s", "DOWN/s"),
            tr(lang, "持续", "AGE"),
            tr(lang, "协议", "PROTO"),
            tr(lang, "状态", "STATE"),
        ]
    };
    let table = Table::new(rows, widths)
        .header(header_row(headers, &theme))
        .column_spacing(1)
        .block(panel(
            pane_title(
                app,
                PaneFocus::Context,
                format!(
                    "{} · {}{} · {} {} · {}: {} {}",
                    if app.watched_pid.is_none() {
                        tr(lang, "全系统网络活动", "system network activity")
                    } else {
                        tr(lang, "网络活动", "network activity")
                    },
                    app.net_view.len(),
                    if app.net_filter.is_empty() {
                        String::new()
                    } else {
                        format!(" / {total} · /{}", app.net_filter)
                    },
                    app.net_view.iter().filter(|record| record.active).count(),
                    tr(lang, "活动", "active"),
                    tr(lang, "排序", "sort"),
                    app.net_sort.label(lang),
                    if app.net_sort_desc { "↓" } else { "↑" }
                ),
            ),
            &theme,
        ));
    frame.render_widget(table, area);
    if app.net_view.is_empty() {
        let message = if total == 0 {
            tr(
                lang,
                "正在采样网络连接；需要 ss；无 sudo 时仅显示当前用户，x 菜单可获取 sudo 权限",
                "Sampling connections; needs ss; without sudo only your processes show; use x for sudo",
            )
        } else {
            tr(lang, "没有匹配的网络活动", "no matching network activity")
        };
        frame.render_widget(
            Paragraph::new(Span::styled(message, theme.muted_style())),
            Rect::new(
                area.x + 2,
                area.y + 3,
                area.width.saturating_sub(4),
                area.height.saturating_sub(4),
            ),
        );
    }
}

pub fn draw_detail(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let block = panel(
        pane_title(
            app,
            PaneFocus::Detail,
            tr(lang, "网络活动详情", "Network activity details"),
        ),
        &theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(record) = app.selected_net_record() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "未选择网络活动", "no network activity selected"),
                theme.muted_style(),
            )),
            inner,
        );
        return;
    };
    let now = timefmt::now();
    let mut lines = detail_action_lines(app, lang, &theme);
    lines.push(Line::from(Span::styled(
        format!("{} · PID {}", record.app, record.pid),
        theme.accent_style(),
    )));
    lines.push(Line::from(""));
    lines.push(field(tr(lang, "应用", "App"), record.app.clone(), &theme));
    lines.push(field("PID", record.pid.to_string(), &theme));
    lines.push(field(
        tr(lang, "进程", "Process"),
        record.process.clone(),
        &theme,
    ));
    lines.push(field(
        tr(lang, "协议", "Protocol"),
        record.protocol.clone(),
        &theme,
    ));
    lines.push(field(
        tr(lang, "状态", "State"),
        format!("{} ({})", state_label(record, lang), record.state),
        &theme,
    ));
    lines.push(field(
        tr(lang, "本地地址", "Local"),
        local_endpoint(record),
        &theme,
    ));
    lines.push(field(
        tr(lang, "远端 IP", "Remote IP"),
        record.remote.clone(),
        &theme,
    ));
    lines.push(field(
        tr(lang, "远端端口", "Remote port"),
        record.remote_port.to_string(),
        &theme,
    ));
    lines.push(field(
        tr(lang, "上行速度", "Upload"),
        util::human_rate(record.send_rate),
        &theme,
    ));
    lines.push(field(
        tr(lang, "下行速度", "Download"),
        util::human_rate(record.recv_rate),
        &theme,
    ));
    lines.push(field(
        tr(lang, "累计上行", "Sent"),
        format!(
            "{} ({} B)",
            util::human_bytes(record.bytes_sent),
            record.bytes_sent
        ),
        &theme,
    ));
    lines.push(field(
        tr(lang, "累计下行", "Received"),
        format!(
            "{} ({} B)",
            util::human_bytes(record.bytes_received),
            record.bytes_received
        ),
        &theme,
    ));
    lines.push(field(
        tr(lang, "首次出现", "First seen"),
        timefmt::format_ts(record.first_seen),
        &theme,
    ));
    lines.push(field(
        tr(lang, "最后活动", "Last seen"),
        timefmt::format_ts(record.last_seen),
        &theme,
    ));
    lines.push(field(
        tr(lang, "持续时间", "Duration"),
        util::human_duration(record.duration(now) as u64, lang),
        &theme,
    ));
    let history: Vec<&NetActivityRecord> = app
        .net_records
        .iter()
        .filter(|item| item.pid == record.pid)
        .take(40)
        .collect();
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!(
            "{} (PID {}, {})",
            tr(lang, "进程网络历史", "Process network history"),
            record.pid,
            history.len()
        ),
        theme.title_style(),
    )));
    for item in history {
        lines.push(Line::from(Span::styled(
            format!(
                "{}  {}  {}  ↑{} ↓{}  {}  {}",
                timefmt::format_clock(item.last_seen),
                remote_endpoint(item),
                item.protocol,
                util::human_rate(item.send_rate),
                util::human_rate(item.recv_rate),
                util::human_duration(item.duration(now) as u64, lang),
                state_label(item, lang),
            ),
            if item.key() == record.key() {
                theme.selected_style()
            } else {
                theme.muted_style()
            },
        )));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((app.detail_scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

fn field(label: &str, value: impl Into<String>, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label}: "), theme.muted_style()),
        Span::styled(value.into(), theme.text_style()),
    ])
}
