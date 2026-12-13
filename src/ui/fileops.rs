//! Full-screen watched-file operation details.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table};

use crate::app::App;
use crate::fileops::FileOpsState;
use crate::files::ContentLineKind;
use crate::i18n::tr;
use crate::{timefmt, util};

use super::theme::Theme;
use super::{header_row, panel, wrap_hint_text};

pub fn draw(frame: &mut Frame, app: &App) {
    let Some(state) = app.fileops.as_ref() else {
        return;
    };
    let Some(activity) = app.watch_activity.as_ref() else {
        return;
    };
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let area = frame.area();
    let hint_text = tr(
        lang,
        "↑↓ 选择 · PgUp/PgDn 内容 · Enter 内容差异 · s 保存 · S 另存 · O 新窗口 · R 刷新 · Esc 关闭",
        "↑↓ select · PgUp/PgDn content · Enter content diff · s save · S save as · O new window · R refresh · Esc close",
    );
    let hint_lines = wrap_hint_text(area.width.saturating_sub(2) as usize, hint_text);
    let footer_height = (hint_lines.len() as u16 + 1).min(4).max(2);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Percentage(38),
        Constraint::Length(5),
        Constraint::Min(5),
        Constraint::Length(footer_height),
    ])
    .split(area);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" rtop file operations ", theme.accent_style()),
            Span::styled(
                format!(
                    "PID {} · {} · {} {}",
                    activity.target_pid,
                    activity.target_name,
                    state.entries.len(),
                    tr(lang, "个路径", "paths")
                ),
                theme.text_style(),
            ),
        ])),
        rows[0],
    );

    let visible_height = rows[1].height.saturating_sub(3).max(1) as usize;
    let start = state
        .selected
        .saturating_sub(visible_height.saturating_sub(1))
        .min(state.entries.len().saturating_sub(1));
    let end = (start + visible_height).min(state.entries.len());
    let table = Table::new(
        state
            .entries
            .iter()
            .enumerate()
            .skip(start)
            .take(end - start)
            .map(|(index, entry)| {
                let selected = index == state.selected;
                let style = if selected {
                    theme.selected_style()
                } else {
                    Style::new()
                };
                let meta = entry.meta.as_ref();
                Row::new(vec![
                    Cell::from(timefmt::format_clock(entry.at)),
                    Cell::from(entry.operation(lang)),
                    Cell::from(util::truncate_width(
                        entry.path.display().to_string(),
                        rows[1].width.saturating_sub(42) as usize,
                    )),
                    Cell::from(
                        meta.map(|meta| util::human_bytes(meta.size))
                            .unwrap_or_else(|| "—".into()),
                    ),
                    Cell::from(
                        meta.map(|meta| meta.mode_string())
                            .unwrap_or_else(|| "—".into()),
                    ),
                ])
                .style(style)
            }),
        [
            Constraint::Length(8),
            Constraint::Length(9),
            Constraint::Min(20),
            Constraint::Length(10),
            Constraint::Length(7),
        ],
    )
    .header(header_row(
        vec![
            tr(lang, "时间", "TIME"),
            tr(lang, "操作", "OP"),
            tr(lang, "路径", "PATH"),
            tr(lang, "大小", "SIZE"),
            tr(lang, "权限", "MODE"),
        ],
        &theme,
    ))
    .column_spacing(1)
    .block(panel(
        tr(lang, "监视文件操作", "watched file operations"),
        &theme,
    ));
    frame.render_widget(table, rows[1]);

    draw_metadata(frame, rows[2], state, app, &theme);
    draw_content(frame, rows[3], state, &theme, lang);
    frame.render_widget(
        Paragraph::new(
            hint_lines
                .iter()
                .map(|line| Line::from(Span::styled(line.clone(), theme.info_style())))
                .collect::<Vec<_>>(),
        ),
        rows[4],
    );
}

fn draw_metadata(frame: &mut Frame, area: Rect, state: &FileOpsState, app: &App, theme: &Theme) {
    let lang = app.lang;
    let block = panel(tr(lang, "文件信息", "file information"), theme);
    let mut lines = Vec::new();
    let Some(entry) = state.selected_entry() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "没有文件操作记录", "no file operations"),
                theme.muted_style(),
            ))
            .block(block),
            area,
        );
        return;
    };
    lines.push(Line::from(Span::styled(
        util::truncate_width(
            entry.path.display().to_string(),
            area.width.saturating_sub(4) as usize,
        ),
        theme.text_style(),
    )));
    if let Some(meta) = &entry.meta {
        lines.push(Line::from(Span::styled(
            format!(
                "{} {} · {} {}:{} · {} {}",
                tr(lang, "权限", "mode"),
                meta.mode_string(),
                tr(lang, "用户组", "user/group"),
                meta.user,
                meta.group,
                tr(lang, "大小", "size"),
                util::human_bytes(meta.size)
            ),
            theme.muted_style(),
        )));
        lines.push(Line::from(Span::styled(
            format!(
                "{} · {} {} · {} {}",
                meta.attributes(),
                tr(lang, "修改", "modified"),
                timefmt::format_ts(meta.modified),
                tr(lang, "访问", "accessed"),
                timefmt::format_ts(meta.accessed)
            ),
            theme.muted_style(),
        )));
    } else {
        lines.push(Line::from(Span::styled(
            tr(lang, "路径已不存在", "path no longer exists"),
            theme.warn_style(),
        )));
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_content(
    frame: &mut Frame,
    area: Rect,
    state: &FileOpsState,
    theme: &Theme,
    lang: crate::i18n::Lang,
) {
    let Some(content) = state.content.as_ref() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Enter 查看内容差异；无基线时显示当前内容",
                theme.muted_style(),
            ))
            .block(panel(tr(lang, "内容差异", "content diff"), theme)),
            area,
        );
        return;
    };
    let mut lines = Vec::new();
    for line in &content.lines {
        let (prefix, color) = match line.kind {
            ContentLineKind::Context => ("  ", theme.text_style()),
            ContentLineKind::Added => ("+ ", theme.ok_style()),
            ContentLineKind::Removed => ("- ", theme.error_style()),
            ContentLineKind::Notice => ("! ", theme.warn_style()),
        };
        lines.push(Line::from(vec![
            Span::styled(prefix, color),
            Span::styled(
                util::truncate_width(&line.text, area.width.saturating_sub(4) as usize),
                color,
            ),
        ]));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((state.content_scroll.min(u16::MAX as usize) as u16, 0))
            .block(panel(tr(lang, "内容差异", "content diff"), theme)),
        area,
    );
}
