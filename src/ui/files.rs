//! Full-screen file browser and directory comparison workspace.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table};

use crate::app::App;
use crate::files::{ChangeKind, ContentLineKind, FileBrowser, FilePage};
use crate::i18n::tr;
use crate::util;

use super::theme::Theme;
use super::{header_row, panel};

pub fn draw(frame: &mut Frame, app: &App) {
    let Some(browser) = app.files.as_ref() else {
        return;
    };
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let area = frame.area();
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(2),
    ])
    .split(area);

    let mut header = vec![
        Span::styled(" rtop files ", theme.accent_style()),
        Span::styled(
            util::truncate_width(browser.cwd.display().to_string(), 70),
            theme.text_style(),
        ),
        Span::styled("  ·  ", theme.muted_style()),
    ];
    let tabs = [
        (FilePage::Browse, tr(lang, "1 文件", "1 files")),
        (FilePage::Diff, tr(lang, "2 对照", "2 compare")),
    ];
    for (index, (page, label)) in tabs.iter().enumerate() {
        if index > 0 {
            header.push(Span::styled(" │ ", theme.muted_style()));
        }
        let active_page = if browser.page == FilePage::Content {
            FilePage::Diff
        } else {
            browser.page
        };
        let style = if active_page == *page {
            theme.accent_style()
        } else {
            theme.muted_style()
        };
        header.push(Span::styled(format!(" {label} "), style));
    }
    if browser.is_scoped() {
        header.push(Span::styled(
            "  🔒 范围受限  ".to_string(),
            theme.warn_style(),
        ));
    }
    if browser.root_mode {
        header.push(Span::styled(
            "  ROOT  ".to_string(),
            Style::new().fg(theme.error).add_modifier(Modifier::BOLD),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(header)), rows[0]);

    match browser.page {
        FilePage::Browse => draw_browse(frame, rows[1], browser, app, &theme),
        FilePage::Diff => draw_diff(frame, rows[1], browser, app, &theme),
        FilePage::Content => draw_content(frame, rows[1], browser, app, &theme),
    }

    let mut footer = Vec::new();
    if let Some(text) = browser.prompt_text() {
        footer.push(Line::from(Span::styled(
            format!(" {text}▌  Enter 确认 · Esc 取消"),
            theme.warn_style(),
        )));
    } else if let Some(text) = browser.confirm_text() {
        footer.push(Line::from(Span::styled(
            format!(" {text}"),
            theme.error_style(),
        )));
    } else if !browser.status.is_empty() {
        footer.push(Line::from(Span::styled(
            format!(" {}", browser.status),
            theme.muted_style(),
        )));
    }
    let hints = match browser.page {
        FilePage::Browse => tr(
            lang,
            "Enter 打开 · n 文件 · N 目录 · r 重命名 · d 删除 · c 权限 · e 编辑 · / 过滤 · F 查找 · a 对照选中 · S root · Tab 对照 · Esc 关闭",
            "Enter open · n file · N dir · r rename · d delete · c mode · e edit · / filter · F find · a compare selected · S root · Tab compare · Esc close",
        ),
        FilePage::Diff => tr(
            lang,
            "Enter 查看内容差异 · s 停止/继续 · a 添加当前目录 · c 重置基线 · m 上限 · t 时长 · r 刷新 · Tab 文件",
            "Enter content diff · s stop/resume · a add cwd · c reset baseline · m limit · t duration · r refresh · Tab files",
        ),
        FilePage::Content => tr(
            lang,
            "↑↓ 滚动 · PgUp/PgDn 翻页 · Esc/Tab 返回对照 · q 关闭文件浏览器",
            "↑↓ scroll · PgUp/PgDn page · Esc/Tab back · q close file browser",
        ),
    };
    footer.push(Line::from(Span::styled(
        format!(" {hints}"),
        theme.info_style(),
    )));
    frame.render_widget(Paragraph::new(footer), rows[2]);
}

fn draw_browse(frame: &mut Frame, area: Rect, browser: &FileBrowser, app: &App, theme: &Theme) {
    let lang = app.lang;
    let entries = browser.visible();
    // Block borders (2) + table header (1). Keep the selected row inside the
    // viewport instead of rendering every row and clipping below the fold.
    let visible_height = area.height.saturating_sub(3).max(1) as usize;
    let (start, end) = browse_window(entries.len(), browser.selected, visible_height);
    let mut rows = Vec::new();
    for (index, entry) in entries.iter().enumerate().skip(start).take(end - start) {
        let selected = index == browser.selected;
        let style = if selected {
            theme.selected_style()
        } else {
            Style::new()
        };
        let kind = if entry.is_symlink {
            tr(lang, "链接", "link")
        } else if entry.is_dir {
            tr(lang, "目录", "dir")
        } else {
            tr(lang, "文件", "file")
        };
        let modified = entry
            .modified
            .map(|seconds| {
                let now = crate::timefmt::now();
                util::human_duration((now - seconds as i64).max(0) as u64, lang)
            })
            .unwrap_or_else(|| "—".into());
        let label = if browser.search_results_active() {
            entry.path.display().to_string()
        } else {
            entry.name.clone()
        };
        rows.push(
            Row::new(vec![
                Cell::from(format!(
                    "{}{}",
                    if entry.is_dir { "▸ " } else { "  " },
                    util::truncate_width(&label, 48)
                )),
                Cell::from(kind),
                Cell::from(format!(
                    "{}{}",
                    if entry.size_approximate { "≥" } else { "" },
                    util::human_bytes(entry.size)
                )),
                Cell::from(format!("{:04o}", entry.mode)),
                Cell::from(modified),
            ])
            .style(style),
        );
    }
    let header = header_row(
        vec![
            tr(lang, "名称", "NAME"),
            tr(lang, "类型", "TYPE"),
            tr(lang, "大小", "SIZE"),
            tr(lang, "权限", "MODE"),
            tr(lang, "修改", "MODIFIED"),
        ],
        theme,
    );
    let widths = [
        Constraint::Min(28),
        Constraint::Length(7),
        Constraint::Length(10),
        Constraint::Length(6),
        Constraint::Length(12),
    ];
    let title = if browser.search_results_active() {
        format!(
            "{} · {} · {}",
            tr(lang, "查找结果", "search results"),
            entries.len(),
            util::truncate_width(&browser.filter, 30)
        )
    } else {
        format!(
            "{} · {} · {}",
            tr(lang, "目录", "directory"),
            entries.len(),
            if browser.show_hidden {
                tr(lang, "含隐藏", "hidden shown")
            } else {
                tr(lang, "隐藏已略", "hidden skipped")
            }
        )
    };
    let table = Table::new(rows, widths)
        .header(header)
        .column_spacing(1)
        .block(panel(title, theme));
    frame.render_widget(table, area);
}

fn browse_window(len: usize, selected: usize, height: usize) -> (usize, usize) {
    let height = height.max(1);
    let start = selected
        .saturating_sub(height.saturating_sub(1))
        .min(len.saturating_sub(1));
    let end = (start + height).min(len);
    (start, end)
}

fn draw_content(frame: &mut Frame, area: Rect, browser: &FileBrowser, app: &App, theme: &Theme) {
    let lang = app.lang;
    let Some(content) = browser.content.as_ref() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "没有选中的内容差异", "No content diff selected"),
                theme.muted_style(),
            )),
            area,
        );
        return;
    };
    let title = format!(
        "{} · {}",
        tr(lang, "内容差异", "Content diff"),
        util::truncate_width(content.path.display().to_string(), 90)
    );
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
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            tr(lang, "内容为空", "empty content"),
            theme.muted_style(),
        )));
    }
    let block = panel(title, theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(
        Paragraph::new(lines).scroll((browser.content_scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

fn draw_diff(frame: &mut Frame, area: Rect, browser: &FileBrowser, app: &App, theme: &Theme) {
    let lang = app.lang;
    let Some(diff) = browser.diff.as_ref() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(
                    lang,
                    "尚未启动文件对照：按 Tab 或 a 以当前目录为对照点",
                    "No comparison yet: press Tab or a to baseline the current directory",
                ),
                theme.muted_style(),
            )),
            area,
        );
        return;
    };
    let state = if diff.running {
        tr(lang, "记录中", "recording")
    } else {
        tr(lang, "已停止", "stopped")
    };
    let roots = diff
        .roots
        .iter()
        .map(|root| root.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let mut rules = Vec::new();
    if let Some(max) = diff.max_changes {
        rules.push(format!("{} {max}", tr(lang, "变化上限", "max changes")));
    }
    if let Some(secs) = diff.max_secs {
        rules.push(format!("{} {secs}s", tr(lang, "时长", "duration")));
    }
    let rule_text = if rules.is_empty() {
        tr(lang, "无自动停止规则", "no auto-stop rule").to_string()
    } else {
        rules.join(" · ")
    };
    let summary = format!(
        "{}: {state} · {} {} · {} {} · {rule_text}{}",
        tr(lang, "状态", "state"),
        tr(lang, "变化", "changes"),
        diff.changes.len(),
        tr(lang, "对照点", "roots"),
        diff.roots.len(),
        if diff.truncated {
            tr(lang, " · 扫描已截断", " · scan truncated")
        } else {
            ""
        }
    );
    let title = format!(
        "{} · {}",
        tr(lang, "文件对照", "Directory comparison"),
        util::truncate_width(&roots, 54)
    );
    let mut rows = Vec::new();
    for (index, change) in diff.changes.iter().enumerate() {
        let selected = index == browser.selected;
        let style = if selected {
            theme.selected_style()
        } else {
            Style::new()
        };
        let color = match change.kind {
            ChangeKind::Added => theme.ok_style(),
            ChangeKind::Deleted => theme.error_style(),
            ChangeKind::Modified => theme.warn_style(),
        };
        let size = match (change.old_size, change.new_size) {
            (None, Some(new)) => format!("+{}", util::human_bytes(new)),
            (Some(old), None) => format!("-{}", util::human_bytes(old)),
            (Some(old), Some(new)) if old != new => {
                format!("{} → {}", util::human_bytes(old), util::human_bytes(new))
            }
            _ => "—".to_string(),
        };
        rows.push(
            Row::new(vec![
                Cell::from(Span::styled(change.kind.label(lang), color)),
                Cell::from(util::truncate_width(change.path.display().to_string(), 80)),
                Cell::from(size),
            ])
            .style(style),
        );
    }
    let header = header_row(
        vec![
            tr(lang, "变化", "CHANGE"),
            tr(lang, "路径", "PATH"),
            tr(lang, "大小", "SIZE"),
        ],
        theme,
    );
    let table = Table::new(
        rows,
        [
            Constraint::Length(8),
            Constraint::Min(40),
            Constraint::Length(18),
        ],
    )
    .header(header)
    .column_spacing(1)
    .block(panel(title, theme));
    let layout = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    frame.render_widget(
        Paragraph::new(Span::styled(
            util::truncate_width(&summary, area.width as usize),
            theme.muted_style(),
        )),
        layout[0],
    );
    frame.render_widget(table, layout[1]);
    if let Some(reason) = &diff.stopped_reason {
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!("{}: {reason}", tr(lang, "自动停止", "auto-stopped")),
                theme.warn_style(),
            )),
            Rect::new(
                area.x + 2,
                area.y + area.height.saturating_sub(1),
                area.width.saturating_sub(4),
                1,
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::browse_window;

    #[test]
    fn browse_window_scrolls_selected_row_into_view() {
        assert_eq!(browse_window(50, 0, 20), (0, 20));
        assert_eq!(browse_window(50, 19, 20), (0, 20));
        assert_eq!(browse_window(50, 20, 20), (1, 21));
        assert_eq!(browse_window(50, 49, 20), (30, 50));
        assert_eq!(browse_window(0, 0, 20), (0, 0));
    }
}
