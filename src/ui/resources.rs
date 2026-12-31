//! Disks, network interfaces and hardware sensors.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, Wrap};

use crate::app::{App, PaneFocus};
use crate::i18n::tr;
use crate::model::{DiskInfo, NetInfo, SensorKind};
use crate::util;

use super::theme::Theme;
use super::{
    bar_spans, detail_action_lines, detail_columns, filechanges, header_row, netactivity,
    pane_title, panel, visible_window,
};

pub fn draw_disks(frame: &mut Frame, area: Rect, app: &mut App) {
    if app.file_change_detail {
        if area.width >= 100 {
            let (list, detail) = detail_columns(area, app);
            filechanges::draw(frame, list, app);
            filechanges::draw_detail(frame, detail, app);
        } else {
            filechanges::draw_detail(frame, area, app);
        }
        return;
    }
    if app.detail {
        if area.width >= 100 {
            let (list, detail) = detail_columns(area, app);
            draw_disks_list(frame, list, app);
            draw_disk_detail(frame, detail, app);
        } else {
            draw_disk_detail(frame, area, app);
        }
    } else {
        draw_disks_list(frame, area, app);
    }
}

fn draw_disks_list(frame: &mut Frame, area: Rect, app: &mut App) {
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
        if app.is_locked() {
            tr(
                lang,
                "↑↓ 选择 · Enter 详情 · x 锁定文件 · F 文件 · r 刷新",
                "↑↓ select · Enter details · x scoped files · F files · r refresh",
            )
        } else {
            tr(
                lang,
                "↑↓ 选择 · Enter 详情 · x 磁盘/分区 · F 文件 · r 刷新",
                "↑↓ select · Enter details · x disk/partition · F files · r refresh",
            )
        }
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
        Cell::from(disk.name.clone()),
        Cell::from(disk.mount_point.clone()),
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
    if app.network_detail {
        if area.width >= 100 {
            let (left, detail) = detail_columns(area, app);
            let rows = network_split(left, app);
            draw_network_list(frame, rows[0], app);
            netactivity::draw_list(frame, rows[1], app);
            netactivity::draw_detail(frame, detail, app);
        } else {
            netactivity::draw_detail(frame, area, app);
        }
        return;
    }
    let rows = network_split(area, app);
    draw_network_top(frame, rows[0], app);
    netactivity::draw_list(frame, rows[1], app);
}

fn network_split(area: Rect, app: &App) -> std::rc::Rc<[Rect]> {
    let count = if app.is_locked() {
        app.connections.len()
    } else {
        app.snapshot.networks.len()
    };
    let min_activity = app
        .config
        .ui
        .network_rows
        .clamp(4, 30)
        .min(area.height.saturating_sub(5))
        .max(4);
    let mut top_needed = (count as u16).saturating_add(4).max(5);
    if app.detail && !app.network_detail {
        top_needed = top_needed.max(12);
    }
    let max_top = area.height.saturating_sub(min_activity).max(5);
    let top_height = top_needed.min(max_top).max(5);
    Layout::vertical([
        Constraint::Length(top_height),
        Constraint::Min(min_activity),
    ])
    .split(area)
}

fn draw_network_top(frame: &mut Frame, area: Rect, app: &mut App) {
    if app.detail {
        if area.width >= 100 {
            let (list, detail) = detail_columns(area, app);
            draw_network_list(frame, list, app);
            draw_network_detail(frame, detail, app);
        } else {
            draw_network_detail(frame, area, app);
        }
    } else {
        draw_network_list(frame, area, app);
    }
}

fn draw_network_list(frame: &mut Frame, area: Rect, app: &mut App) {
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
            "↑↓ 选择 · Enter 详情 · x 网络/VPN · r 刷新",
            "↑↓ select · Enter details · x network/VPN · r refresh"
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
            "↑↓ 选择 · Enter 详情 · r 刷新",
            "↑↓ select · Enter details · r refresh"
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
        Cell::from(connection.local.clone()),
        Cell::from(connection.remote.clone()),
        Cell::from(connection.state.clone()),
        Cell::from(connection.inode.to_string()),
    ])
    .style(style)
}

fn network_row(network: &NetInfo, selected: bool, theme: &Theme) -> Row<'static> {
    Row::new(vec![
        Cell::from(network.name.clone()),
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
    if app.detail {
        if area.width >= 100 {
            let (list, detail) = detail_columns(area, app);
            draw_sensors_list(frame, list, app);
            draw_sensor_detail(frame, detail, app);
        } else {
            draw_sensor_detail(frame, area, app);
        }
    } else {
        draw_sensors_list(frame, area, app);
    }
}

fn draw_sensors_list(frame: &mut Frame, area: Rect, app: &mut App) {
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
            "↑↓ 选择 · Enter 详情 · r 刷新",
            "↑↓ select · Enter details · r refresh"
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
                Cell::from(sensor.label.clone()),
                Cell::from(limit),
                Cell::from(Line::from(gauge)),
                Cell::from(sensor.source.clone()),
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

fn detail_line(
    label: &str,
    value: impl Into<String>,
    _width: usize,
    theme: &Theme,
) -> Line<'static> {
    Line::from(vec![
        Span::styled(util::fit_width(label, 14), theme.muted_style()),
        Span::styled(value.into(), theme.text_style()),
    ])
}

fn draw_disk_detail(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let block = panel(
        pane_title(app, PaneFocus::Detail, tr(lang, "磁盘详情", "Disk details")),
        &theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(disk) = app.selected_disk() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "未选择磁盘", "no disk selected"),
                theme.muted_style(),
            )),
            inner,
        );
        return;
    };
    let width = inner.width as usize;
    let mut lines = vec![
        Line::from(Span::styled(disk.name.clone(), theme.accent_style())),
        detail_line(
            tr(lang, "挂载点", "Mount"),
            &disk.mount_point,
            width,
            &theme,
        ),
        detail_line(tr(lang, "文件系统", "Filesystem"), &disk.fs, width, &theme),
        detail_line(tr(lang, "类型", "Kind"), &disk.kind, width, &theme),
        detail_line(
            tr(lang, "总量", "Size"),
            util::human_bytes(disk.total_bytes),
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "已用", "Used"),
            util::human_bytes(disk.used_bytes),
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "可用", "Available"),
            util::human_bytes(disk.available_bytes),
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "使用率", "Usage"),
            format!("{:.1}%", disk.used_percent()),
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "读取", "Read"),
            format!(
                "{}  ·  {:.0} IOPS",
                util::human_rate(disk.read_bytes_per_sec),
                disk.read_ops_per_sec
            ),
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "写入", "Write"),
            format!(
                "{}  ·  {:.0} IOPS",
                util::human_rate(disk.write_bytes_per_sec),
                disk.write_ops_per_sec
            ),
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "温度", "Temperature"),
            disk.temperature_c
                .map(|value| format!("{value:.1} °C"))
                .unwrap_or_else(|| "—".into()),
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "可移动", "Removable"),
            if disk.removable {
                tr(lang, "是", "yes")
            } else {
                tr(lang, "否", "no")
            },
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "只读", "Read-only"),
            if disk.read_only {
                tr(lang, "是", "yes")
            } else {
                tr(lang, "否", "no")
            },
            width,
            &theme,
        ),
        Line::from(""),
        Line::from(Span::styled(
            if app.is_locked() {
                tr(
                    lang,
                    "锁定面板：仅允许锁定进程 cwd/可执行目录内的文件操作；主机磁盘/分区命令已禁用",
                    "Locked panel: only file operations inside the target cwd/exe; host disk/partition commands are disabled",
                )
            } else {
                ""
            },
            theme.warn_style(),
        )),
        Line::from(Span::styled(
            if app.is_locked() {
                tr(
                    lang,
                    "x 仅提供锁定范围文件入口",
                    "x offers scoped file entries only",
                )
            } else {
                tr(
                    lang,
                    "x 打开磁盘/分区操作菜单",
                    "x opens disk/partition actions",
                )
            },
            theme.info_style(),
        )),
        Line::from(Span::styled(
            tr(
                lang,
                "F 浏览该挂载点文件 · 文件浏览器内 Tab 切换到对照",
                "F browses this mountpoint · Tab in the browser switches to comparison",
            ),
            theme.info_style(),
        )),
        Line::from(Span::styled(
            tr(
                lang,
                "分区表、调整大小、合并、创建、格式化等操作需要 root 确认",
                "partition table, resize, merge, create and format need root confirmation",
            ),
            theme.muted_style(),
        )),
        Line::from(""),
        Line::from(Span::styled(
            tr(lang, "命令示例", "Command examples"),
            theme.muted_style(),
        )),
        Line::from(Span::styled(
            util::truncate_width(format!(":disk table {}", disk.name), width),
            theme.accent_style(),
        )),
        Line::from(Span::styled(
            util::truncate_width(format!(":disk resize {} <N> <END>", disk.name), width),
            theme.accent_style(),
        )),
        Line::from(Span::styled(
            util::truncate_width(format!(":disk repair-windows {}", disk.name), width),
            theme.accent_style(),
        )),
    ];
    if app.is_locked() {
        lines.retain(|line| !line.spans.iter().any(|span| span.content.contains(":disk")));
    }
    let partition_like =
        disk.name.rsplit_once('p').is_some_and(|(_, tail)| {
            !tail.is_empty() && tail.chars().all(|ch| ch.is_ascii_digit())
        }) || (disk.name.starts_with("/dev/sd")
            && disk
                .name
                .chars()
                .last()
                .is_some_and(|ch| ch.is_ascii_digit()));
    if disk.name.starts_with("/dev/mapper/") || partition_like {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            tr(
                lang,
                "分区表编辑请选择整盘块设备（硬件分区）；当前文件系统设备可能不是整盘",
                "edit the whole-disk block device in Hardware; this filesystem device may be a partition or mapper",
            ),
            theme.warn_style(),
        )));
    }
    if let Some(block_device) = app.snapshot.hardware.block_devices.iter().find(|device| {
        device.path == disk.name
            || device
                .mountpoints
                .iter()
                .any(|mount| mount == &disk.mount_point)
    }) {
        lines.push(Line::from(""));
        lines.push(detail_line(
            tr(lang, "块设备", "Block device"),
            &block_device.path,
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "分区父盘", "Parent"),
            block_device.parent.as_deref().unwrap_or("—"),
            width,
            &theme,
        ));
    }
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

fn draw_network_detail(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let block = panel(
        pane_title(
            app,
            PaneFocus::Detail,
            tr(lang, "网络详情", "Network details"),
        ),
        &theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let width = inner.width as usize;
    let mut lines = Vec::new();
    if app.is_locked() {
        let Some(connection) = app.selected_connection() else {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    tr(lang, "未选择连接", "no connection selected"),
                    theme.muted_style(),
                )),
                inner,
            );
            return;
        };
        lines.push(Line::from(Span::styled(
            connection.protocol.clone(),
            theme.accent_style(),
        )));
        lines.push(detail_line(
            tr(lang, "本地", "Local"),
            &connection.local,
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "远端", "Remote"),
            &connection.remote,
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "状态", "State"),
            &connection.state,
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "Inode", "Inode"),
            connection.inode.to_string(),
            width,
            &theme,
        ));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            tr(
                lang,
                "a 加入/查看修改表功能见进程/网络操作",
                "use a to add and x for actions",
            ),
            theme.info_style(),
        )));
    } else if let Some(network) = app.selected_network() {
        lines.push(Line::from(Span::styled(
            network.name.clone(),
            theme.accent_style(),
        )));
        lines.push(detail_line(
            tr(lang, "状态", "State"),
            &network.state,
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "MAC", "MAC"),
            &network.mac,
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "地址", "Addresses"),
            network.addresses.join(", "),
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "MTU", "MTU"),
            network.mtu.to_string(),
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "速率", "Speed"),
            network
                .speed_mbps
                .map(|speed| format!("{speed} Mbps"))
                .unwrap_or_else(|| "—".into()),
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "接收", "Received"),
            format!(
                "{}  ({})",
                util::human_bytes(network.received_bytes),
                util::human_rate(network.received_per_sec)
            ),
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "发送", "Sent"),
            format!(
                "{}  ({})",
                util::human_bytes(network.transmitted_bytes),
                util::human_rate(network.transmitted_per_sec)
            ),
            width,
            &theme,
        ));
        lines.push(detail_line(
            tr(lang, "错误", "Errors"),
            format!(
                "↓{} ↑{}",
                network.errors_received, network.errors_transmitted
            ),
            width,
            &theme,
        ));
        if let Some(details) = &app.network_details
            && details.interface == network.name
        {
            if let Some(connection) = &details.connection {
                lines.push(detail_line(
                    tr(lang, "NM 连接", "NM connection"),
                    connection,
                    width,
                    &theme,
                ));
            }
            if let Some(gateway) = &details.gateway {
                lines.push(detail_line(
                    tr(lang, "网关", "Gateway"),
                    gateway,
                    width,
                    &theme,
                ));
            }
            if !details.dns.is_empty() {
                lines.push(detail_line(
                    tr(lang, "DNS", "DNS"),
                    details.dns.join(", "),
                    width,
                    &theme,
                ));
            }
            for vpn in &details.vpns {
                lines.push(detail_line(
                    "VPN",
                    format!(
                        "{} ({}{})",
                        vpn.name,
                        vpn.kind,
                        vpn.device
                            .as_deref()
                            .map(|device| format!(" · {device}"))
                            .unwrap_or_default()
                    ),
                    width,
                    &theme,
                ));
            }
            if let Some(proxy) = details
                .proxy
                .nmcli
                .as_deref()
                .or(details.proxy.http.as_deref())
                .or(details.proxy.https.as_deref())
            {
                lines.push(detail_line(tr(lang, "代理", "Proxy"), proxy, width, &theme));
            }
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            tr(
                lang,
                "x 网络配置 / VPN / 代理 / 启停/重启",
                "x network config / VPN / proxy / enable-disable-restart",
            ),
            theme.info_style(),
        )));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            tr(lang, "命令示例", "Command examples"),
            theme.muted_style(),
        )));
        for command in [
            format!(":net show {}", network.name),
            format!(":net restart {}", network.name),
            format!(":net dns {} 1.1.1.1,8.8.8.8", network.name),
            ":net vpn list".to_string(),
            ":net proxy show".to_string(),
        ] {
            lines.push(Line::from(Span::styled(
                util::truncate_width(command, width),
                theme.accent_style(),
            )));
        }
    } else {
        lines.push(Line::from(Span::styled(
            tr(lang, "未选择网络接口", "no network interface selected"),
            theme.muted_style(),
        )));
    }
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

fn draw_sensor_detail(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let block = panel(
        pane_title(
            app,
            PaneFocus::Detail,
            tr(lang, "传感器详情", "Sensor details"),
        ),
        &theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(sensor) = app.selected_sensor() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "未选择传感器", "no sensor selected"),
                theme.muted_style(),
            )),
            inner,
        );
        return;
    };
    let width = inner.width as usize;
    let percent = sensor_percent(sensor.kind, sensor.value, sensor.max);
    let mut gauge = bar_spans(percent, 18, &theme);
    gauge.push(Span::styled(
        format!(" {:.1} {}", sensor.value, sensor.unit),
        Style::new().fg(theme.text),
    ));
    let lines = vec![
        Line::from(Span::styled(sensor.label.clone(), theme.accent_style())),
        detail_line(
            tr(lang, "类型", "Kind"),
            sensor.kind.label(lang),
            width,
            &theme,
        ),
        detail_line(tr(lang, "来源", "Source"), &sensor.source, width, &theme),
        detail_line(
            tr(lang, "当前值", "Value"),
            format!("{:.2} {}", sensor.value, sensor.unit),
            width,
            &theme,
        ),
        Line::from(gauge),
        detail_line(
            tr(lang, "最小", "Min"),
            sensor
                .min
                .map(|value| format!("{value:.1} {}", sensor.unit))
                .unwrap_or_else(|| "—".into()),
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "最大", "Max"),
            sensor
                .max
                .map(|value| format!("{value:.1} {}", sensor.unit))
                .unwrap_or_else(|| "—".into()),
            width,
            &theme,
        ),
        detail_line(
            tr(lang, "临界", "Critical"),
            sensor
                .critical
                .map(|value| format!("{value:.1} {}", sensor.unit))
                .unwrap_or_else(|| "—".into()),
            width,
            &theme,
        ),
        Line::from(""),
        Line::from(Span::styled(
            tr(lang, "r 刷新 · e 导出", "r refresh · e export"),
            theme.muted_style(),
        )),
    ];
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
