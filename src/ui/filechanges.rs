//! Real-time global file changes shown in Disks when nothing is watched.

use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::text::Span;
use ratatui::widgets::{Cell, Paragraph, Row, Table};

use crate::app::{App, PaneFocus};
use crate::i18n::tr;
use crate::{timefmt, util};

use super::theme::Theme;
use super::{header_row, pane_title, panel};

fn window_start(selected: usize, len: usize, visible: usize) -> usize {
    if len == 0 || visible == 0 {
        return 0;
    }
    let max_start = len.saturating_sub(visible);
    selected.saturating_sub(visible / 2).min(max_start)
}

pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let visible = area.height.saturating_sub(3).max(1) as usize;
    let start = window_start(
        app.file_changes_selected,
        app.file_changes.events.len(),
        visible,
    );
    let mut rows = Vec::new();
    for (index, event) in app
        .file_changes
        .events
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
    {
        let color = match event.kind {
            crate::filemon::GlobalFileKind::Create => theme.ok_style(),
            crate::filemon::GlobalFileKind::Modify => theme.warn_style(),
            crate::filemon::GlobalFileKind::Read => theme.info_style(),
            crate::filemon::GlobalFileKind::Write => theme.accent_style(),
            crate::filemon::GlobalFileKind::Close => theme.muted_style(),
        };
        let style = if app.pane == PaneFocus::Context && index == app.file_changes_selected {
            theme.selected_style()
        } else {
            ratatui::style::Style::new()
        };
        rows.push(
            Row::new(vec![
                Cell::from(timefmt::format_clock(event.at)),
                Cell::from(Span::styled(event.kind.label(lang), color)),
                Cell::from(event.app.clone()),
                Cell::from(event.pid.to_string()),
                Cell::from(event.process.clone()),
                Cell::from(format!(
                    "{}{}",
                    if event.is_dir { "▸ " } else { "" },
                    util::truncate_width(&event.name, 24)
                )),
                Cell::from(util::human_bytes(event.size)),
                Cell::from(event.path.clone()),
            ])
            .style(style),
        );
    }
    let table = Table::new(
        rows,
        [
            Constraint::Length(8),
            Constraint::Length(7),
            Constraint::Length(14),
            Constraint::Length(7),
            Constraint::Length(14),
            Constraint::Length(18),
            Constraint::Length(9),
            Constraint::Min(14),
        ],
    )
    .header(header_row(
        vec![
            tr(lang, "时间", "TIME"),
            tr(lang, "操作", "OP"),
            tr(lang, "应用", "APP"),
            "PID",
            tr(lang, "进程", "PROCESS"),
            tr(lang, "文件/文件夹", "FILE"),
            tr(lang, "大小", "SIZE"),
            tr(lang, "路径", "PATH"),
        ],
        &theme,
    ))
    .column_spacing(1)
    .block(panel(
        pane_title(
            app,
            PaneFocus::Context,
            format!(
                "{} · {} · {}",
                tr(lang, "实时文件变化", "live file changes"),
                app.file_changes.events.len(),
                tr(lang, "1 秒采样", "1s sampling")
            ),
        ),
        &theme,
    ));
    frame.render_widget(table, area);
    if app.file_changes.events.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(
                    lang,
                    "正在采样进程文件描述符；无监视进程时默认显示",
                    "Sampling process file descriptors; shown when no process is watched",
                ),
                theme.muted_style(),
            )),
            Rect::new(
                area.x + 2,
                area.y + 3,
                area.width.saturating_sub(4),
                area.height.saturating_sub(4),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::window_start;

    #[test]
    fn cursor_stays_centered_without_scrolling_at_edges() {
        assert_eq!(window_start(0, 100, 10), 0);
        assert_eq!(window_start(3, 100, 10), 0);
        assert_eq!(window_start(50, 100, 10), 45);
        assert_eq!(window_start(99, 100, 10), 90);
        assert_eq!(window_start(2, 5, 10), 0);
        assert_eq!(window_start(0, 0, 10), 0);
    }
}
