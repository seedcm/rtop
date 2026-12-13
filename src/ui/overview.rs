//! Overview: CPU, memory, host, top processes, focus/watch and sensors.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::app::App;
use crate::i18n::tr;
use crate::model::Snapshot;
use crate::{timefmt, util};

use super::theme::Theme;
use super::{bar_spans, panel};

pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    let theme = Theme::new(app.dark);
    let snapshot = &app.snapshot;

    let gpus = app.visible_gpus();
    let show_gpu = !gpus.is_empty() && area.height >= 28;
    let rows = if show_gpu {
        Layout::vertical([
            Constraint::Length(11),
            Constraint::Length(6),
            Constraint::Min(5),
        ])
        .split(area)
    } else {
        Layout::vertical([Constraint::Length(11), Constraint::Min(5)]).split(area)
    };
    if area.width >= 100 {
        let top = Layout::horizontal([
            Constraint::Percentage(42),
            Constraint::Percentage(29),
            Constraint::Percentage(29),
        ])
        .split(rows[0]);
        cpu_card(frame, top[0], snapshot, app, &theme);
        memory_card(frame, top[1], snapshot, app, &theme);
        system_card(frame, top[2], snapshot, app, &theme);
    } else {
        let top = Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
            .split(rows[0]);
        cpu_card(frame, top[0], snapshot, app, &theme);
        memory_card(frame, top[1], snapshot, app, &theme);
    }
    if show_gpu {
        gpu_strip(frame, rows[1], &gpus, app, &theme);
        bottom(frame, rows[2], app, &theme);
    } else {
        bottom(frame, rows[1], app, &theme);
    }
}

fn gpu_strip(
    frame: &mut Frame,
    area: Rect,
    gpus: &[&crate::model::GpuInfo],
    app: &App,
    theme: &Theme,
) {
    let lang = app.lang;
    let block = panel(tr(lang, "GPU", "GPU"), theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if gpus.is_empty() {
        return;
    }
    let columns = Layout::horizontal(
        (0..gpus.len())
            .map(|_| Constraint::Ratio(1, gpus.len() as u32))
            .collect::<Vec<_>>(),
    )
    .split(inner);
    for (index, gpu) in gpus.iter().enumerate() {
        let gpu = *gpu;
        let width = columns[index].width.saturating_sub(2) as usize;
        let mut lines = Vec::new();
        lines.push(Line::from(Span::styled(
            util::truncate_width(&gpu.name, width.max(8)),
            theme.accent_style(),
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
                util::truncate_width(meta.join(" · "), width.max(8)),
                theme.muted_style(),
            )));
        }
        let mut metric_line = Vec::new();
        if let Some(usage) = gpu.utilization_percent {
            metric_line.extend(bar_spans(usage, 8, theme));
            metric_line.push(Span::styled(
                format!(" {usage:.0}%"),
                Style::new().fg(theme.level(usage)),
            ));
        } else {
            metric_line.push(Span::styled(
                tr(lang, "利用率 —", "usage —").to_string(),
                theme.muted_style(),
            ));
        }
        if let Some(temp) = gpu.temperature_c {
            metric_line.push(Span::styled(
                format!("  {temp:.0}°C"),
                Style::new().fg(theme.temperature(temp)),
            ));
        }
        lines.push(Line::from(metric_line));
        let vram = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
            (Some(used), Some(total)) => format!(
                "{} {} / {}",
                tr(lang, "显存", "VRAM"),
                util::human_bytes(used),
                util::human_bytes(total)
            ),
            _ => format!("{} —", tr(lang, "显存", "VRAM")),
        };
        lines.push(Line::from(Span::styled(
            util::truncate_width(vram, width.max(8)),
            theme.muted_style(),
        )));
        frame.render_widget(Paragraph::new(lines), columns[index]);
    }
}

fn bottom(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let columns =
        Layout::horizontal([Constraint::Percentage(56), Constraint::Percentage(44)]).split(area);
    top_processes(frame, columns[0], app, theme);
    let right = Layout::vertical([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(columns[1]);
    focus_card(frame, right[0], app, theme);
    load_card(frame, right[1], app, theme);
}

fn cpu_card(frame: &mut Frame, area: Rect, snapshot: &Snapshot, app: &App, theme: &Theme) {
    let lang = app.lang;
    let cpu = &snapshot.cpu;
    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(Span::styled(
        util::truncate_width(&cpu.model, area.width.saturating_sub(4) as usize),
        theme.text_style().add_modifier(Modifier::BOLD),
    )));
    let cores = format!(
        "{} {} / {} {}  ·  {} MHz",
        cpu.physical_cores,
        tr(lang, "物理", "physical"),
        cpu.logical_cores,
        tr(lang, "逻辑", "logical"),
        cpu.frequency_mhz
    );
    lines.push(Line::from(Span::styled(cores, theme.muted_style())));
    let mut gauge = vec![Span::styled("CPU ", theme.muted_style()), Span::raw("")];
    gauge.extend(bar_spans(cpu.usage_percent, 14, theme));
    gauge.push(Span::styled(
        format!(" {:>5.1}%", cpu.usage_percent),
        Style::new().fg(theme.level(cpu.usage_percent)),
    ));
    lines.push(Line::from(gauge));
    if app.history_cpu.len() > 1 {
        let width = area.width.saturating_sub(8) as usize;
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", tr(lang, "历史", "hist")),
                theme.muted_style(),
            ),
            Span::styled(
                super::sparkline(app.history_cpu.iter().copied(), width),
                theme.accent_style(),
            ),
        ]));
    }

    if !cpu.per_core.is_empty() {
        let per_line = if area.width >= 45 { 6 } else { 4 };
        for chunk in cpu.per_core.chunks(per_line) {
            let mut spans = Vec::new();
            for core in chunk {
                let color = theme.level(core.usage_percent);
                spans.push(Span::styled(
                    format!("{:>2} ", core.id),
                    theme.muted_style(),
                ));
                spans.push(Span::styled(
                    format!("{:>3.0}% ", core.usage_percent),
                    Style::new().fg(color),
                ));
            }
            lines.push(Line::from(spans));
        }
    }
    let mut extras = Vec::new();
    if let Some(governor) = &cpu.governor {
        extras.push(format!("governor {governor}"));
    }
    if let Some((min, max)) = cpu.min_frequency_mhz.zip(cpu.max_frequency_mhz) {
        extras.push(format!("{min}–{max} MHz"));
    }
    if !extras.is_empty() {
        lines.push(Line::from(Span::styled(
            extras.join(" · "),
            theme.muted_style(),
        )));
    }
    let block = panel(tr(lang, "CPU", "CPU"), theme);
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn memory_card(frame: &mut Frame, area: Rect, snapshot: &Snapshot, app: &App, theme: &Theme) {
    let lang = app.lang;
    let memory = &snapshot.memory;
    let mut lines = Vec::new();
    lines.push(Line::from(vec![
        Span::styled(
            util::human_bytes(memory.used_bytes),
            theme.text_style().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(" / {}", util::human_bytes(memory.total_bytes)),
            theme.muted_style(),
        ),
    ]));
    let mut gauge = vec![Span::styled("RAM ", theme.muted_style())];
    gauge.extend(bar_spans(memory.used_percent(), 12, theme));
    gauge.push(Span::styled(
        format!(" {:>5.1}%", memory.used_percent()),
        Style::new().fg(theme.level(memory.used_percent())),
    ));
    lines.push(Line::from(gauge));
    if app.history_mem.len() > 1 {
        let width = area.width.saturating_sub(8) as usize;
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", tr(lang, "历史", "hist")),
                theme.muted_style(),
            ),
            Span::styled(
                super::sparkline(app.history_mem.iter().copied(), width),
                theme.accent_style(),
            ),
        ]));
    }
    lines.push(Line::from(vec![
        Span::styled(
            format!("{} ", tr(lang, "可用", "avail")),
            theme.muted_style(),
        ),
        Span::styled(
            util::human_bytes(memory.available_bytes),
            theme.text_style(),
        ),
    ]));
    if let Some(cached) = memory.cached_bytes {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", tr(lang, "缓存", "cache")),
                theme.muted_style(),
            ),
            Span::styled(util::human_bytes(cached), theme.muted_style()),
        ]));
    }
    if memory.swap_total_bytes > 0 {
        let mut swap = vec![Span::styled("SWP ", theme.muted_style())];
        swap.extend(bar_spans(memory.swap_used_percent(), 8, theme));
        swap.push(Span::styled(
            format!(
                " {}/{}",
                util::human_bytes(memory.swap_used_bytes),
                util::human_bytes(memory.swap_total_bytes)
            ),
            theme.muted_style(),
        ));
        lines.push(Line::from(swap));
    } else {
        lines.push(Line::from(Span::styled(
            tr(lang, "无 Swap", "no swap"),
            theme.muted_style(),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel(tr(lang, "内存", "Memory"), theme)),
        area,
    );
}

fn system_card(frame: &mut Frame, area: Rect, snapshot: &Snapshot, app: &App, theme: &Theme) {
    let lang = app.lang;
    let host = &snapshot.host;
    let width = area.width.saturating_sub(4) as usize;
    let mut lines = Vec::new();
    lines.push(Line::from(Span::styled(
        util::truncate_width(&host.hostname, width),
        theme.text_style().add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(Span::styled(
        util::truncate_width(format!("{} {}", host.os_name, host.os_version), width),
        theme.muted_style(),
    )));
    lines.push(Line::from(Span::styled(
        util::truncate_width(format!("kernel {}", host.kernel), width),
        theme.muted_style(),
    )));
    lines.push(Line::from(Span::styled(
        util::truncate_width(
            format!(
                "{} · {}",
                host.arch,
                util::human_duration(snapshot.uptime_secs, lang)
            ),
            width,
        ),
        theme.muted_style(),
    )));
    let mut user_line = if host.shell.is_empty() {
        host.user.clone()
    } else {
        format!("{} · {}", host.user, host.shell)
    };
    if !host.desktop.is_empty() {
        user_line.push_str(&format!(" · {}", host.desktop));
    }
    lines.push(Line::from(Span::styled(
        util::truncate_width(user_line, width),
        theme.muted_style(),
    )));
    lines.push(Line::from(Span::styled(
        util::truncate_width(
            format!("{} {}", tr(lang, "时区", "tz"), host.timezone),
            width,
        ),
        theme.muted_style(),
    )));
    lines.push(Line::from(Span::styled(
        util::truncate_width(
            format!(
                "{} {}",
                tr(lang, "启动", "boot"),
                timefmt::format_ts(snapshot.effective_boot_time())
            ),
            width,
        ),
        theme.muted_style(),
    )));
    if let Some(network) = snapshot
        .networks
        .iter()
        .filter(|network| network.name != "lo" && !network.addresses.is_empty())
        .max_by_key(|network| network.total_bytes())
    {
        let address = network
            .addresses
            .iter()
            .find(|address| {
                address
                    .split('/')
                    .next()
                    .and_then(|value| value.parse::<std::net::IpAddr>().ok())
                    .is_some_and(|address| address.is_ipv4())
            })
            .or_else(|| {
                network
                    .addresses
                    .iter()
                    .find(|address| !address.starts_with("fe80:"))
            })
            .or_else(|| network.addresses.first())
            .cloned()
            .unwrap_or_default();
        lines.push(Line::from(Span::styled(
            util::truncate_width(
                &format!(
                    "{} {} {}",
                    tr(lang, "网络", "net"),
                    network.name,
                    address.split('/').next().unwrap_or(&address)
                ),
                width,
            ),
            theme.accent_style(),
        )));
        lines.push(Line::from(Span::styled(
            util::truncate_width(
                &format!(
                    "↓ {}  ↑ {}",
                    util::human_rate(network.received_per_sec),
                    util::human_rate(network.transmitted_per_sec)
                ),
                width,
            ),
            theme.muted_style(),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel(tr(lang, "系统", "System"), theme)),
        area,
    );
}

fn top_processes(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let lang = app.lang;
    let snapshot = &app.snapshot;
    let title = if let Some(locked) = &app.locked {
        format!(
            "{} · {} · {} {}",
            tr(lang, "关联进程", "Related processes"),
            util::truncate_width(locked.short_title(), 30),
            app.process_view.len(),
            tr(lang, "个", "total")
        )
    } else {
        format!("{} · Top 8", tr(lang, "进程", "Processes"))
    };
    let block = panel(util::truncate_width(&title, area.width as usize), theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(Span::styled(
        format!(
            " {:>6}  {:<18} {:>6} {:>6}",
            "PID",
            tr(lang, "名称", "NAME"),
            "CPU%",
            "MEM%"
        ),
        theme.muted_style().add_modifier(Modifier::BOLD),
    )));
    let processes: Vec<&crate::model::ProcessInfo> = if app.is_locked() {
        app.process_view.iter().take(8).collect()
    } else {
        snapshot.top_processes(8)
    };
    let main_pid = app.locked.as_ref().map(|locked| locked.pid);
    for process in processes {
        let is_main = main_pid == Some(process.pid);
        let name_width = inner.width.saturating_sub(27) as usize;
        let name = format!("{}{}", if is_main { "★ " } else { "" }, process.name);
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {:>6}  ", process.pid),
                if is_main {
                    theme.accent_style()
                } else {
                    theme.muted_style()
                },
            ),
            Span::styled(
                format!(
                    "{:<width$} ",
                    util::truncate_width(&name, name_width.max(4)),
                    width = name_width.max(4)
                ),
                if is_main {
                    theme.accent_style().add_modifier(Modifier::BOLD)
                } else {
                    theme.text_style()
                },
            ),
            Span::styled(
                format!("{:>6.1} ", process.cpu_percent),
                Style::new().fg(theme.level(process.cpu_percent)),
            ),
            Span::styled(
                format!("{:>6.1}", process.mem_percent(snapshot.total_memory())),
                theme.muted_style(),
            ),
        ]));
    }
    if lines.len() == 1 {
        lines.push(Line::from(Span::styled(
            tr(lang, "  暂无进程数据", "  no process data"),
            theme.muted_style(),
        )));
    }
    let hint = if app.is_locked() {
        format!(
            "{} {} {} · ★ {} · ←→ {}",
            tr(lang, "关联", "related"),
            app.process_view.len(),
            tr(lang, "个进程", "processes"),
            tr(lang, "主进程", "main"),
            tr(lang, "切换分区", "section")
        )
    } else {
        tr(lang, "按 2 查看全部进程", "press 2 for all processes").to_string()
    };
    lines.push(Line::from(Span::styled(
        format!(" {hint}"),
        theme.info_style(),
    )));
    frame.render_widget(Paragraph::new(lines), inner);
}

fn focus_card(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let lang = app.lang;
    let width = area.width.saturating_sub(4) as usize;
    let mut lines = Vec::new();
    if let Some(locked) = &app.locked {
        lines.push(Line::from(Span::styled(
            util::truncate_width(format!("🔒 {}", locked.short_title()), width),
            theme.accent_style().add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(Span::styled(
            util::truncate_width(
                format!(
                    "PID {} · {} {}",
                    locked.pid,
                    tr(lang, "应用", "app"),
                    if locked.app.is_empty() {
                        &locked.class
                    } else {
                        &locked.app
                    }
                ),
                width,
            ),
            theme.muted_style(),
        )));
        if let Some(process) = app.locked_process() {
            lines.push(Line::from(vec![
                Span::styled("CPU ", theme.muted_style()),
                Span::styled(
                    format!("{:.1}%  ", process.cpu_percent),
                    Style::new().fg(theme.level(process.cpu_percent)),
                ),
                Span::styled("MEM ", theme.muted_style()),
                Span::styled(
                    format!("{:.1}%  ", process.mem_percent(app.snapshot.total_memory())),
                    theme.text_style(),
                ),
                Span::styled(util::human_bytes(process.memory_bytes), theme.muted_style()),
            ]));
            if let Some(cwd) = &process.cwd {
                lines.push(Line::from(Span::styled(
                    util::truncate_width(format!("cwd {cwd}"), width),
                    theme.muted_style(),
                )));
            }
            if let Some(exe) = &process.exe {
                lines.push(Line::from(Span::styled(
                    util::truncate_width(format!("exe {exe}"), width),
                    theme.muted_style(),
                )));
            }
        } else {
            lines.push(Line::from(Span::styled(
                tr(
                    lang,
                    "锁定进程已退出，面板保持锁定",
                    "the locked process exited; panel remains pinned",
                ),
                theme.warn_style(),
            )));
        }
        lines.push(Line::from(Span::styled(
            tr(
                lang,
                "🔒 已锁定 · ←→ 切换分区 · x 操作",
                "🔒 locked · ←→ switch section · x actions",
            ),
            theme.info_style(),
        )));
        frame.render_widget(
            Paragraph::new(lines).block(panel(
                tr(lang, "锁定焦点进程", "Locked focus process"),
                theme,
            )),
            area,
        );
        return;
    }
    let focus_label = app
        .snapshot
        .focus
        .as_ref()
        .map(|focus| focus.label())
        .unwrap_or_else(|| tr(lang, "未检测到焦点窗口", "no focused window detected").to_string());
    lines.push(Line::from(Span::styled(
        util::truncate_width(&focus_label, width),
        theme.text_style(),
    )));
    if let Some(focus) = &app.snapshot.focus {
        let pid = focus
            .pid
            .map(|pid| format!("PID {pid}"))
            .unwrap_or_else(|| "PID ?".into());
        lines.push(Line::from(Span::styled(
            util::truncate_width(
                format!("{pid} · {} {}", tr(lang, "来源", "source"), focus.source),
                width,
            ),
            theme.muted_style(),
        )));
    }
    if let Some(process) = app.watched_process() {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", tr(lang, "监视", "watch")),
                theme.info_style(),
            ),
            Span::styled(
                util::truncate_width(
                    format!("PID {} {}", process.pid, process.name),
                    width.saturating_sub(6),
                ),
                theme.text_style(),
            ),
        ]));
        lines.push(Line::from(vec![
            Span::styled("CPU ", theme.muted_style()),
            Span::styled(
                format!("{:.1}%  ", process.cpu_percent),
                Style::new().fg(theme.level(process.cpu_percent)),
            ),
            Span::styled("MEM ", theme.muted_style()),
            Span::styled(
                format!("{:.1}%", process.mem_percent(app.snapshot.total_memory())),
                theme.text_style(),
            ),
            Span::styled(
                format!("  {}", process.status_letter()),
                theme.muted_style(),
            ),
        ]));
    } else {
        lines.push(Line::from(Span::styled(
            tr(
                lang,
                "w 监视选中进程 · f 跟随焦点窗口",
                "w watch selected · f follow focused window",
            ),
            theme.info_style(),
        )));
    }
    lines.push(Line::from(Span::styled(
        tr(lang, "x 打开操作菜单", "x opens the action menu"),
        theme.muted_style(),
    )));
    frame.render_widget(
        Paragraph::new(lines).block(panel(tr(lang, "焦点与监视", "Focus & watch"), theme)),
        area,
    );
}

fn load_card(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let lang = app.lang;
    let snapshot = &app.snapshot;
    let width = area.width.saturating_sub(4) as usize;
    let mut lines = Vec::new();
    lines.push(Line::from(Span::styled(
        util::truncate_width(
            format!(
                "{} {:.2} {:.2} {:.2}",
                tr(lang, "负载", "load"),
                snapshot.load.one,
                snapshot.load.five,
                snapshot.load.fifteen
            ),
            width,
        ),
        theme.text_style(),
    )));
    lines.push(Line::from(Span::styled(
        util::truncate_width(
            format!(
                "{} {}/{} · {} {}",
                tr(lang, "可运行/线程", "runnable/threads"),
                snapshot.load.runnable,
                snapshot.load.total_threads,
                tr(lang, "服务", "services"),
                snapshot.services.len()
            ),
            width,
        ),
        theme.muted_style(),
    )));
    if snapshot.sensors.is_empty() {
        lines.push(Line::from(Span::styled(
            tr(lang, "无传感器数据", "no sensor data"),
            theme.muted_style(),
        )));
    } else {
        let sensors = snapshot
            .sensors
            .iter()
            .filter(|sensor| sensor.kind == crate::model::SensorKind::Temperature)
            .take(3);
        for sensor in sensors {
            let mut spans = vec![Span::styled(
                format!("{} ", util::truncate_width(&sensor.label, 16)),
                theme.muted_style(),
            )];
            spans.extend(bar_spans((sensor.value as f32).clamp(0.0, 100.0), 6, theme));
            spans.push(Span::styled(
                format!(" {:.0}{}", sensor.value, sensor.unit),
                Style::new().fg(theme.temperature(sensor.value as f32)),
            ));
            lines.push(Line::from(spans));
        }
    }
    frame.render_widget(
        Paragraph::new(lines).block(panel(tr(lang, "负载与温度", "Load & temperature"), theme)),
        area,
    );
}
