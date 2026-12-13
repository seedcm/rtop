//! Best-effort process activity timeline.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table};

use crate::activity::{ActivityKind, ActivityMonitor};
use crate::app::App;
use crate::i18n::tr;
use crate::util;

use super::theme::Theme;
use super::{header_row, panel, wrap_hint_text};

pub fn draw(frame: &mut Frame, app: &App) {
    let Some(activity) = app.activity.as_ref() else {
        return;
    };
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let area = frame.area();
    let hint_text = tr(
        lang,
        "p 暂停/继续 · c 清空 · s 保存 · S 另存 · D 深度文件审计 · N 网络抓包 · E eBPF · ↑↓ 滚动 · r 采样 · Esc/A 关闭",
        "p pause/resume · c clear · s save · S save as · D deep file audit · N network capture · E eBPF · ↑↓ scroll · r sample · Esc/A close",
    );
    let hint_lines = wrap_hint_text(area.width.saturating_sub(2) as usize, hint_text);
    let footer_height = (hint_lines.len() as u16 + 1)
        .min(area.height.saturating_sub(6))
        .max(2);
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(4),
        Constraint::Length(footer_height),
    ])
    .split(area);
    let state = if activity.paused {
        tr(lang, "已暂停", "paused")
    } else {
        tr(lang, "采集中", "sampling")
    };
    let header = Line::from(vec![
        Span::styled(" rtop activity ", theme.accent_style()),
        Span::styled(
            format!("PID {} · {}", activity.target_pid, activity.target_name),
            theme.text_style(),
        ),
        Span::styled(format!("  ·  {state}  ·  "), theme.muted_style()),
        Span::styled(activity.summary(), theme.info_style()),
    ]);
    frame.render_widget(Paragraph::new(header), chunks[0]);

    let mut rows = Vec::new();
    let visible = chunks[1].height.saturating_sub(3) as usize;
    let start = app
        .activity_scroll
        .min(activity.events.len().saturating_sub(visible.max(1)));
    for event in activity.events.iter().skip(start).take(visible) {
        let color = match event.kind {
            ActivityKind::FileWrite => theme.warn_style(),
            ActivityKind::FileOpen | ActivityKind::FileClose => theme.info_style(),
            ActivityKind::FileRead => theme.accent_style(),
            ActivityKind::Network => theme.accent_style(),
            ActivityKind::ProcessStart => theme.ok_style(),
            ActivityKind::ProcessExit => theme.error_style(),
            ActivityKind::Service => theme.warn_style(),
            ActivityKind::Info => theme.muted_style(),
        };
        rows.push(Row::new(vec![
            Cell::from(crate::timefmt::format_clock(event.at)),
            Cell::from(Span::styled(event.kind.label(lang), color)),
            Cell::from(
                event
                    .pid
                    .map(|pid| pid.to_string())
                    .unwrap_or_else(|| "—".into()),
            ),
            Cell::from(util::truncate_width(&event.detail, 100)),
        ]));
    }
    let header = header_row(
        vec![
            tr(lang, "时间", "TIME"),
            tr(lang, "类型", "TYPE"),
            "PID",
            tr(lang, "详情", "DETAIL"),
        ],
        &theme,
    );
    let table = Table::new(
        rows,
        [
            Constraint::Length(8),
            Constraint::Length(11),
            Constraint::Length(8),
            Constraint::Min(40),
        ],
    )
    .header(header)
    .column_spacing(1)
    .block(panel(
        tr(
            lang,
            "活动记录 · 1 秒采样（尽力而为）",
            "Activity · 1s sampling (best effort)",
        ),
        &theme,
    ));
    frame.render_widget(table, chunks[1]);

    let mut footer: Vec<Line> = hint_lines
        .iter()
        .map(|line| Line::from(Span::styled(line.clone(), theme.info_style())))
        .collect();
    footer.push(Line::from(Span::styled(
        tr(
            lang,
            "局限：轮询只能看到采样时仍打开的文件；瞬时 open/read/write、完整 HTTPS URL 需深度审计。",
            "Limits: polling sees files open at sample time; transient open/read/write and full HTTPS URLs need deep audit.",
        ),
        theme.muted_style(),
    )));
    frame.render_widget(Paragraph::new(footer), chunks[2]);
}

/// Scroll viewport helper.
pub fn max_scroll(activity: &ActivityMonitor, height: usize) -> usize {
    activity.events.len().saturating_sub(height.max(1))
}
