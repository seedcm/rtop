//! Cross-instance rtop manager overlay.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Clear, Paragraph, Row, Table};

use crate::app::App;
use crate::i18n::tr;
use crate::instances::{InstanceKind, InstanceState};
use crate::util;

use super::theme::Theme;
use super::{header_row, panel};

pub fn draw(frame: &mut Frame, app: &App) {
    let lang = app.lang;
    let theme = Theme::new(app.dark);
    let area = frame.area();
    let width = area
        .width
        .saturating_sub(4)
        .clamp(30, 140)
        .min(area.width.saturating_sub(2).max(1));
    let height = area
        .height
        .saturating_sub(4)
        .clamp(8, 36)
        .min(area.height.saturating_sub(2).max(1));
    let popup = Rect::new(
        area.x + (area.width.saturating_sub(width)) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, popup);
    let block = panel(
        format!(
            "{} · {} {}",
            tr(lang, "rtop 实例", "rtop instances"),
            app.instances.len(),
            tr(lang, "个", "total")
        ),
        &theme,
    );
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let rows = Layout::vertical([Constraint::Min(3), Constraint::Length(2)]).split(inner);
    let current_pid = std::process::id();
    let mut table_rows = Vec::new();
    for (index, record) in app.instances.iter().enumerate() {
        let selected = index == app.instance_selected;
        let current = record.pid == current_pid;
        let state = record.state();
        let state_style = match state {
            InstanceState::Running => theme.ok_style(),
            InstanceState::Paused => theme.warn_style(),
            InstanceState::Minimized => theme.info_style(),
        };
        let style = if selected {
            theme.selected_style()
        } else {
            Style::new()
        };
        table_rows.push(
            Row::new(vec![
                Cell::from(if current { "●" } else { " " }),
                Cell::from(record.pid.to_string()),
                Cell::from(record.kind.label(lang)),
                Cell::from(util::truncate_width(record.target_label(), 24)),
                Cell::from(Span::styled(state.label(lang), state_style)),
                Cell::from(util::human_duration(record.uptime_secs(), lang)),
                Cell::from(util::truncate_width(
                    if record.title.is_empty() {
                        record.target_title.as_str()
                    } else {
                        record.title.as_str()
                    },
                    34,
                )),
            ])
            .style(style),
        );
    }
    let header = header_row(
        vec![
            "",
            "PID",
            tr(lang, "类型", "KIND"),
            tr(lang, "目标进程", "TARGET"),
            tr(lang, "状态", "STATE"),
            tr(lang, "运行", "UPTIME"),
            tr(lang, "窗口/标题", "WINDOW / TITLE"),
        ],
        &theme,
    );
    let widths = [
        Constraint::Length(2),
        Constraint::Length(7),
        Constraint::Length(9),
        Constraint::Length(24),
        Constraint::Length(9),
        Constraint::Length(9),
        Constraint::Min(16),
    ];
    let table = Table::new(table_rows, widths)
        .header(header)
        .column_spacing(1)
        .block(panel(
            tr(
                lang,
                "当前系统所有 rtop 交互进程",
                "All interactive rtop processes",
            ),
            &theme,
        ));
    frame.render_widget(table, rows[0]);
    if app.instances.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "暂无其他 rtop 实例", "No rtop instances registered"),
                theme.muted_style(),
            )),
            Rect::new(
                rows[0].x + 2,
                rows[0].y + 3,
                rows[0].width.saturating_sub(4),
                1,
            ),
        );
    }
    let selected = app.instances.get(app.instance_selected);
    let mut lines = Vec::new();
    if let Some(record) = selected {
        let mut detail = vec![
            Span::styled(tr(lang, "选中：", "Selected: "), theme.muted_style()),
            Span::styled(
                format!(
                    "PID {} · {} · {}",
                    record.pid,
                    record.kind.label(lang),
                    record.state().label(lang)
                ),
                theme.text_style(),
            ),
        ];
        if record.pid == current_pid {
            detail.push(Span::styled(
                format!(" · {}", tr(lang, "当前实例", "current")),
                theme.accent_style(),
            ));
        }
        if let Some(target) = record.target_pid {
            detail.push(Span::styled(
                format!(" · {} {target}", tr(lang, "目标", "target")),
                theme.muted_style(),
            ));
        }
        lines.push(Line::from(detail));
    }
    lines.push(Line::from(Span::styled(
        tr(
            lang,
            "p 暂停/恢复 · m 最小化/恢复 · x 关闭（需确认）· r 刷新 · Esc 关闭管理",
            "p pause/resume · m minimize/restore · x close (confirm) · r refresh · Esc close",
        ),
        theme.info_style(),
    )));
    frame.render_widget(Paragraph::new(lines), rows[1]);
}

/// Kept close to the UI so callers can style kind/state consistently.
#[allow(dead_code)]
fn kind_style(kind: InstanceKind, theme: &Theme) -> Style {
    match kind {
        InstanceKind::Popup => theme.accent_style(),
        InstanceKind::Watch => theme.info_style(),
        InstanceKind::Tui => theme.text_style(),
    }
}
