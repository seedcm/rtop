//! Unified privilege/dependency center.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table};

use crate::app::App;
use crate::i18n::tr;
use crate::privilege::PrivStatus;
use crate::util;

use super::theme::Theme;
use super::{header_row, panel};

pub fn draw(frame: &mut Frame, app: &App) {
    let Some(report) = app.privilege.as_ref() else {
        return;
    };
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let area = frame.area();
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(4),
        Constraint::Length(3),
    ])
    .split(area);
    let (ready, total) = report.ready_count();
    let header = Line::from(vec![
        Span::styled(" rtop privileges ", theme.accent_style()),
        Span::styled(
            format!(
                "{} {ready}/{total}  ·  sudo={}  polkit={}",
                tr(lang, "就绪", "ready"),
                if report.sudo { "yes" } else { "no" },
                if report.polkit { "yes" } else { "no" }
            ),
            theme.text_style(),
        ),
    ]);
    frame.render_widget(Paragraph::new(header), chunks[0]);

    let mut rows = Vec::new();
    for item in &report.items {
        let color = match item.status {
            PrivStatus::Ready => theme.ok_style(),
            PrivStatus::NeedsRoot => theme.warn_style(),
            PrivStatus::Missing => theme.error_style(),
            PrivStatus::Degraded => theme.info_style(),
        };
        rows.push(Row::new(vec![
            Cell::from(Span::styled(item.status.label(lang), color)),
            Cell::from(item.label.clone()),
            Cell::from(util::truncate_width(&item.detail, 70)),
            Cell::from(util::truncate_width(&item.action, 55)),
        ]));
    }
    let table = Table::new(
        rows,
        [
            Constraint::Length(9),
            Constraint::Length(22),
            Constraint::Min(30),
            Constraint::Min(25),
        ],
    )
    .header(header_row(
        vec![
            tr(lang, "状态", "STATUS"),
            tr(lang, "能力", "CAPABILITY"),
            tr(lang, "详情", "DETAIL"),
            tr(lang, "授权入口", "AUTH ENTRY"),
        ],
        &theme,
    ))
    .column_spacing(1)
    .block(panel(
        tr(lang, "权限与依赖中心", "Privilege and dependency center"),
        &theme,
    ));
    frame.render_widget(table, chunks[1]);

    let footer = vec![
        Line::from(Span::styled(
            tr(
                lang,
                "M 内存 helper setcap · S 打开 sudo 授权终端 · P polkit 信息 · I 安装命令 · R 刷新 · Esc/Y 关闭",
                "M memory helper setcap · S sudo terminal · P polkit info · I install commands · R refresh · Esc/Y close",
            ),
            theme.info_style(),
        )),
        Line::from(Span::styled(
            tr(
                lang,
                "所有需要 root 的操作都应从活动/D/N、磁盘/网络/文件菜单或这里打开授权终端；不会静默失败。",
                "Root operations should open an authorization terminal from activity/D/N, disk/network/file menus, or here; they do not fail silently.",
            ),
            theme.muted_style(),
        )),
    ];
    frame.render_widget(Paragraph::new(footer), chunks[2]);
}
