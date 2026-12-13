//! Real-time global file changes shown in Disks when nothing is watched.

use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, Wrap};

use crate::app::{App, PaneFocus};
use crate::i18n::tr;
use crate::{timefmt, util};
use unicode_width::UnicodeWidthStr;

use super::theme::Theme;
use super::{detail_action_lines, header_row, pane_title, panel};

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
    let compact = app.file_change_detail || area.width < 110;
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
        let style = if (app.pane == PaneFocus::Context || app.file_change_detail)
            && index == app.file_changes_selected
        {
            theme.selected_style()
        } else {
            ratatui::style::Style::new()
        };
        let mut cells = vec![
            Cell::from(timefmt::format_clock(event.at)),
            Cell::from(Span::styled(event.kind.label(lang), color)),
        ];
        if !compact {
            cells.push(Cell::from(event.app.clone()));
            cells.push(Cell::from(event.pid.to_string()));
            cells.push(Cell::from(event.process.clone()));
        }
        cells.push(Cell::from(format!(
            "{}{}",
            if event.is_dir { "▸ " } else { "" },
            event.name
        )));
        if !compact {
            cells.push(Cell::from(util::human_bytes(event.size)));
        }
        cells.push(Cell::from(event.path.clone()));
        rows.push(Row::new(cells).style(style));
    }
    let natural_file = app
        .file_changes
        .events
        .iter()
        .map(|event| UnicodeWidthStr::width(event.name.as_str()) + if event.is_dir { 2 } else { 0 })
        .chain(std::iter::once(UnicodeWidthStr::width(tr(
            lang,
            "文件/文件夹",
            "FILE",
        ))))
        .max()
        .unwrap_or(12);
    let inner = area.width.saturating_sub(2) as usize;
    let (fixed, path_min) = if compact {
        (8 + 7 + 3, 4)
    } else {
        (8 + 7 + 14 + 7 + 14 + 9 + 7, 8)
    };
    let max_file = inner.saturating_sub(fixed + path_min).max(12);
    let file_width = natural_file.max(18).min(max_file) as u16;
    let path_width = inner.saturating_sub(fixed + file_width as usize).max(1) as u16;
    let widths = if compact {
        vec![
            Constraint::Length(8),
            Constraint::Length(7),
            Constraint::Length(file_width),
            Constraint::Length(path_width),
        ]
    } else {
        vec![
            Constraint::Length(8),
            Constraint::Length(7),
            Constraint::Length(14),
            Constraint::Length(7),
            Constraint::Length(14),
            Constraint::Length(file_width),
            Constraint::Length(9),
            Constraint::Length(path_width),
        ]
    };
    let headers = if compact {
        vec![
            tr(lang, "时间", "TIME"),
            tr(lang, "操作", "OP"),
            tr(lang, "文件/文件夹", "FILE"),
            tr(lang, "路径", "PATH"),
        ]
    } else {
        vec![
            tr(lang, "时间", "TIME"),
            tr(lang, "操作", "OP"),
            tr(lang, "应用", "APP"),
            "PID",
            tr(lang, "进程", "PROCESS"),
            tr(lang, "文件/文件夹", "FILE"),
            tr(lang, "大小", "SIZE"),
            tr(lang, "路径", "PATH"),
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

fn detail_field(label: &str, value: impl Into<String>, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label}: "), theme.muted_style()),
        Span::styled(value.into(), theme.text_style()),
    ])
}

pub fn draw_detail(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let block = panel(
        pane_title(
            app,
            PaneFocus::Detail,
            tr(lang, "文件变化详情", "File change details"),
        ),
        &theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(event) = app.selected_file_change() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "未选择文件变化", "no file change selected"),
                theme.muted_style(),
            )),
            inner,
        );
        return;
    };
    let mut lines = detail_action_lines(app, lang, &theme);
    lines.push(Line::from(Span::styled(
        event.name.clone(),
        theme.accent_style(),
    )));
    lines.push(Line::from(""));
    lines.push(detail_field(
        tr(lang, "时间", "Time"),
        format!("{}  ({})", timefmt::format_ts(event.at), event.at),
        &theme,
    ));
    lines.push(detail_field(
        tr(lang, "操作", "Operation"),
        event.kind.label(lang),
        &theme,
    ));
    lines.push(detail_field(
        tr(lang, "应用", "App"),
        event.app.clone(),
        &theme,
    ));
    lines.push(detail_field("PID", event.pid.to_string(), &theme));
    lines.push(detail_field(
        tr(lang, "进程", "Process"),
        event.process.clone(),
        &theme,
    ));
    lines.push(detail_field(
        tr(lang, "名称", "Name"),
        event.name.clone(),
        &theme,
    ));
    lines.push(detail_field(
        tr(lang, "类型", "Kind"),
        if event.is_dir {
            tr(lang, "目录", "directory")
        } else {
            tr(lang, "文件", "file")
        },
        &theme,
    ));
    lines.push(detail_field(
        tr(lang, "大小", "Size"),
        format!("{}  ({} B)", util::human_bytes(event.size), event.size),
        &theme,
    ));
    lines.push(detail_field(
        tr(lang, "路径", "Path"),
        event.path.clone(),
        &theme,
    ));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((app.detail_scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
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
