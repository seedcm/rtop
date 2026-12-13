//! Human-readable plain-text and Markdown reports in Chinese or English.

use std::fmt::Write;

use crate::i18n::{Lang, tr};
use crate::model::Snapshot;
use crate::{timefmt, util};

/// Which parts of a snapshot to render.
#[derive(Debug, Clone)]
pub struct ReportOptions {
    pub process_limit: usize,
    pub include_services: bool,
    pub include_hardware: bool,
    pub lang: Lang,
}

impl Default for ReportOptions {
    fn default() -> Self {
        Self {
            process_limit: 15,
            include_services: true,
            include_hardware: true,
            lang: Lang::Zh,
        }
    }
}

fn sanitize(value: &str) -> String {
    if value.trim().is_empty() {
        "—".to_string()
    } else {
        value.trim().to_string()
    }
}

/// Plain-text terminal report.
pub fn render_text(snapshot: &Snapshot, options: &ReportOptions) -> String {
    let lang = options.lang;
    let mut out = String::new();
    let title = tr(lang, "系统快照", "System snapshot");
    let _ = writeln!(out, "rtop {} · {title}", crate::VERSION);
    let _ = writeln!(
        out,
        "{}: {} ({})",
        tr(lang, "生成时间", "Generated"),
        timefmt::format_ts(snapshot.generated_at),
        sanitize(&snapshot.host.timezone)
    );
    let _ = writeln!(out);

    let host = &snapshot.host;
    let _ = writeln!(out, "{}", tr(lang, "主机", "Host"));
    let _ = writeln!(
        out,
        "  {:<10} {}",
        tr(lang, "名称", "Hostname"),
        sanitize(&host.hostname)
    );
    let _ = writeln!(
        out,
        "  {:<10} {} {} ({})",
        tr(lang, "系统", "OS"),
        sanitize(&host.os_name),
        sanitize(&host.os_version),
        sanitize(&host.kernel)
    );
    let _ = writeln!(
        out,
        "  {:<10} {}   {} {}   {} {}",
        tr(lang, "架构", "Arch"),
        sanitize(&host.arch),
        tr(lang, "发行版", "Distro"),
        sanitize(&host.distribution),
        tr(lang, "桌面", "Desktop"),
        sanitize(&host.desktop)
    );
    let _ = writeln!(
        out,
        "  {:<10} {}   {} {}",
        tr(lang, "用户", "User"),
        sanitize(&host.user),
        tr(lang, "外壳", "Shell"),
        sanitize(&host.shell)
    );
    let _ = writeln!(
        out,
        "  {:<10} {}   {} {}",
        tr(lang, "运行", "Uptime"),
        util::human_duration(snapshot.uptime_secs, lang),
        tr(lang, "启动于", "Booted"),
        timefmt::format_ts(snapshot.effective_boot_time())
    );
    let _ = writeln!(
        out,
        "  {:<10} {:.2} {:.2} {:.2}   {} {}/{}",
        tr(lang, "负载", "Load"),
        snapshot.load.one,
        snapshot.load.five,
        snapshot.load.fifteen,
        tr(lang, "可运行/线程", "runnable/threads"),
        snapshot.load.runnable,
        snapshot.load.total_threads
    );
    if let Some(focus) = &snapshot.focus {
        let _ = writeln!(
            out,
            "  {:<10} {}{}",
            tr(lang, "焦点窗口", "Focus"),
            util::truncate_width(focus.label(), 70),
            focus
                .pid
                .map(|pid| format!(" (PID {pid})"))
                .unwrap_or_default()
        );
    }
    let _ = writeln!(out);

    let cpu = &snapshot.cpu;
    let _ = writeln!(out, "CPU");
    let _ = writeln!(
        out,
        "  {:<26} {}",
        tr(lang, "型号", "Model"),
        sanitize(&cpu.model)
    );
    let _ = writeln!(
        out,
        "  {:<26} {}",
        tr(lang, "厂商", "Vendor"),
        sanitize(&cpu.vendor)
    );
    let _ = writeln!(
        out,
        "  {:<26} {} {} / {} {}   {} MHz   {}",
        tr(lang, "核心", "Cores"),
        cpu.physical_cores,
        tr(lang, "物理", "physical"),
        cpu.logical_cores,
        tr(lang, "逻辑", "logical"),
        cpu.frequency_mhz,
        util::format_percent(cpu.usage_percent)
    );
    let mut extras = Vec::new();
    if let Some(min) = cpu.min_frequency_mhz {
        extras.push(format!(
            "{min}–{} MHz",
            cpu.max_frequency_mhz.unwrap_or(cpu.frequency_mhz)
        ));
    }
    if let Some(governor) = &cpu.governor {
        extras.push(format!("governor {governor}"));
    }
    if let Some(temp) = cpu.temperature_c {
        extras.push(format!("{temp:.1} °C"));
    }
    if !extras.is_empty() {
        let _ = writeln!(
            out,
            "  {:<26} {}",
            tr(lang, "调节", "Tuning"),
            extras.join(" · ")
        );
    }
    if !cpu.per_core.is_empty() {
        let cores = cpu
            .per_core
            .iter()
            .map(|core| format!("{}:{:.0}%", core.id, core.usage_percent))
            .collect::<Vec<_>>()
            .join(" ");
        let _ = writeln!(out, "  {:<26} {cores}", tr(lang, "每核", "Cores"));
    }
    let _ = writeln!(out);

    let memory = &snapshot.memory;
    let _ = writeln!(out, "{}", tr(lang, "内存", "Memory"));
    let _ = writeln!(
        out,
        "  {:<10} {} / {} ({})   {} {}",
        "RAM",
        util::human_bytes(memory.used_bytes),
        util::human_bytes(memory.total_bytes),
        util::format_percent(memory.used_percent()),
        tr(lang, "可用", "available"),
        util::human_bytes(memory.available_bytes)
    );
    if let (Some(cached), Some(buffers)) = (memory.cached_bytes, memory.buffers_bytes) {
        let _ = writeln!(
            out,
            "  {:<10} cached {}   buffers {}",
            tr(lang, "缓存", "Cache"),
            util::human_bytes(cached),
            util::human_bytes(buffers)
        );
    }
    if memory.swap_total_bytes > 0 {
        let _ = writeln!(
            out,
            "  {:<10} {} / {} ({})",
            "Swap",
            util::human_bytes(memory.swap_used_bytes),
            util::human_bytes(memory.swap_total_bytes),
            util::format_percent(memory.swap_used_percent())
        );
    }
    let _ = writeln!(out);

    if !snapshot.disks.is_empty() {
        let _ = writeln!(out, "{}", tr(lang, "磁盘", "Disks"));
        for disk in &snapshot.disks {
            let _ = writeln!(
                out,
                "  {:<34} {:>9} / {:>9}  {:>6}  {} [{}]",
                format!("{} → {}", sanitize(&disk.name), sanitize(&disk.mount_point)),
                util::human_bytes(disk.used_bytes),
                util::human_bytes(disk.total_bytes),
                util::format_percent(disk.used_percent()),
                util::block_bar(disk.used_percent(), 10),
                sanitize(&disk.fs)
            );
        }
        let _ = writeln!(out);
    }

    if !snapshot.networks.is_empty() {
        let _ = writeln!(out, "{}", tr(lang, "网络", "Network"));
        for network in &snapshot.networks {
            let address = if network.addresses.is_empty() {
                "—".to_string()
            } else {
                network.addresses.join(", ")
            };
            let _ = writeln!(
                out,
                "  {:<12} {:<5} ↓ {:<10} ↑ {:<10} {} {} / {}  {}",
                sanitize(&network.name),
                sanitize(&network.state),
                util::human_rate(network.received_per_sec),
                util::human_rate(network.transmitted_per_sec),
                tr(lang, "总计", "total"),
                util::human_bytes(network.received_bytes),
                util::human_bytes(network.transmitted_bytes),
                address
            );
        }
        let _ = writeln!(out);
    }

    if !snapshot.sensors.is_empty() {
        let _ = writeln!(out, "{}", tr(lang, "传感器", "Sensors"));
        for sensor in &snapshot.sensors {
            let limit = sensor
                .critical
                .or(sensor.max)
                .map(|limit| format!("  ({limit:.1}{})", sensor.unit))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "  {:<12} {:<28} {:>8.1} {}{}",
                sensor.kind.label(lang),
                util::truncate_width(&sensor.label, 28),
                sensor.value,
                sensor.unit,
                limit
            );
        }
        let _ = writeln!(out);
    }

    let top = tr(
        lang,
        "进程（按 CPU 排序，Top {})",
        "Processes (by CPU, top {})",
    )
    .replace("{}", &options.process_limit.to_string());
    let _ = writeln!(out, "{top}");
    let _ = writeln!(
        out,
        "  {:>7} {:<10} {:>6} {:>6} {:>10}  {}",
        "PID",
        tr(lang, "用户", "USER"),
        "CPU%",
        "MEM%",
        "RSS",
        tr(lang, "命令", "COMMAND")
    );
    for process in snapshot.top_processes(options.process_limit) {
        let _ = writeln!(
            out,
            "  {:>7} {:<10} {:>6.1} {:>6.1} {:>10}  {}",
            process.pid,
            util::truncate_width(process.user.as_deref().unwrap_or("—"), 10),
            util::finite(process.cpu_percent),
            process.mem_percent(snapshot.total_memory()),
            util::human_bytes(process.memory_bytes),
            util::truncate_width(process.command_line(), 80)
        );
    }
    let _ = writeln!(out);

    if options.include_services && !snapshot.services.is_empty() {
        let failed = snapshot
            .services
            .iter()
            .filter(|service| service.is_failed())
            .count();
        let active = snapshot.services.iter().filter(|s| s.is_active()).count();
        let _ = writeln!(
            out,
            "{}: {} · {} {} · {} {}",
            tr(lang, "服务", "Services"),
            snapshot.services.len(),
            active,
            tr(lang, "活跃", "active"),
            failed,
            tr(lang, "失败", "failed")
        );
        for service in snapshot
            .services
            .iter()
            .filter(|service| service.is_failed() || service.is_active())
            .take(10)
        {
            let state = if service.is_failed() {
                tr(lang, "失败", "FAILED")
            } else {
                tr(lang, "活跃", "active")
            };
            let _ = writeln!(
                out,
                "  [{state:<6}] {:<28} {}",
                util::truncate_width(&service.name, 28),
                util::truncate_width(&service.description, 60)
            );
        }
        let _ = writeln!(out);
    }

    if options.include_hardware {
        let hardware = &snapshot.hardware;
        let has_hardware = hardware.product.is_some()
            || hardware.board.is_some()
            || !hardware.gpus.is_empty()
            || !hardware.batteries.is_empty()
            || !hardware.block_devices.is_empty();
        if has_hardware {
            let _ = writeln!(out, "{}", tr(lang, "硬件", "Hardware"));
            if let Some(product) = &hardware.product {
                let _ = writeln!(out, "  {:<10} {product}", tr(lang, "产品", "Product"));
            }
            if let Some(vendor) = &hardware.vendor {
                let _ = writeln!(out, "  {:<10} {vendor}", tr(lang, "厂商", "Vendor"));
            }
            if let Some(board) = &hardware.board {
                let _ = writeln!(
                    out,
                    "  {:<10} {} {}",
                    tr(lang, "主板", "Board"),
                    sanitize(&hardware.board_vendor.clone().unwrap_or_default()),
                    board
                );
            }
            if let Some(bios) = &hardware.bios_version {
                let _ = writeln!(
                    out,
                    "  {:<10} {} {} {}",
                    "BIOS",
                    sanitize(&hardware.bios_vendor.clone().unwrap_or_default()),
                    bios,
                    sanitize(&hardware.bios_date.clone().unwrap_or_default())
                );
            }
            for gpu in &hardware.gpus {
                let mut metrics = Vec::new();
                if let Some(usage) = gpu.utilization_percent {
                    metrics.push(format!("{usage:.0}%"));
                }
                if let (Some(used), Some(total)) = (gpu.memory_used_bytes, gpu.memory_total_bytes) {
                    metrics.push(format!(
                        "{}/{}",
                        util::human_bytes(used),
                        util::human_bytes(total)
                    ));
                }
                if let Some(temp) = gpu.temperature_c {
                    metrics.push(format!("{temp:.0} °C"));
                }
                if let Some(power) = gpu.power_w {
                    metrics.push(format!("{power:.0} W"));
                }
                let _ = writeln!(
                    out,
                    "  {:<10} {} {} {}",
                    "GPU",
                    util::truncate_width(&gpu.name, 60),
                    if metrics.is_empty() {
                        String::new()
                    } else {
                        format!("· {}", metrics.join(" · "))
                    },
                    gpu.driver
                        .as_ref()
                        .map(|driver| format!("[{driver}]"))
                        .unwrap_or_default()
                );
            }
            for battery in &hardware.batteries {
                let _ = writeln!(
                    out,
                    "  {:<10} {} {}%  {}  {:.1} W",
                    tr(lang, "电池", "Battery"),
                    battery.name,
                    battery.capacity_percent.unwrap_or(0),
                    sanitize(&battery.status),
                    battery.power_now_w.unwrap_or(0.0)
                );
            }
            for device in &hardware.block_devices {
                let _ = writeln!(
                    out,
                    "  {:<10} {:<12} {:>10}  {} {}",
                    tr(lang, "块设备", "Block"),
                    device.name,
                    util::human_bytes(device.size_bytes),
                    device.model.clone().unwrap_or_default(),
                    match device.rotational {
                        Some(true) => "[HDD]",
                        Some(false) => "[SSD]",
                        None => "",
                    }
                );
            }
            let _ = writeln!(out);
        }
    }

    if !snapshot.warnings.is_empty() {
        let _ = writeln!(out, "{}", tr(lang, "警告", "Warnings"));
        for warning in &snapshot.warnings {
            let _ = writeln!(out, "  ! {warning}");
        }
    }
    out
}

/// Markdown report with tables.
pub fn render_markdown(snapshot: &Snapshot, options: &ReportOptions) -> String {
    let lang = options.lang;
    let mut out = String::new();
    let _ = writeln!(out, "# rtop {}", tr(lang, "系统快照", "system snapshot"));
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "> {} {} · rtop {} · {}",
        tr(lang, "生成于", "generated at"),
        timefmt::format_ts(snapshot.generated_at),
        crate::VERSION,
        sanitize(&snapshot.platform)
    );
    let _ = writeln!(out);

    let host = &snapshot.host;
    let _ = writeln!(out, "## {}", tr(lang, "主机", "Host"));
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "| {} | {} |",
        tr(lang, "项目", "Item"),
        tr(lang, "值", "Value")
    );
    let _ = writeln!(out, "| --- | --- |");
    for (key, value) in [
        (tr(lang, "主机名", "Hostname"), host.hostname.clone()),
        (
            tr(lang, "系统", "OS"),
            format!("{} {}", host.os_name, host.os_version),
        ),
        (tr(lang, "内核", "Kernel"), host.kernel.clone()),
        (tr(lang, "架构", "Arch"), host.arch.clone()),
        (tr(lang, "发行版", "Distro"), host.distribution.clone()),
        (tr(lang, "桌面", "Desktop"), host.desktop.clone()),
        (tr(lang, "用户", "User"), host.user.clone()),
        (tr(lang, "外壳", "Shell"), host.shell.clone()),
        (
            tr(lang, "运行时间", "Uptime"),
            util::human_duration(snapshot.uptime_secs, lang),
        ),
        (
            tr(lang, "启动时间", "Boot time"),
            timefmt::format_ts(snapshot.effective_boot_time()),
        ),
        (tr(lang, "时区", "Timezone"), host.timezone.clone()),
        (
            tr(lang, "焦点窗口", "Focus"),
            snapshot
                .focus
                .as_ref()
                .map(|focus| {
                    format!(
                        "{}{}",
                        focus.label(),
                        focus
                            .pid
                            .map(|pid| format!(" (PID {pid})"))
                            .unwrap_or_default()
                    )
                })
                .unwrap_or_else(|| "—".to_string()),
        ),
    ] {
        let _ = writeln!(out, "| {key} | {} |", util::md_cell(&sanitize(&value)));
    }
    let _ = writeln!(out);

    let cpu = &snapshot.cpu;
    let _ = writeln!(out, "## CPU");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "- {}: {}",
        tr(lang, "型号", "Model"),
        if cpu.model.is_empty() {
            "—"
        } else {
            &cpu.model
        }
    );
    let _ = writeln!(
        out,
        "- {}: {} / {}",
        tr(lang, "物理 / 逻辑核心", "physical / logical cores"),
        cpu.physical_cores,
        cpu.logical_cores
    );
    let _ = writeln!(
        out,
        "- {}: {} · {} MHz",
        tr(lang, "使用率", "Usage"),
        util::format_percent(cpu.usage_percent),
        cpu.frequency_mhz
    );
    if let Some(governor) = &cpu.governor {
        let _ = writeln!(out, "- Governor: {governor}");
    }
    if let Some(temp) = cpu.temperature_c {
        let _ = writeln!(out, "- {}: {temp:.1} °C", tr(lang, "温度", "Temperature"));
    }
    let _ = writeln!(
        out,
        "- {}: `{}`",
        tr(lang, "使用率条", "Usage bar"),
        util::block_bar(cpu.usage_percent, 30)
    );
    let _ = writeln!(out);

    let memory = &snapshot.memory;
    let _ = writeln!(out, "## {}", tr(lang, "内存", "Memory"));
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "| {} | {} |",
        tr(lang, "项目", "Item"),
        tr(lang, "值", "Value")
    );
    let _ = writeln!(out, "| --- | --- |");
    let _ = writeln!(
        out,
        "| {} | {} / {} ({}) |",
        tr(lang, "RAM 使用", "RAM used"),
        util::human_bytes(memory.used_bytes),
        util::human_bytes(memory.total_bytes),
        util::format_percent(memory.used_percent())
    );
    let _ = writeln!(
        out,
        "| {} | {} |",
        tr(lang, "可用", "Available"),
        util::human_bytes(memory.available_bytes)
    );
    if let Some(cached) = memory.cached_bytes {
        let _ = writeln!(
            out,
            "| {} | {} |",
            tr(lang, "缓存", "Cache"),
            util::human_bytes(cached)
        );
    }
    let _ = writeln!(
        out,
        "| Swap | {} / {} |",
        util::human_bytes(memory.swap_used_bytes),
        util::human_bytes(memory.swap_total_bytes)
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "{}: {:.2} / {:.2} / {:.2}",
        tr(lang, "负载", "Load"),
        snapshot.load.one,
        snapshot.load.five,
        snapshot.load.fifteen
    );
    let _ = writeln!(out);

    if !snapshot.disks.is_empty() {
        let _ = writeln!(out, "## {}", tr(lang, "磁盘", "Disks"));
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} |",
            tr(lang, "设备", "Device"),
            tr(lang, "挂载点", "Mount"),
            tr(lang, "文件系统", "FS"),
            tr(lang, "已用", "Used"),
            tr(lang, "总量", "Total"),
            tr(lang, "使用率", "Use%")
        );
        let _ = writeln!(out, "| --- | --- | --- | ---: | ---: | ---: |");
        for disk in &snapshot.disks {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} |",
                util::md_cell(&disk.name),
                util::md_cell(&disk.mount_point),
                util::md_cell(&disk.fs),
                util::human_bytes(disk.used_bytes),
                util::human_bytes(disk.total_bytes),
                util::format_percent(disk.used_percent())
            );
        }
        let _ = writeln!(out);
    }

    if !snapshot.networks.is_empty() {
        let _ = writeln!(out, "## {}", tr(lang, "网络", "Network"));
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| {} | {} | {} ↓ | {} ↑ | {} | {} |",
            tr(lang, "接口", "Interface"),
            tr(lang, "状态", "State"),
            tr(lang, "速率", "Rate"),
            tr(lang, "速率", "Rate"),
            tr(lang, "总量", "Total"),
            tr(lang, "地址", "Addresses")
        );
        let _ = writeln!(out, "| --- | --- | --- | --- | --- | --- |");
        for network in &snapshot.networks {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} / {} | {} |",
                util::md_cell(&network.name),
                network.state,
                util::human_rate(network.received_per_sec),
                util::human_rate(network.transmitted_per_sec),
                util::human_bytes(network.received_bytes),
                util::human_bytes(network.transmitted_bytes),
                util::md_cell(&network.addresses.join(", "))
            );
        }
        let _ = writeln!(out);
    }

    if !snapshot.sensors.is_empty() {
        let _ = writeln!(out, "## {}", tr(lang, "传感器", "Sensors"));
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} |",
            tr(lang, "类型", "Kind"),
            tr(lang, "名称", "Label"),
            tr(lang, "值", "Value"),
            tr(lang, "来源", "Source")
        );
        let _ = writeln!(out, "| --- | --- | ---: | --- |");
        for sensor in &snapshot.sensors {
            let _ = writeln!(
                out,
                "| {} | {} | {:.1} {} | {} |",
                sensor.kind.label(lang),
                util::md_cell(&sensor.label),
                sensor.value,
                sensor.unit,
                util::md_cell(&sensor.source)
            );
        }
        let _ = writeln!(out);
    }

    let _ = writeln!(
        out,
        "## {} Top {}",
        tr(lang, "进程", "Processes"),
        options.process_limit
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "| PID | {} | CPU% | {} | RSS | {} |",
        tr(lang, "用户", "User"),
        tr(lang, "内存", "Memory"),
        tr(lang, "命令", "Command")
    );
    let _ = writeln!(out, "| ---: | --- | ---: | ---: | ---: | --- |");
    for process in snapshot.top_processes(options.process_limit) {
        let _ = writeln!(
            out,
            "| {} | {} | {:.1} | {:.1}% | {} | {} |",
            process.pid,
            util::md_cell(process.user.as_deref().unwrap_or("—")),
            util::finite(process.cpu_percent),
            process.mem_percent(snapshot.total_memory()),
            util::human_bytes(process.memory_bytes),
            util::md_cell(process.command_line())
        );
    }
    let _ = writeln!(out);

    if options.include_services && !snapshot.services.is_empty() {
        let _ = writeln!(out, "## {}", tr(lang, "服务", "Services"));
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            tr(lang, "名称", "Name"),
            tr(lang, "作用域", "Scope"),
            tr(lang, "状态", "Active"),
            tr(lang, "子状态", "Sub"),
            tr(lang, "开机自启", "Enabled")
        );
        let _ = writeln!(out, "| --- | --- | --- | --- | --- |");
        for service in snapshot.services.iter().filter(|s| s.is_active()).take(30) {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                util::md_cell(&service.name),
                service.scope.label(lang),
                service.active_state,
                service.sub_state,
                util::md_cell(service.enabled_label())
            );
        }
        let _ = writeln!(out);
    }

    if options.include_hardware {
        let hardware = &snapshot.hardware;
        if hardware.product.is_some() || !hardware.gpus.is_empty() || !hardware.batteries.is_empty()
        {
            let _ = writeln!(out, "## {}", tr(lang, "硬件", "Hardware"));
            let _ = writeln!(out);
            if let Some(product) = &hardware.product {
                let _ = writeln!(
                    out,
                    "- {}: {}",
                    tr(lang, "产品", "Product"),
                    util::md_cell(product)
                );
            }
            if let Some(board) = &hardware.board {
                let _ = writeln!(
                    out,
                    "- {}: {} {}",
                    tr(lang, "主板", "Board"),
                    hardware.board_vendor.as_deref().unwrap_or(""),
                    util::md_cell(board)
                );
            }
            if let Some(bios) = &hardware.bios_version {
                let _ = writeln!(out, "- BIOS: {}", util::md_cell(bios));
            }
            for gpu in &hardware.gpus {
                let mut metrics = Vec::new();
                if let Some(usage) = gpu.utilization_percent {
                    metrics.push(format!("{usage:.0}%"));
                }
                if let (Some(used), Some(total)) = (gpu.memory_used_bytes, gpu.memory_total_bytes) {
                    metrics.push(format!(
                        "{}/{}",
                        util::human_bytes(used),
                        util::human_bytes(total)
                    ));
                }
                if let Some(temp) = gpu.temperature_c {
                    metrics.push(format!("{temp:.0} °C"));
                }
                let _ = writeln!(
                    out,
                    "- GPU: {}{}",
                    util::md_cell(&gpu.name),
                    if metrics.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", metrics.join(" · "))
                    }
                );
            }
            for battery in &hardware.batteries {
                let _ = writeln!(
                    out,
                    "- {} {}: {}% ({})",
                    tr(lang, "电池", "Battery"),
                    battery.name,
                    battery.capacity_percent.unwrap_or(0),
                    battery.status
                );
            }
        }
    }

    if !snapshot.warnings.is_empty() {
        let _ = writeln!(out, "## {}", tr(lang, "警告", "Warnings"));
        let _ = writeln!(out);
        for warning in &snapshot.warnings {
            let _ = writeln!(out, "- {}", util::md_cell(warning));
        }
    }
    out
}

/// One-line platform summary used by \`rtop doctor\` and logs.
pub fn summary_line(snapshot: &Snapshot, lang: Lang) -> String {
    format!(
        "{} · {} {} · CPU {} · {} {} · {} {}",
        snapshot.host.hostname,
        snapshot.host.os_name,
        snapshot.cpu.logical_cores,
        util::format_percent(snapshot.cpu.usage_percent),
        tr(lang, "内存", "memory"),
        util::format_percent(snapshot.memory.used_percent()),
        tr(lang, "运行", "up"),
        util::human_duration(snapshot.uptime_secs, lang)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiskInfo, ProcessInfo, Sensor, SensorKind, ServiceInfo, Snapshot};

    fn fixture() -> Snapshot {
        let mut snapshot = Snapshot::new();
        snapshot.generated_at = 1_700_000_000;
        snapshot.uptime_secs = 90_061;
        snapshot.host.hostname = "testhost".into();
        snapshot.host.os_name = "Linux".into();
        snapshot.host.os_version = "Arch Linux".into();
        snapshot.host.kernel = "6.12.1".into();
        snapshot.host.timezone = "UTC+08:00".into();
        snapshot.host.user = "alice".into();
        snapshot.cpu.model = "Test CPU".into();
        snapshot.cpu.physical_cores = 2;
        snapshot.cpu.logical_cores = 4;
        snapshot.cpu.usage_percent = 42.5;
        snapshot.cpu.frequency_mhz = 3_600;
        snapshot.memory.total_bytes = 16 * 1024 * 1024 * 1024;
        snapshot.memory.used_bytes = 4 * 1024 * 1024 * 1024;
        snapshot.memory.available_bytes = 12 * 1024 * 1024 * 1024;
        snapshot.disks.push(DiskInfo {
            name: "nvme0n1p2".into(),
            mount_point: "/".into(),
            fs: "ext4".into(),
            total_bytes: 500 * 1024 * 1024 * 1024,
            used_bytes: 125 * 1024 * 1024 * 1024,
            available_bytes: 375 * 1024 * 1024 * 1024,
            ..Default::default()
        });
        snapshot.sensors.push(Sensor {
            id: "coretemp:temp1".into(),
            label: "Package id 0".into(),
            kind: SensorKind::Temperature,
            value: 45.0,
            unit: "°C".into(),
            ..Default::default()
        });
        snapshot.processes.push(ProcessInfo {
            pid: 42,
            name: "firefox".into(),
            user: Some("alice".into()),
            cmd: "firefox --private-window".into(),
            cpu_percent: 12.5,
            memory_bytes: 512 * 1024 * 1024,
            ..Default::default()
        });
        snapshot.services.push(ServiceInfo {
            name: "sshd".into(),
            description: "OpenSSH Daemon".into(),
            active_state: "active".into(),
            sub_state: "running".into(),
            unit_file_state: Some("enabled".into()),
            ..Default::default()
        });
        snapshot
    }

    #[test]
    fn chinese_text_report_contains_the_essentials() {
        let text = render_text(&fixture(), &ReportOptions::default());
        assert!(text.contains("系统快照"));
        assert!(text.contains("主机"));
        assert!(text.contains("testhost"));
        assert!(text.contains("Test CPU"));
        assert!(text.contains("16.0 GiB"));
        assert!(text.contains("firefox"));
        assert!(text.contains("sshd"));
        assert!(!text.contains("NaN"));
    }

    #[test]
    fn english_text_report_is_english() {
        let options = ReportOptions {
            lang: Lang::En,
            ..Default::default()
        };
        let text = render_text(&fixture(), &options);
        assert!(text.contains("System snapshot"));
        assert!(text.contains("Host"));
        assert!(text.contains("Processes"));
        assert!(text.contains("Sensors"));
        assert!(!text.contains("主机"));
        assert!(text.contains("1d 1h"));
    }

    #[test]
    fn markdown_reports_are_valid_in_both_languages() {
        let zh = render_markdown(&fixture(), &ReportOptions::default());
        assert!(zh.starts_with("# rtop 系统快照"));
        assert!(zh.contains("| 项目 | 值 |"));
        assert!(zh.contains("| PID |"));
        let en = render_markdown(
            &fixture(),
            &ReportOptions {
                lang: Lang::En,
                ..Default::default()
            },
        );
        assert!(en.starts_with("# rtop system snapshot"));
        assert!(en.contains("| Item | Value |"));
        assert!(en.contains("| User |"));
        assert!(en.contains("firefox"));
    }

    #[test]
    fn summary_is_one_line() {
        let summary = summary_line(&fixture(), Lang::En);
        assert!(summary.contains("testhost"));
        assert!(!summary.contains('\n'));
    }

    #[test]
    fn empty_snapshot_renders_without_panicking() {
        let snapshot = Snapshot::new();
        for lang in [Lang::Zh, Lang::En] {
            let options = ReportOptions {
                lang,
                ..Default::default()
            };
            let text = render_text(&snapshot, &options);
            assert!(text.contains("rtop"));
            let markdown = render_markdown(&snapshot, &options);
            assert!(markdown.contains("# rtop"));
        }
    }
}
