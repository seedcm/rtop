//! systemd service list, filtering and details.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, Wrap};

use crate::app::{App, PaneFocus};
use crate::i18n::tr;
use crate::model::ServiceInfo;
use crate::util;

use super::theme::Theme;
use super::{detail_action_lines, header_row, pane_title, panel, visible_window};

pub fn draw(frame: &mut Frame, area: Rect, app: &mut App) {
    let detail = app.detail && area.width >= 100;
    let areas = if detail {
        let columns = Layout::horizontal([Constraint::Min(64), Constraint::Length(36)]).split(area);
        (columns[0], Some(columns[1]))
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
    let rows_area = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    let active = app
        .service_view
        .iter()
        .filter(|service| service.is_active())
        .count();
    let failed = app
        .service_view
        .iter()
        .filter(|service| service.is_failed())
        .count();
    let filter = if app.service_filter.is_empty() {
        tr(lang, "无", "none").to_string()
    } else {
        app.service_filter.clone()
    };
    let lock = app
        .locked_label()
        .map(|label| format!("🔒 {}  ·  ", util::truncate_width(&label, 34)))
        .unwrap_or_default();
    let total = if app.is_locked() {
        app.service_view.len()
    } else {
        app.snapshot.services.len()
    };
    let summary = format!(
        "{lock}{} {}  ·  {} {}  ·  {} {}  ·  {} {}  ·  {} {}/{}  ·  {}",
        tr(lang, "服务", "services"),
        total,
        tr(lang, "活跃", "active"),
        active,
        tr(lang, "失败", "failed"),
        failed,
        tr(lang, "筛选", "filter"),
        util::truncate_width(&filter, 16),
        tr(lang, "显示", "showing"),
        app.service_view.len(),
        total,
        tr(lang, "x 启停/自启 · / 搜索", "x actions · / search")
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            util::truncate_width(&summary, area.width as usize),
            theme.muted_style(),
        )),
        rows_area[0],
    );

    let table_area = rows_area[1];
    let visible_height = table_area.height.saturating_sub(3) as usize;
    app.list_height = visible_height.max(1);
    let (start, end) = visible_window(
        app.service_view.len(),
        app.selected,
        visible_height.max(1),
        &mut app.scroll,
    );
    let mut rows = Vec::new();
    for (index, service) in app.service_view[start..end].iter().enumerate() {
        let selected = start + index == app.selected;
        rows.push(service_row(service, selected, lang, &theme));
    }
    let widths = [
        Constraint::Min(22),
        Constraint::Length(7),
        Constraint::Length(10),
        Constraint::Length(11),
        Constraint::Length(10),
        Constraint::Min(12),
    ];
    let header = header_row(
        vec![
            tr(lang, "服务", "Unit"),
            tr(lang, "作用域", "Scope"),
            tr(lang, "状态", "Active"),
            tr(lang, "子状态", "Sub"),
            tr(lang, "自启", "Enabled"),
            tr(lang, "描述", "Description"),
        ],
        &theme,
    );
    let table = Table::new(rows, widths)
        .header(header)
        .block(panel(
            format!(
                "{} · {}{}",
                tr(lang, "服务", "Services"),
                app.service_view.len(),
                app.locked_label()
                    .map(|label| format!(" · 🔒 {}", util::truncate_width(&label, 30)))
                    .unwrap_or_default()
            ),
            &theme,
        ))
        .column_spacing(1);
    frame.render_widget(table, table_area);
    app.hit.rows = Some(Rect::new(
        table_area.x + 1,
        table_area.y + 2,
        table_area.width.saturating_sub(2),
        visible_height as u16,
    ));
    app.hit.row_offset = start;
    app.hit.row_count = end.saturating_sub(start);

    if app.service_view.is_empty() {
        let message = if app.is_locked() {
            tr(
                lang,
                "锁定进程未归属可识别的 systemd 服务",
                "The locked process does not belong to an identifiable systemd service",
            )
        } else if app.service_filter.is_empty() {
            if app.snapshot.capabilities.services {
                tr(
                    lang,
                    "没有 systemd 服务数据（可能未运行 systemd）",
                    "No systemd services (systemd may not be running)",
                )
            } else {
                tr(
                    lang,
                    "当前平台暂不支持服务列表",
                    "Service management is not supported on this platform yet",
                )
            }
        } else {
            tr(lang, "没有匹配的服务", "No matching services")
        };
        frame.render_widget(
            Paragraph::new(Span::styled(message, theme.muted_style())),
            Rect::new(
                table_area.x + 2,
                table_area.y + 3,
                table_area.width.saturating_sub(4),
                1,
            ),
        );
    }
}

fn service_row(
    service: &ServiceInfo,
    selected: bool,
    lang: crate::i18n::Lang,
    theme: &Theme,
) -> Row<'static> {
    Row::new(vec![
        Cell::from(util::truncate_width(&service.name, 32)),
        Cell::from(service.scope.label(lang)),
        Cell::from(Span::styled(
            service.active_state.clone(),
            Style::new().fg(theme.status_color(&service.active_state)),
        )),
        Cell::from(service.sub_state.clone()),
        Cell::from(service.enabled_label().to_string()),
        Cell::from(service.description.clone()),
    ])
    .style(if selected {
        theme.selected_style()
    } else {
        Style::new()
    })
}

fn draw_detail(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let block = panel(
        pane_title(
            app,
            PaneFocus::Detail,
            tr(lang, "服务详情", "Service details"),
        ),
        &theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(service) = app.selected_service() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "未选择服务", "no service selected"),
                theme.muted_style(),
            )),
            inner,
        );
        return;
    };
    let _width = inner.width.saturating_sub(2) as usize;
    let mut lines = vec![
        Line::from(Span::styled(
            service.name.clone(),
            theme.text_style().add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            service.description.clone(),
            theme.muted_style(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                format!("{}: ", tr(lang, "作用域", "scope")),
                theme.muted_style(),
            ),
            Span::styled(service.scope.label(lang), theme.text_style()),
        ]),
        Line::from(vec![
            Span::styled("LOAD: ", theme.muted_style()),
            Span::styled(service.load_state.clone(), theme.text_style()),
        ]),
        Line::from(vec![
            Span::styled("ACTIVE: ", theme.muted_style()),
            Span::styled(
                service.active_state.clone(),
                Style::new().fg(theme.status_color(&service.active_state)),
            ),
        ]),
        Line::from(vec![
            Span::styled("SUB: ", theme.muted_style()),
            Span::styled(service.sub_state.clone(), theme.text_style()),
        ]),
        Line::from(vec![
            Span::styled(
                format!("{}: ", tr(lang, "开机自启", "enabled")),
                theme.muted_style(),
            ),
            Span::styled(service.enabled_label().to_string(), theme.text_style()),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            tr(lang, "可用操作", "Available actions"),
            theme.title_style(),
        )),
    ];
    for action in crate::actions::ServiceAction::ALL {
        lines.push(Line::from(vec![
            Span::styled(format!("  {:<8}", action.verb(lang)), theme.accent_style()),
            Span::styled(action.description(lang), theme.muted_style()),
        ]));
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
