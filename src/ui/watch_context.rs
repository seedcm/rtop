//! Context strip shown under Disks/Network/Services/Hardware while a process
//! is being watched. Reuses the persistent watch activity sampler.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::activity::{ActivityKind, ActivityMonitor};
use crate::app::{App, PaneFocus};
use crate::i18n::tr;
use crate::model::Section;
use crate::{timefmt, util};

use super::theme::Theme;
use super::{pane_title, panel};

pub fn draw(frame: &mut Frame, area: Rect, app: &App, section: Section) {
    let Some(activity) = app.watch_activity.as_ref() else {
        return;
    };
    let theme = Theme::new(app.dark);
    let lang = app.lang;
    let title = match section {
        Section::Disks => format!(
            "{} · PID {} {}",
            tr(lang, "监视文件活动", "watched file activity"),
            activity.target_pid,
            util::truncate_width(&activity.target_name, 24)
        ),
        Section::Network => format!(
            "{} · PID {} {}",
            tr(lang, "监视网络连接", "watched network"),
            activity.target_pid,
            util::truncate_width(&activity.target_name, 24)
        ),
        Section::Services => format!(
            "{} · PID {} {}",
            tr(lang, "监视服务上下文", "watched services"),
            activity.target_pid,
            util::truncate_width(&activity.target_name, 24)
        ),
        Section::Hardware => format!(
            "{} · PID {} {}",
            tr(lang, "进程硬件上下文", "watched hardware context"),
            activity.target_pid,
            util::truncate_width(&activity.target_name, 24)
        ),
        _ => tr(lang, "监视上下文", "watch context").to_string(),
    };
    let block = panel(pane_title(app, PaneFocus::Context, title), &theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let width = inner.width.saturating_sub(1) as usize;
    let max = inner.height as usize;
    let lines = match section {
        Section::Disks => disk_lines(activity, app, width, max, &theme),
        Section::Network => network_lines(activity, width, max, &theme),
        Section::Services => service_lines(activity, width, max, &theme),
        Section::Hardware => hardware_lines(activity, app, width, max, &theme),
        _ => Vec::new(),
    };
    frame.render_widget(
        Paragraph::new(lines).scroll((app.context_scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

fn disk_lines(
    activity: &ActivityMonitor,
    app: &App,
    width: usize,
    max: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let lang = app.lang;
    let mut lines = Vec::new();
    let mut files = activity.active_files.clone();
    files.sort_by_key(|(_, access)| std::cmp::Reverse(*access));
    for (path, access) in files.iter().take(3) {
        let op = match access {
            1 => "W",
            2 => "RW",
            _ => "R",
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{op:<2} "), theme.warn_style()),
            Span::styled(
                util::truncate_width(path, width.saturating_sub(4)),
                theme.text_style(),
            ),
        ]));
        if lines.len() >= max {
            return lines;
        }
    }
    for event in activity
        .events
        .iter()
        .filter(|event| {
            matches!(
                event.kind,
                ActivityKind::FileOpen | ActivityKind::FileWrite | ActivityKind::FileClose
            )
        })
        .take(max.saturating_sub(lines.len()))
    {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", timefmt::format_clock(event.at)),
                theme.muted_style(),
            ),
            Span::styled(
                util::truncate_width(&event.detail, width.saturating_sub(10)),
                match event.kind {
                    ActivityKind::FileWrite => theme.warn_style(),
                    ActivityKind::FileClose => theme.muted_style(),
                    _ => theme.info_style(),
                },
            ),
        ]));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            tr(
                lang,
                "尚无文件事件；深度审计（活动面板 D）可补充 open/read/write",
                "No file events yet; deep audit (D in activity) adds open/read/write",
            ),
            theme.muted_style(),
        )));
    }
    lines
}

fn network_lines(
    activity: &ActivityMonitor,
    width: usize,
    max: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for connection in &activity.current_connections {
        let key = format!(
            "{}|{}|{}|{}",
            connection.protocol, connection.local, connection.remote, connection.state
        );
        if !seen.insert(key) {
            continue;
        }
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", connection.protocol.to_uppercase()),
                theme.info_style(),
            ),
            Span::styled(
                util::truncate_width(
                    format!(
                        "{} → {} [{}]",
                        connection.local, connection.remote, connection.state
                    ),
                    width.saturating_sub(6),
                ),
                theme.text_style(),
            ),
        ]));
        if lines.len() >= max {
            return lines;
        }
    }
    if lines.is_empty() {
        for event in activity
            .events
            .iter()
            .filter(|event| event.kind == ActivityKind::Network)
            .take(max)
        {
            lines.push(Line::from(Span::styled(
                util::truncate_width(&event.detail, width),
                theme.muted_style(),
            )));
        }
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled("—", theme.muted_style())));
    }
    lines
}

fn service_lines(
    activity: &ActivityMonitor,
    width: usize,
    max: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let units = cgroup_units(activity.target_pid);
    for unit in units.iter().take(max) {
        lines.push(Line::from(vec![
            Span::styled("unit ", theme.info_style()),
            Span::styled(
                util::truncate_width(unit, width.saturating_sub(5)),
                theme.text_style(),
            ),
        ]));
    }
    for event in activity
        .events
        .iter()
        .filter(|event| event.kind == ActivityKind::Service)
        .take(max.saturating_sub(lines.len()))
    {
        lines.push(Line::from(Span::styled(
            util::truncate_width(&event.detail, width),
            theme.warn_style(),
        )));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled("—", theme.muted_style())));
    }
    lines
}

fn hardware_lines(
    activity: &ActivityMonitor,
    app: &App,
    width: usize,
    max: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let process = app.snapshot.process(activity.target_pid);
    if let Some(process) = process {
        lines.push(Line::from(Span::styled(
            util::truncate_width(
                format!(
                    "CPU {:.1}% · RSS {} · threads {}",
                    process.cpu_percent,
                    util::human_bytes(process.memory_bytes),
                    process.threads.unwrap_or(0)
                ),
                width,
            ),
            theme.text_style(),
        )));
    }
    let mut pids = vec![activity.target_pid];
    pids.extend(app.related_pids(activity.target_pid));
    let mut gpu_set = std::collections::BTreeSet::new();
    for pid in pids {
        gpu_set.extend(crate::collect::process_gpu_pci(pid));
    }
    let gpus: Vec<String> = gpu_set.into_iter().collect();
    if !gpus.is_empty() {
        let names: Vec<String> = app
            .snapshot
            .hardware
            .gpus
            .iter()
            .filter(|gpu| {
                gpu.pci_address
                    .as_ref()
                    .is_some_and(|address| gpus.iter().any(|pci| pci == address))
            })
            .map(|gpu| gpu.name.clone())
            .collect();
        lines.push(Line::from(Span::styled(
            util::truncate_width(format!("GPU {}", names.join(", ")), width),
            theme.info_style(),
        )));
    }
    let mut mounts = std::collections::BTreeSet::new();
    for (path, _) in &activity.active_files {
        for disk in app
            .snapshot
            .disks
            .iter()
            .filter(|disk| !disk.mount_point.is_empty())
        {
            if path.starts_with(&disk.mount_point) {
                mounts.insert(disk.mount_point.clone());
            }
        }
    }
    if !mounts.is_empty() {
        lines.push(Line::from(Span::styled(
            util::truncate_width(
                format!(
                    "mounts {}",
                    mounts.into_iter().collect::<Vec<_>>().join(", ")
                ),
                width,
            ),
            theme.muted_style(),
        )));
    }
    let interfaces: std::collections::BTreeSet<String> = activity
        .current_connections
        .iter()
        .filter_map(|connection| {
            connection
                .local
                .rsplit_once(':')
                .map(|(host, _)| host.to_string())
        })
        .collect();
    if !interfaces.is_empty() {
        lines.push(Line::from(Span::styled(
            util::truncate_width(
                format!(
                    "net {}",
                    interfaces.into_iter().collect::<Vec<_>>().join(", ")
                ),
                width,
            ),
            theme.muted_style(),
        )));
    }
    if lines.len() > max {
        lines.truncate(max);
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled("—", theme.muted_style())));
    }
    lines
}

fn cgroup_units(pid: u32) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/cgroup")) else {
        return Vec::new();
    };
    parse_cgroup_units(&text)
}

fn parse_cgroup_units(text: &str) -> Vec<String> {
    let mut units = Vec::new();
    for line in text.lines() {
        let Some(path) = line.split(':').nth(2) else {
            continue;
        };
        for segment in path.split('/').rev() {
            if (segment.ends_with(".service") || segment.ends_with(".scope"))
                && !units.iter().any(|unit| unit == segment)
            {
                units.push(segment.to_string());
            }
        }
    }
    units
}

#[cfg(test)]
mod tests {
    use super::parse_cgroup_units;

    #[test]
    fn cgroup_units_finds_service_and_scope() {
        let text =
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-firefox@42.service
";
        assert_eq!(
            parse_cgroup_units(text),
            vec![
                "app-firefox@42.service".to_string(),
                "user@1000.service".to_string()
            ]
        );
    }
}
