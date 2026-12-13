//! Hardware inventory: DMI, GPUs, batteries and block devices.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, Wrap};

use crate::app::{App, PaneFocus};
use crate::i18n::tr;
use crate::model::{BatteryInfo, BlockDevice, HardwareInfo};
use crate::util;

use super::theme::Theme;
use super::{bar_spans, header_row, pane_title, panel, visible_window};

pub fn draw(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = Theme::new(app.dark);
    if area.width >= 100 {
        let rows = Layout::vertical([Constraint::Length(10), Constraint::Min(4)]).split(area);
        let top = Layout::horizontal([
            Constraint::Percentage(52),
            Constraint::Percentage(28),
            Constraint::Percentage(20),
        ])
        .split(rows[0]);
        system_card(frame, top[0], &app.snapshot.hardware, app, &theme);
        gpu_card(frame, top[1], app, &theme);
        battery_card(frame, top[2], &app.snapshot.hardware, app, &theme);
        block_area(frame, rows[1], app, &theme);
    } else {
        let rows = Layout::vertical([
            Constraint::Length(7),
            Constraint::Length(5),
            Constraint::Length(4),
            Constraint::Min(4),
        ])
        .split(area);
        system_card(frame, rows[0], &app.snapshot.hardware, app, &theme);
        gpu_card(frame, rows[1], app, &theme);
        battery_card(frame, rows[2], &app.snapshot.hardware, app, &theme);
        block_area(frame, rows[3], app, &theme);
    }
}

fn system_card(frame: &mut Frame, area: Rect, hardware: &HardwareInfo, app: &App, theme: &Theme) {
    let lang = app.lang;
    let width = area.width.saturating_sub(4) as usize;
    let mut lines = Vec::new();
    let entries = [
        (tr(lang, "产品", "Product"), hardware.product.clone()),
        (tr(lang, "厂商", "Vendor"), hardware.vendor.clone()),
        (tr(lang, "主板", "Board"), hardware.board.clone()),
        (
            tr(lang, "板厂", "Board vendor"),
            hardware.board_vendor.clone(),
        ),
        (
            tr(lang, "BIOS", "BIOS"),
            match (&hardware.bios_vendor, &hardware.bios_version) {
                (Some(vendor), Some(version)) => Some(format!("{vendor} {version}")),
                (None, Some(version)) => Some(version.clone()),
                (Some(vendor), None) => Some(vendor.clone()),
                _ => None,
            },
        ),
        (
            tr(lang, "BIOS 日期", "BIOS date"),
            hardware.bios_date.clone(),
        ),
        (tr(lang, "机箱", "Chassis"), hardware.chassis.clone()),
    ];
    for (label, value) in entries {
        if let Some(value) = value {
            lines.push(Line::from(vec![
                Span::styled(util::fit_width(label, 10), theme.muted_style()),
                Span::styled(
                    util::truncate_width(&value, width.saturating_sub(10)),
                    theme.text_style(),
                ),
            ]));
        }
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            tr(
                lang,
                "没有硬件信息（可能需要权限）",
                "No hardware information (permissions?)",
            ),
            theme.muted_style(),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel(tr(lang, "硬件", "Hardware"), theme)),
        area,
    );
}

fn gpu_card(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let lang = app.lang;
    let width = area.width.saturating_sub(4) as usize;
    let mut lines = Vec::new();
    for gpu in app.visible_gpus() {
        lines.push(Line::from(Span::styled(
            util::truncate_width(&gpu.name, width),
            theme.text_style(),
        )));
        let mut meta = Vec::new();
        if let Some(driver) = &gpu.driver {
            meta.push(driver.clone());
        }
        if let Some(address) = &gpu.pci_address {
            meta.push(address.clone());
        }
        if !meta.is_empty() {
            lines.push(Line::from(Span::styled(
                util::truncate_width(meta.join(" · "), width),
                theme.muted_style(),
            )));
        }
        let mut metric_spans = Vec::new();
        if let Some(usage) = gpu.utilization_percent {
            metric_spans.push(Span::styled(
                format!("{usage:.0}%"),
                Style::new().fg(theme.level(usage)),
            ));
            metric_spans.push(Span::raw("  "));
        }
        if let (Some(used), Some(total)) = (gpu.memory_used_bytes, gpu.memory_total_bytes) {
            metric_spans.push(Span::styled(
                format!("{} / {}", util::human_bytes(used), util::human_bytes(total)),
                theme.muted_style(),
            ));
            metric_spans.push(Span::raw("  "));
        }
        if let Some(temp) = gpu.temperature_c {
            metric_spans.push(Span::styled(
                format!("{temp:.0}°C"),
                Style::new().fg(theme.temperature(temp)),
            ));
        }
        if !metric_spans.is_empty() {
            lines.push(Line::from(metric_spans));
        }
        lines.push(Line::from(""));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            if app.is_locked() {
                tr(
                    lang,
                    "锁定进程未使用 GPU",
                    "The locked process does not use a GPU",
                )
            } else {
                tr(lang, "没有检测到 GPU", "No GPU detected")
            },
            theme.muted_style(),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel(tr(lang, "GPU", "GPU"), theme)),
        area,
    );
}

fn battery_card(frame: &mut Frame, area: Rect, hardware: &HardwareInfo, app: &App, theme: &Theme) {
    let lang = app.lang;
    let mut lines = Vec::new();
    if hardware.batteries.is_empty() {
        lines.push(Line::from(Span::styled(
            tr(lang, "没有电池（台式机？）", "No battery (desktop?)"),
            theme.muted_style(),
        )));
    } else {
        for battery in &hardware.batteries {
            lines.extend(battery_lines(battery, theme));
        }
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel(tr(lang, "电池", "Battery"), theme)),
        area,
    );
}

fn battery_lines(battery: &BatteryInfo, theme: &Theme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let percent = battery.capacity_percent.unwrap_or(0) as f32;
    let mut gauge = bar_spans(percent, 8, theme);
    gauge.push(Span::styled(
        format!(" {:.0}%", percent),
        Style::new().fg(theme.level(percent)),
    ));
    lines.push(Line::from(Span::styled(
        battery.name.clone(),
        theme.text_style().add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(gauge));
    lines.push(Line::from(Span::styled(
        format!(
            "{} · {:.1} W",
            battery.status,
            battery.power_now_w.unwrap_or(0.0)
        ),
        theme.muted_style(),
    )));
    if let Some(full) = battery.energy_full_wh {
        lines.push(Line::from(Span::styled(
            format!("{:.1}/{:.1} Wh", battery.energy_now_wh.unwrap_or(0.0), full),
            theme.muted_style(),
        )));
    }
    lines
}

fn block_area(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    if app.detail {
        if area.width >= 100 {
            let columns =
                Layout::horizontal([Constraint::Min(58), Constraint::Length(42)]).split(area);
            block_table(frame, columns[0], app, theme);
            block_detail(frame, columns[1], app, theme);
        } else {
            block_detail(frame, area, app, theme);
        }
    } else {
        block_table(frame, area, app, theme);
    }
}

fn block_detail(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let lang = app.lang;
    let block = panel(
        pane_title(
            app,
            PaneFocus::Detail,
            tr(lang, "块设备详情", "Block device details"),
        ),
        theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(device) = app.selected_block_device() else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "未选择块设备", "no block device selected"),
                theme.muted_style(),
            )),
            inner,
        );
        return;
    };
    let width = inner.width as usize;
    let mut lines = vec![
        Line::from(Span::styled(device.path.clone(), theme.accent_style())),
        block_line(tr(lang, "名称", "Name"), &device.name, width, theme),
        block_line(tr(lang, "类型", "Kind"), &device.kind, width, theme),
        block_line(
            tr(lang, "容量", "Size"),
            util::human_bytes(device.size_bytes),
            width,
            theme,
        ),
        block_line(
            tr(lang, "型号", "Model"),
            device.model.as_deref().unwrap_or("—"),
            width,
            theme,
        ),
        block_line(
            tr(lang, "父盘", "Parent"),
            device.parent.as_deref().unwrap_or("—"),
            width,
            theme,
        ),
        block_line(
            tr(lang, "挂载点", "Mountpoints"),
            if device.mountpoints.is_empty() {
                "—".into()
            } else {
                device.mountpoints.join(", ")
            },
            width,
            theme,
        ),
        block_line(
            tr(lang, "文件系统", "Filesystem"),
            device.fstype.as_deref().unwrap_or("—"),
            width,
            theme,
        ),
        block_line(
            tr(lang, "可移动", "Removable"),
            if device.removable {
                tr(lang, "是", "yes")
            } else {
                tr(lang, "否", "no")
            },
            width,
            theme,
        ),
        block_line(
            tr(lang, "系统盘", "System"),
            if device.is_system {
                tr(lang, "是（受保护）", "yes (protected)")
            } else {
                tr(lang, "否", "no")
            },
            width,
            theme,
        ),
    ];
    let children: Vec<&BlockDevice> = app
        .snapshot
        .hardware
        .block_devices
        .iter()
        .filter(|child| child.parent.as_deref() == Some(device.name.as_str()))
        .collect();
    if !children.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            tr(lang, "分区", "Partitions"),
            theme.muted_style(),
        )));
        for child in children {
            lines.push(Line::from(vec![
                Span::styled(util::fit_width(&child.path, 20), theme.text_style()),
                Span::styled(
                    format!(
                        "{:>9}  {}",
                        util::human_bytes(child.size_bytes),
                        child.fstype.as_deref().unwrap_or("—")
                    ),
                    theme.muted_style(),
                ),
            ]));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        if app.is_locked() {
            tr(
                lang,
                "x 锁定文件入口 · F 文件 · Enter 关闭详情",
                "x scoped files · F files · Enter closes details",
            )
        } else {
            tr(
                lang,
                "x 磁盘/分区操作 · Enter 关闭详情",
                "x disk/partition actions · Enter closes details",
            )
        },
        theme.info_style(),
    )));
    lines.push(Line::from(Span::styled(
        if app.is_locked() {
            tr(
                lang,
                "锁定面板不执行主机磁盘/分区命令，只允许锁定进程范围内的文件操作",
                "Locked panels disable host disk/partition commands; only scoped file operations are allowed",
            )
        } else {
            tr(
                lang,
                "分区表/创建/删除/调整/合并/格式化需要 root 确认",
                "partition table/create/delete/resize/merge/format need root confirmation",
            )
        },
        theme.muted_style(),
    )));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(lang, "命令示例", "Command examples"),
        theme.muted_style(),
    )));
    for command in [
        format!(":disk table {}", device.path),
        format!(":disk resize {} <N> <END>", device.path),
        format!(":disk add {} <START> <END>", device.path),
        format!(":disk repair-windows {}", device.path),
    ] {
        lines.push(Line::from(Span::styled(
            util::truncate_width(command, width),
            theme.accent_style(),
        )));
    }
    if app.is_locked() {
        lines.retain(|line| !line.spans.iter().any(|span| span.content.contains(":disk")));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((app.detail_scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

fn block_line(
    label: &str,
    value: impl Into<String>,
    _width: usize,
    theme: &Theme,
) -> Line<'static> {
    Line::from(vec![
        Span::styled(util::fit_width(label, 12), theme.muted_style()),
        Span::styled(value.into(), theme.text_style()),
    ])
}

fn block_table(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    let lang = app.lang;
    let visible_height = area.height.saturating_sub(3) as usize;
    app.list_height = visible_height.max(1);
    let (start, end) = visible_window(
        app.snapshot.hardware.block_devices.len(),
        app.selected,
        visible_height.max(1),
        &mut app.scroll,
    );
    let mut rows = Vec::new();
    for (index, device) in app.snapshot.hardware.block_devices[start..end]
        .iter()
        .enumerate()
    {
        let selected = start + index == app.selected;
        rows.push(block_row(device, selected, lang, theme));
    }
    let widths = [
        Constraint::Length(16),
        Constraint::Length(10),
        Constraint::Min(14),
        Constraint::Length(16),
        Constraint::Length(10),
        Constraint::Length(8),
        Constraint::Length(9),
    ];
    let header = header_row(
        vec![
            tr(lang, "设备", "Device"),
            tr(lang, "容量", "Size"),
            tr(lang, "型号", "Model"),
            tr(lang, "挂载", "Mount"),
            tr(lang, "类型", "Type"),
            tr(lang, "文件系统", "FS"),
            tr(lang, "属性", "Flags"),
        ],
        theme,
    );
    let table = Table::new(rows, widths)
        .header(header)
        .block(panel(
            format!(
                "{} · {}{}",
                tr(lang, "块设备", "Block devices"),
                app.snapshot.hardware.block_devices.len(),
                app.locked_label()
                    .map(|label| format!(" · 🔒 {}", util::truncate_width(&label, 34)))
                    .unwrap_or_default()
            ),
            theme,
        ))
        .column_spacing(1);
    frame.render_widget(table, area);
    app.hit.rows = Some(Rect::new(
        area.x + 1,
        area.y + 2,
        area.width.saturating_sub(2),
        visible_height as u16,
    ));
    app.hit.row_offset = start;
    app.hit.row_count = end.saturating_sub(start);
    if app.snapshot.hardware.block_devices.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tr(lang, "没有块设备数据", "No block device data"),
                theme.muted_style(),
            )),
            Rect::new(area.x + 2, area.y + 3, area.width.saturating_sub(4), 1),
        );
    }
}

fn block_row(
    device: &BlockDevice,
    selected: bool,
    lang: crate::i18n::Lang,
    theme: &Theme,
) -> Row<'static> {
    let media = match device.rotational {
        Some(true) => "HDD",
        Some(false) => "SSD",
        None => "—",
    };
    let mut flags = Vec::new();
    if device.is_system {
        flags.push(tr(lang, "系统", "SYS"));
    }
    if device.removable {
        flags.push(tr(lang, "可移动", "USB"));
    }
    if flags.is_empty() {
        flags.push(media);
    }
    let mount = if device.mountpoints.is_empty() {
        "—".to_string()
    } else {
        device.mountpoints.join(", ")
    };
    Row::new(vec![
        Cell::from(device.path.clone()),
        Cell::from(util::human_bytes(device.size_bytes)),
        Cell::from(util::truncate_width(
            device.model.as_deref().unwrap_or("—"),
            32,
        )),
        Cell::from(util::truncate_width(&mount, 18)),
        Cell::from(device.kind.clone()),
        Cell::from(device.fstype.clone().unwrap_or_else(|| "—".into())),
        Cell::from(util::truncate_width(flags.join(" "), 9)),
    ])
    .style(if selected {
        theme.selected_style()
    } else {
        Style::new()
    })
}
