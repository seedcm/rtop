//! Disks, network interfaces and hardware sensors.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table};

use crate::app::App;
use crate::i18n::tr;
use crate::model::{DiskInfo, NetInfo, SensorKind};
use crate::util;

use super::theme::Theme;
use super::{bar_spans, header_row, panel, visible_window};

pub fn draw_disks(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let rows_area = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    let disks: Vec<crate::model::DiskInfo> = app.visible_disks().into_iter().cloned().collect();
    let total_used: u64 = disks.iter().map(|disk| disk.used_bytes).sum();
    let total_size: u64 = disks.iter().map(|disk| disk.total_bytes).sum();
    let lock = app
        .locked_label()
        .map(|label| format!("🔒 {}  ·  ", util::truncate_width(&label, 34)))
        .unwrap_or_default();
    let summary = format!(
        "{lock}{} {} / {}  ·  {} {}  ·  {}",
        tr(lang, "已用", "used"),
        util::human_bytes(total_used),
        util::human_bytes(total_size),
        tr(lang, "挂载点", "mounts"),
        disks.len(),
        tr(
            lang,
            "↑↓ 选择 · ←→ 分区 · r 刷新",
            "↑↓ select · ←→ section · r refresh"
        )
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
        disks.len(),
        app.selected,
        visible_height.max(1),
        &mut app.scroll,
    );
    let mut rows = Vec::new();
    for (index, disk) in disks[start..end].iter().enumerate() {
        let selected = start + index == app.selected;
        rows.push(disk_row(disk, selected, &theme));
    }
    let widths = [
        Constraint::Min(12),
        Constraint::Min(10),
        Constraint::Length(9),
        Constraint::Length(9),
        Constraint::Length(9),
        Constraint::Length(15),
    ];
    let header = header_row(
        vec![
            tr(lang, "设备", "Device"),
            tr(lang, "挂载点", "Mount"),
            tr(lang, "文件系统", "FS"),
            tr(lang, "总量", "Size"),
            tr(lang, "已用", "Used"),
            tr(lang, "使用率", "Use%"),
        ],
        &theme,
    );
    let table = Table::new(rows, widths)
        .header(header)
        .block(panel(
            format!(
                "{} · {}{}",
                tr(lang, "磁盘", "Disks"),
                disks.len(),
                app.locked_label()
                    .map(|label| format!(" · 🔒 {}", util::truncate_width(&label, 32)))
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
    if disks.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                if app.is_locked() {
                    tr(
                        lang,
                        "锁定进程没有可识别的挂载磁盘",
                        "no mounted filesystem is associated with the locked process",
                    )
                } else {
                    tr(lang, "没有磁盘数据", "no disk data")
                },
                theme.muted_style(),
            )),
            Rect::new(
                table_area.x + 2,
                table_area.y + 3,
                table_area.width.saturating_sub(4),
                1,
            ),
        );
    }
}

fn disk_row(disk: &DiskInfo, selected: bool, theme: &Theme) -> Row<'static> {
    let mut gauge = bar_spans(disk.used_percent(), 8, theme);
    gauge.push(Span::styled(
        format!(" {:>5.1}%", disk.used_percent()),
        Style::new().fg(theme.level(disk.used_percent())),
    ));
    Row::new(vec![
        Cell::from(util::truncate_width(&disk.name, 24)),
        Cell::from(util::truncate_width(&disk.mount_point, 20)),
        Cell::from(disk.fs.clone()),
        Cell::from(util::human_bytes(disk.total_bytes)),
        Cell::from(util::human_bytes(disk.used_bytes)),
        Cell::from(Line::from(gauge)),
    ])
    .style(if selected {
        theme.selected_style()
    } else {
        Style::new()
    })
}

pub fn draw_network(frame: &mut Frame, area: Rect, app: &mut App) {
    if app.is_locked() {
        draw_locked_connections(frame, area, app);
        return;
    }
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let rows_area = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    let rx: f64 = app
        .snapshot
        .networks
        .iter()
        .map(|network| network.received_per_sec)
        .sum();
    let tx: f64 = app
        .snapshot
        .networks
        .iter()
        .map(|network| network.transmitted_per_sec)
        .sum();
    let lock = app
        .locked_label()
        .map(|label| format!("🔒 {}  ·  ", util::truncate_width(&label, 34)))
        .unwrap_or_default();
    let summary = format!(
        "{lock}↓ {}  ↑ {}  ·  {} {}  ·  {}",
        util::human_rate(rx),
        util::human_rate(tx),
        tr(lang, "接口", "interfaces"),
        app.snapshot.networks.len(),
        tr(
            lang,
            "↑↓ 选择 · r 刷新 · e 导出",
            "↑↓ select · r refresh · e export"
        )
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
        app.snapshot.networks.len(),
        app.selected,
        visible_height.max(1),
        &mut app.scroll,
    );
    let mut rows = Vec::new();
    for (index, network) in app.snapshot.networks[start..end].iter().enumerate() {
        let selected = start + index == app.selected;
        rows.push(network_row(network, selected, &theme));
    }
    let widths = [
        Constraint::Min(10),
        Constraint::Length(7),
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Length(17),
        Constraint::Min(14),
    ];
    let header = header_row(
        vec![
            tr(lang, "接口", "Interface"),
            tr(lang, "状态", "State"),
            "↓/s",
            "↑/s",
            "MAC",
            tr(lang, "地址", "Addresses"),
        ],
        &theme,
    );
    let table = Table::new(rows, widths)
        .header(header)
        .block(panel(
            format!(
                "{} · {}",
                tr(lang, "网络", "Network"),
                app.snapshot.networks.len()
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
    if app.snapshot.networks.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "没有网络接口数据", "no network data"),
                theme.muted_style(),
            )),
            Rect::new(
                table_area.x + 2,
                table_area.y + 3,
                table_area.width.saturating_sub(4),
                1,
            ),
        );
    }
}

fn draw_locked_connections(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let connections = app.connections.clone();
    let rows_area = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    let lock = app
        .locked_label()
        .map(|label| format!("🔒 {}  ·  ", util::truncate_width(&label, 34)))
        .unwrap_or_default();
    let summary = format!(
        "{lock}{} {}  ·  {}  ·  {}",
        tr(lang, "TCP/UDP 连接", "TCP/UDP sockets"),
        connections.len(),
        tr(
            lang,
            "仅该进程持有的 socket",
            "only sockets owned by this process"
        ),
        tr(
            lang,
            "↑↓ 选择 · ←→ 分区 · r 刷新",
            "↑↓ select · ←→ section · r refresh"
        )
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
        connections.len(),
        app.selected,
        visible_height.max(1),
        &mut app.scroll,
    );
    let mut rows = Vec::new();
    for (index, connection) in connections[start..end].iter().enumerate() {
        let selected = start + index == app.selected;
        rows.push(connection_row(connection, selected, &theme));
    }
    let widths = [
        Constraint::Length(6),
        Constraint::Min(20),
        Constraint::Min(20),
        Constraint::Length(13),
        Constraint::Length(9),
    ];
    let header = header_row(
        vec![
            "PROTO",
            tr(lang, "本地", "LOCAL"),
            tr(lang, "远端", "REMOTE"),
            tr(lang, "状态", "STATE"),
            "INODE",
        ],
        &theme,
    );
    let table = Table::new(rows, widths)
        .header(header)
        .block(panel(
            format!(
                "{} · {}{}",
                tr(lang, "锁定进程网络", "Locked process network"),
                connections.len(),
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
    if connections.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(
                    lang,
                    "该进程没有可识别的 TCP/UDP 连接（或权限不足）",
                    "No TCP/UDP sockets were found for this process (or permission was denied)",
                ),
                theme.muted_style(),
            )),
            Rect::new(
                table_area.x + 2,
                table_area.y + 3,
                table_area.width.saturating_sub(4),
                1,
            ),
        );
    }
}

fn connection_row(
    connection: &crate::model::ProcessConnection,
    selected: bool,
    theme: &Theme,
) -> Row<'static> {
    let style = if selected {
        theme.selected_style()
    } else {
        Style::new()
    };
    Row::new(vec![
        Cell::from(connection.protocol.clone()),
        Cell::from(util::truncate_width(&connection.local, 28)),
        Cell::from(util::truncate_width(&connection.remote, 28)),
        Cell::from(connection.state.clone()),
        Cell::from(connection.inode.to_string()),
    ])
    .style(style)
}

fn network_row(network: &NetInfo, selected: bool, theme: &Theme) -> Row<'static> {
    Row::new(vec![
        Cell::from(util::truncate_width(&network.name, 18)),
        Cell::from(Span::styled(
            network.state.clone(),
            Style::new().fg(theme.status_color(&network.state)),
        )),
        Cell::from(util::human_rate(network.received_per_sec)),
        Cell::from(util::human_rate(network.transmitted_per_sec)),
        Cell::from(network.mac.clone()),
        Cell::from(network.addresses.join(", ")),
    ])
    .style(if selected {
        theme.selected_style()
    } else {
        Style::new()
    })
}

pub fn draw_sensors(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let rows_area = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(area);
    let temperatures = app
        .snapshot
        .sensors
        .iter()
        .filter(|sensor| sensor.kind == SensorKind::Temperature)
        .count();
    let lock = app
        .locked_label()
        .map(|label| format!("🔒 {}  ·  ", util::truncate_width(&label, 30)))
        .unwrap_or_default();
    let summary = format!(
        "{lock}{} {}  ·  {} {}  ·  {}",
        tr(lang, "传感器", "sensors"),
        app.snapshot.sensors.len(),
        tr(lang, "温度", "temperatures"),
        temperatures,
        tr(
            lang,
            "↑↓ 选择 · r 刷新 · e 导出",
            "↑↓ select · r refresh · e export"
        )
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
        app.snapshot.sensors.len(),
        app.selected,
        visible_height.max(1),
        &mut app.scroll,
    );
    let mut rows = Vec::new();
    for (index, sensor) in app.snapshot.sensors[start..end].iter().enumerate() {
        let selected = start + index == app.selected;
        let value_color = if sensor.kind == SensorKind::Temperature {
            theme.temperature(sensor.value as f32)
        } else {
            theme.text
        };
        let limit = sensor
            .critical
            .or(sensor.max)
            .map(|limit| format!("{limit:.0} {}", sensor.unit))
            .unwrap_or_else(|| "—".into());
        let percent = sensor_percent(sensor.kind, sensor.value, sensor.max);
        let mut gauge = bar_spans(percent, 10, &theme);
        gauge.push(Span::styled(
            format!(" {:>5.1} {}", sensor.value, sensor.unit),
            Style::new().fg(value_color).add_modifier(Modifier::BOLD),
        ));
        rows.push(
            Row::new(vec![
                Cell::from(sensor.kind.label(lang)),
                Cell::from(util::truncate_width(&sensor.label, 28)),
                Cell::from(limit),
                Cell::from(Line::from(gauge)),
                Cell::from(util::truncate_width(&sensor.source, 20)),
            ])
            .style(if selected {
                theme.selected_style()
            } else {
                Style::new()
            }),
        );
    }
    let widths = [
        Constraint::Length(12),
        Constraint::Min(16),
        Constraint::Length(10),
        Constraint::Length(22),
        Constraint::Min(10),
    ];
    let header = header_row(
        vec![
            tr(lang, "类型", "Kind"),
            tr(lang, "名称", "Label"),
            tr(lang, "上限", "Limit"),
            tr(lang, "读数", "Value"),
            tr(lang, "来源", "Source"),
        ],
        &theme,
    );
    let table = Table::new(rows, widths)
        .header(header)
        .block(panel(
            format!(
                "{} · {}",
                tr(lang, "传感器", "Sensors"),
                app.snapshot.sensors.len()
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
    if app.snapshot.sensors.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(
                    lang,
                    "没有传感器数据（可能没有 hwmon 设备或缺少权限）",
                    "No sensor data (no hwmon devices or missing permissions)",
                ),
                theme.muted_style(),
            )),
            Rect::new(
                table_area.x + 2,
                table_area.y + 3,
                table_area.width.saturating_sub(4),
                1,
            ),
        );
    }
}

fn sensor_percent(kind: SensorKind, value: f64, max: Option<f64>) -> f32 {
    match kind {
        SensorKind::Temperature => (value as f32).clamp(0.0, 100.0),
        SensorKind::Battery => (value as f32).clamp(0.0, 100.0),
        _ => max
            .filter(|max| *max > 0.0)
            .map(|max| ((value / max) * 100.0).clamp(0.0, 100.0) as f32)
            .unwrap_or(0.0),
    }
}
