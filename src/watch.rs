//! Floating focus-watch window: only the process/system/hardware fields the
//! user selected, refreshed continuously.
//!
//! Start it with `rtop watch --follow-focus` or let the TUI open it when
//! focus following is enabled. `[watch] fields` in rtop.toml selects what
//! is shown; `rtop watch --list-fields` lists the keys.

use std::time::{Duration, Instant};

use crossterm::event::{self, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::collect::{CollectOptions, Collector};
use crate::config::Config;
use crate::error::{Error, Result};
use crate::i18n::{Lang, tr};
use crate::model::{GpuInfo, ProcessInfo, Snapshot};
use crate::timefmt;
use crate::tui;
use crate::ui::theme::Theme;
use crate::ui::{bar_spans, panel};
use crate::util;

#[derive(Debug, Clone, Copy)]
pub struct FieldSpec {
    pub key: &'static str,
    pub zh: &'static str,
    pub en: &'static str,
}

pub const FIELDS: &[FieldSpec] = &[
    FieldSpec {
        key: "focus.title",
        zh: "焦点标题",
        en: "Focus title",
    },
    FieldSpec {
        key: "focus.app",
        zh: "焦点应用",
        en: "Focus app",
    },
    FieldSpec {
        key: "focus.class",
        zh: "窗口类名",
        en: "Focus class",
    },
    FieldSpec {
        key: "focus.source",
        zh: "检测来源",
        en: "Focus source",
    },
    FieldSpec {
        key: "process.pid",
        zh: "进程 PID",
        en: "Process PID",
    },
    FieldSpec {
        key: "process.name",
        zh: "进程名称",
        en: "Process name",
    },
    FieldSpec {
        key: "process.user",
        zh: "进程用户",
        en: "Process user",
    },
    FieldSpec {
        key: "process.status",
        zh: "进程状态",
        en: "Process status",
    },
    FieldSpec {
        key: "process.cpu",
        zh: "进程 CPU",
        en: "Process CPU",
    },
    FieldSpec {
        key: "process.mem",
        zh: "进程内存",
        en: "Process memory",
    },
    FieldSpec {
        key: "process.rss",
        zh: "常驻内存",
        en: "RSS",
    },
    FieldSpec {
        key: "process.vsz",
        zh: "虚拟内存",
        en: "Virtual memory",
    },
    FieldSpec {
        key: "process.threads",
        zh: "线程数",
        en: "Threads",
    },
    FieldSpec {
        key: "process.nice",
        zh: "Nice",
        en: "Nice",
    },
    FieldSpec {
        key: "process.parent",
        zh: "父进程",
        en: "Parent PID",
    },
    FieldSpec {
        key: "process.io",
        zh: "磁盘 IO",
        en: "Disk IO",
    },
    FieldSpec {
        key: "process.runtime",
        zh: "运行时长",
        en: "Runtime",
    },
    FieldSpec {
        key: "process.start",
        zh: "启动时间",
        en: "Start time",
    },
    FieldSpec {
        key: "process.cmd",
        zh: "命令行",
        en: "Command line",
    },
    FieldSpec {
        key: "process.exe",
        zh: "可执行文件",
        en: "Executable",
    },
    FieldSpec {
        key: "process.cwd",
        zh: "工作目录",
        en: "Working directory",
    },
    FieldSpec {
        key: "process.path",
        zh: "进程绝对路径",
        en: "Absolute path",
    },
    FieldSpec {
        key: "process.network",
        zh: "网络信息",
        en: "Network",
    },
    FieldSpec {
        key: "system.cpu",
        zh: "系统 CPU",
        en: "System CPU",
    },
    FieldSpec {
        key: "system.mem",
        zh: "系统内存",
        en: "System memory",
    },
    FieldSpec {
        key: "system.swap",
        zh: "系统 Swap",
        en: "System swap",
    },
    FieldSpec {
        key: "system.load",
        zh: "系统负载",
        en: "Load average",
    },
    FieldSpec {
        key: "system.temp",
        zh: "系统温度",
        en: "Temperature",
    },
    FieldSpec {
        key: "system.uptime",
        zh: "运行时长",
        en: "Uptime",
    },
    FieldSpec {
        key: "gpu",
        zh: "GPU 信息",
        en: "GPU",
    },
    FieldSpec {
        key: "battery",
        zh: "电池",
        en: "Battery",
    },
    FieldSpec {
        key: "hardware",
        zh: "硬件型号",
        en: "Hardware",
    },
];

pub fn available_fields() -> &'static [FieldSpec] {
    FIELDS
}

pub fn parse_fields(input: Option<&str>, defaults: &[String]) -> Result<Vec<String>> {
    let Some(input) = input.map(str::trim).filter(|value| !value.is_empty()) else {
        if defaults.is_empty() {
            return Ok(crate::config::default_watch_fields());
        }
        return Ok(defaults.to_vec());
    };
    let mut fields = Vec::new();
    for key in input
        .split([',', ' '])
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        if !FIELDS.iter().any(|spec| spec.key == key) {
            return Err(Error::invalid(format!(
                "unknown watch field {key:?}; run `rtop watch --list-fields`"
            )));
        }
        if !fields.iter().any(|existing| existing == key) {
            fields.push(key.to_string());
        }
    }
    if fields.is_empty() {
        fields = crate::config::default_watch_fields();
    }
    Ok(fields)
}

#[derive(Debug, Clone)]
pub struct WatchOptions {
    pub pid: Option<u32>,
    pub follow_focus: bool,
    pub fields: Vec<String>,
    pub interval_ms: u64,
    pub lang: Lang,
}

struct WatchState {
    config: Config,
    lang: Lang,
    dark: bool,
    fields: Vec<String>,
    snapshot: Snapshot,
    pid: Option<u32>,
    follow: bool,
    paused: bool,
    interval_ms: u64,
    last_refresh: Instant,
    scroll: usize,
    collector: Collector,
    instance: Option<crate::instances::InstanceGuard>,
}

impl WatchState {
    fn refresh(&mut self) {
        let options = CollectOptions {
            processes: true,
            services: false,
            include_kernel_threads: self.config.show_kernel_threads,
            process_limit: self.config.process_limit,
            lang: self.lang,
        };
        let previous_pid = self.pid;
        self.snapshot = self.collector.collect(&options);
        if self.follow {
            // Opening this floating window steals focus; focus::detect ignores
            // rtop's own windows, so keep the last useful target unless the
            // current process really disappeared.
            if let Some(pid) = self.snapshot.focus.as_ref().and_then(|focus| focus.pid) {
                self.pid = Some(pid);
            } else if self
                .pid
                .is_none_or(|pid| self.snapshot.process(pid).is_none())
            {
                self.pid = None;
            }
        }
        if self.pid != previous_pid
            && let Some(instance) = self.instance.as_mut()
        {
            let name = self
                .pid
                .and_then(|pid| self.snapshot.process(pid))
                .map(|process| process.name.clone())
                .unwrap_or_default();
            let title = self
                .pid
                .and_then(|pid| self.snapshot.process(pid))
                .map(|process| process.command_line().to_string())
                .unwrap_or_default();
            instance.set_target(self.pid, name, title);
        }
        self.last_refresh = Instant::now();
    }

    fn focus_label(&self) -> String {
        match &self.snapshot.focus {
            Some(focus) => focus.label(),
            None => tr(self.lang, "未检测到焦点窗口", "no focused window").to_string(),
        }
    }
}

pub fn run(mut config: Config, options: WatchOptions) -> Result<()> {
    config.language = options.lang.code().to_string();
    config.watch.interval_ms = options.interval_ms.clamp(300, 10_000);
    let fields = parse_fields(Some(&options.fields.join(",")), &config.watch.fields)?;
    let mut collector = Collector::new()?;
    collector.warm_up();
    let snapshot = collector.collect(&CollectOptions {
        processes: true,
        services: false,
        include_kernel_threads: config.show_kernel_threads,
        process_limit: config.process_limit,
        lang: options.lang,
    });
    let pid = if options.follow_focus {
        options
            .pid
            .or_else(|| snapshot.focus.as_ref().and_then(|focus| focus.pid))
    } else {
        options.pid
    };
    let mut state = WatchState {
        lang: options.lang,
        dark: config.dark_mode(),
        fields,
        snapshot,
        pid,
        follow: options.follow_focus,
        paused: false,
        interval_ms: config.watch.interval_ms,
        last_refresh: Instant::now(),
        scroll: 0,
        collector,
        config,
        instance: None,
    };
    let target_name = pid
        .and_then(|pid| state.snapshot.process(pid))
        .map(|process| process.name.clone())
        .unwrap_or_default();
    let target_title = pid
        .and_then(|pid| state.snapshot.process(pid))
        .map(|process| process.command_line().to_string())
        .unwrap_or_default();
    state.instance = crate::instances::InstanceGuard::register(
        crate::instances::InstanceKind::Watch,
        pid,
        target_name,
        target_title,
        "rtop watch".to_string(),
    );
    // First sample is already in hand; refresh once more for rates.
    state.last_refresh = Instant::now()
        .checked_sub(Duration::from_millis(state.interval_ms))
        .unwrap_or_else(Instant::now);

    tui::install_panic_hook();
    let mut terminal = tui::setup_terminal()?;
    let result = event_loop(&mut terminal, &mut state);
    tui::restore_terminal();
    result.map_err(Error::Io)
}

fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    state: &mut WatchState,
) -> std::io::Result<()> {
    loop {
        if let Some(command) = state
            .instance
            .as_ref()
            .and_then(|instance| instance.take_command())
        {
            match command {
                crate::instances::InstanceCommand::Pause => {
                    state.paused = true;
                    if let Some(instance) = state.instance.as_mut() {
                        instance.set_paused(true);
                    }
                }
                crate::instances::InstanceCommand::Resume => {
                    state.paused = false;
                    if let Some(instance) = state.instance.as_mut() {
                        instance.set_paused(false);
                    }
                }
                crate::instances::InstanceCommand::Close => break,
            }
        }
        if !state.paused && state.last_refresh.elapsed() >= Duration::from_millis(state.interval_ms)
        {
            state.refresh();
        }
        terminal.draw(|frame| draw(frame, state))?;
        if event::poll(Duration::from_millis(250))? {
            match event::read()? {
                event::Event::Key(key) => {
                    if handle_key(state, key) {
                        break;
                    }
                }
                event::Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
    Ok(())
}

fn handle_key(state: &mut WatchState, key: KeyEvent) -> bool {
    if key.kind == KeyEventKind::Release {
        return false;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
    {
        return true;
    }
    match key.code {
        KeyCode::Char('q') | KeyCode::Char('Q') => return true,
        KeyCode::Char('p') => {
            state.paused = !state.paused;
            if let Some(instance) = state.instance.as_mut() {
                instance.set_paused(state.paused);
            }
        }
        KeyCode::Char('r') => {
            state.refresh();
            state.scroll = 0;
        }
        KeyCode::Char('L') => {
            state.lang = state.lang.toggle();
            state.config.language = state.lang.code().to_string();
        }
        KeyCode::Char('T') => state.dark = !state.dark,
        KeyCode::Char('f') => {
            state.follow = !state.follow;
            if state.follow {
                state.pid = state.snapshot.focus.as_ref().and_then(|focus| focus.pid);
            } else if state.pid.is_none() {
                state.pid = state.snapshot.focus.as_ref().and_then(|focus| focus.pid);
            }
        }
        KeyCode::Char('+') | KeyCode::Char('=') => {
            state.interval_ms = state.interval_ms.saturating_sub(250).max(300)
        }
        KeyCode::Char('-') | KeyCode::Char('_') => {
            state.interval_ms = (state.interval_ms + 250).min(10_000)
        }
        KeyCode::Char('j') | KeyCode::Down => state.scroll = state.scroll.saturating_add(1),
        KeyCode::Char('k') | KeyCode::Up => state.scroll = state.scroll.saturating_sub(1),
        KeyCode::PageDown => state.scroll = state.scroll.saturating_add(10),
        KeyCode::PageUp => state.scroll = state.scroll.saturating_sub(10),
        KeyCode::Char('g') | KeyCode::Home => state.scroll = 0,
        KeyCode::Char('G') | KeyCode::End => state.scroll = state.scroll.saturating_add(1_000),
        _ => {}
    }
    false
}

fn draw(frame: &mut Frame, state: &mut WatchState) {
    let area = frame.area();
    if area.height < 6 || area.width < 36 {
        frame.render_widget(
            Paragraph::new(tr(
                state.lang,
                "窗口太小：请调整监视窗口大小",
                "Window too small: resize the watch window",
            )),
            area,
        );
        return;
    }
    let theme = Theme::new(state.dark);
    let lang = state.lang;
    let title = format!(
        "{} · {}",
        tr(lang, "焦点监视", "Focus watch"),
        util::truncate_width(state.focus_label(), area.width.saturating_sub(20) as usize)
    );
    let block = panel(title, &theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(inner);

    let header = format!(
        "PID {}  ·  {}  ·  {} {}  ·  {}",
        state
            .pid
            .map(|pid| pid.to_string())
            .unwrap_or_else(|| "—".into()),
        if state.follow {
            tr(lang, "跟随焦点", "follow focus")
        } else {
            tr(lang, "固定进程", "fixed process")
        },
        state.fields.len(),
        tr(lang, "项", "fields"),
        if state.paused {
            tr(lang, "已暂停", "paused")
        } else {
            tr(lang, "实时", "live")
        }
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            util::truncate_width(&header, rows[0].width as usize),
            theme.muted_style(),
        )),
        rows[0],
    );

    let process = state
        .pid
        .and_then(|pid| state.snapshot.process(pid))
        .or_else(|| {
            if state.follow {
                state.snapshot.focused_process()
            } else {
                None
            }
        });
    let width = rows[1].width as usize;
    let lines = build_body_lines(
        &state.snapshot,
        process,
        &state.fields,
        state.lang,
        width,
        &theme,
    );
    let visible = rows[1].height as usize;
    let max_scroll = lines.len().saturating_sub(visible);
    state.scroll = state.scroll.min(max_scroll);
    let shown: Vec<Line> = lines.into_iter().skip(state.scroll).take(visible).collect();
    frame.render_widget(Paragraph::new(shown), rows[1]);

    let hints = format!(
        "{}  ·  {}",
        tr(
            lang,
            "p 暂停 · r 刷新 · f 跟随/固定 · L 语言 · T 主题 · q 退出",
            "p pause · r refresh · f follow/fixed · L language · T theme · q quit"
        ),
        timefmt::format_clock(timefmt::now())
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            util::truncate_width(&hints, rows[2].width as usize),
            theme.muted_style(),
        )),
        rows[2],
    );
}

pub fn build_body_lines(
    snapshot: &Snapshot,
    process: Option<&ProcessInfo>,
    fields: &[String],
    lang: Lang,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for key in fields {
        let label = FIELDS
            .iter()
            .find(|spec| spec.key == key)
            .map(|spec| if lang == Lang::Zh { spec.zh } else { spec.en })
            .unwrap_or(key.as_str());
        let mut push = |label: &str, value: String| {
            lines.push(Line::from(vec![
                Span::styled(
                    util::fit_width(&format!("{label} "), 18),
                    theme.muted_style(),
                ),
                Span::styled(
                    util::truncate_width(value, width.saturating_sub(18)),
                    theme.text_style(),
                ),
            ]));
        };
        match key.as_str() {
            "focus.title" => push(
                label,
                snapshot
                    .focus
                    .as_ref()
                    .map(|f| f.title.clone())
                    .unwrap_or_else(|| "—".into()),
            ),
            "focus.app" => push(
                label,
                snapshot
                    .focus
                    .as_ref()
                    .map(|f| f.app.clone())
                    .unwrap_or_else(|| "—".into()),
            ),
            "focus.class" => push(
                label,
                snapshot
                    .focus
                    .as_ref()
                    .map(|f| f.class.clone())
                    .unwrap_or_else(|| "—".into()),
            ),
            "focus.source" => push(
                label,
                snapshot
                    .focus
                    .as_ref()
                    .map(|f| f.source.clone())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.pid" => push(
                label,
                process
                    .map(|p| p.pid.to_string())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.name" => push(
                label,
                process
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.user" => push(
                label,
                process
                    .and_then(|p| p.user.clone())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.status" => push(
                label,
                process
                    .map(|p| p.status.clone())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.cpu" => {
                let value = process.map(|p| p.cpu_percent).unwrap_or(0.0);
                let mut spans = vec![Span::styled(
                    util::fit_width(&format!("{label} "), 18),
                    theme.muted_style(),
                )];
                spans.extend(bar_spans(value, 10, theme));
                spans.push(Span::styled(
                    format!(" {value:.1}%"),
                    Style::new().fg(theme.level(value)),
                ));
                lines.push(Line::from(spans));
            }
            "process.mem" => {
                let value = process
                    .map(|p| p.mem_percent(snapshot.total_memory()))
                    .unwrap_or(0.0);
                let mut spans = vec![Span::styled(
                    util::fit_width(&format!("{label} "), 18),
                    theme.muted_style(),
                )];
                spans.extend(bar_spans(value, 10, theme));
                spans.push(Span::styled(format!(" {value:.1}%"), theme.text_style()));
                lines.push(Line::from(spans));
            }
            "process.rss" => push(
                label,
                process
                    .map(|p| util::human_bytes(p.memory_bytes))
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.vsz" => push(
                label,
                process
                    .map(|p| util::human_bytes(p.virtual_memory_bytes))
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.threads" => push(
                label,
                process
                    .and_then(|p| p.threads)
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.nice" => push(
                label,
                process
                    .and_then(|p| p.nice)
                    .map(util::signed)
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.parent" => push(
                label,
                process
                    .and_then(|p| p.parent_pid)
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.io" => push(
                label,
                process
                    .map(|p| {
                        format!(
                            "{} / {}",
                            util::human_bytes(p.disk_read_bytes),
                            util::human_bytes(p.disk_write_bytes)
                        )
                    })
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.runtime" => push(
                label,
                process
                    .map(|p| util::human_duration(p.run_time_secs, lang))
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.start" => push(
                label,
                process
                    .map(|p| timefmt::format_ts_short(p.start_time))
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.cmd" => push(
                label,
                process
                    .map(|p| p.command_line().to_string())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.exe" => push(
                label,
                process
                    .and_then(|p| p.exe.clone())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.cwd" => push(
                label,
                process
                    .and_then(|p| p.cwd.clone())
                    .unwrap_or_else(|| "—".into()),
            ),
            "process.path" => match process {
                Some(process) => {
                    let exe = absolute_exe(process);
                    let cwd = process.cwd.clone();
                    if exe.is_none() && cwd.is_none() {
                        push(label, "—".into());
                    } else {
                        if let Some(exe) = exe {
                            push(label, format!("EXE {exe}"));
                        }
                        if let Some(cwd) = cwd {
                            push(label, format!("CWD {cwd}"));
                        }
                    }
                }
                None => push(label, "—".into()),
            },
            "process.network" => {
                let Some(process) = process else {
                    push(label, "—".into());
                    continue;
                };
                let rows: Vec<&crate::model::NetworkUsage> = snapshot
                    .network_usage
                    .iter()
                    .filter(|usage| usage.pid == process.pid)
                    .collect();
                if rows.is_empty() {
                    push(
                        label,
                        tr(lang, "无活动网络连接", "no active network connections").to_string(),
                    );
                } else {
                    for (index, usage) in rows.iter().take(8).enumerate() {
                        let first = if index == 0 { label } else { "" };
                        push(
                            first,
                            format!(
                                "{} {}:{} → {}:{}  ↑{} ↓{}  {}",
                                usage.protocol,
                                usage.local,
                                usage.local_port,
                                usage.remote,
                                usage.remote_port,
                                util::human_rate(usage.send_rate),
                                util::human_rate(usage.recv_rate),
                                usage.state
                            ),
                        );
                    }
                    if rows.len() > 8 {
                        push("", format!("+{}", rows.len() - 8));
                    }
                }
            }
            "system.cpu" => {
                let value = snapshot.cpu.usage_percent;
                let mut spans = vec![Span::styled(
                    util::fit_width(&format!("{label} "), 18),
                    theme.muted_style(),
                )];
                spans.extend(bar_spans(value, 10, theme));
                spans.push(Span::styled(
                    format!(" {value:.1}%"),
                    Style::new().fg(theme.level(value)),
                ));
                lines.push(Line::from(spans));
            }
            "system.mem" => {
                let value = snapshot.memory.used_percent();
                let mut spans = vec![Span::styled(
                    util::fit_width(&format!("{label} "), 18),
                    theme.muted_style(),
                )];
                spans.extend(bar_spans(value, 10, theme));
                spans.push(Span::styled(
                    format!(
                        " {value:.1}%  {} / {}",
                        util::human_bytes(snapshot.memory.used_bytes),
                        util::human_bytes(snapshot.memory.total_bytes)
                    ),
                    theme.text_style(),
                ));
                lines.push(Line::from(spans));
            }
            "system.swap" => push(
                label,
                format!(
                    "{} / {}",
                    util::human_bytes(snapshot.memory.swap_used_bytes),
                    util::human_bytes(snapshot.memory.swap_total_bytes)
                ),
            ),
            "system.load" => push(
                label,
                format!(
                    "{:.2} {:.2} {:.2}",
                    snapshot.load.one, snapshot.load.five, snapshot.load.fifteen
                ),
            ),
            "system.temp" => push(
                label,
                snapshot
                    .cpu
                    .temperature_c
                    .map(|t| format!("{t:.1} °C"))
                    .unwrap_or_else(|| "—".into()),
            ),
            "system.uptime" => push(label, util::human_duration(snapshot.uptime_secs, lang)),
            "gpu" => {
                if snapshot.hardware.gpus.is_empty() {
                    push(label, "—".into());
                } else {
                    for gpu in &snapshot.hardware.gpus {
                        lines.push(gpu_line(gpu, theme, width));
                    }
                }
            }
            "battery" => {
                if snapshot.hardware.batteries.is_empty() {
                    push(label, "—".into());
                } else {
                    for battery in &snapshot.hardware.batteries {
                        push(
                            label,
                            format!(
                                "{} {}%  {}  {:.1} W",
                                battery.name,
                                battery.capacity_percent.unwrap_or(0),
                                battery.status,
                                battery.power_now_w.unwrap_or(0.0)
                            ),
                        );
                    }
                }
            }
            "hardware" => push(
                label,
                format!(
                    "{} {} · {}",
                    snapshot.hardware.vendor.clone().unwrap_or_default(),
                    snapshot.hardware.product.clone().unwrap_or_default(),
                    snapshot.hardware.board.clone().unwrap_or_default()
                ),
            ),
            _ => push(label, "—".into()),
        }
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled("—", theme.muted_style())));
    }
    lines
}

fn absolute_exe(process: &ProcessInfo) -> Option<String> {
    let exe = process.exe.clone()?;
    let path = std::path::Path::new(&exe);
    if path.is_absolute() {
        return Some(exe);
    }
    if let Some(cwd) = process.cwd.as_deref() {
        let joined = std::path::Path::new(cwd).join(path);
        if joined.is_absolute() {
            return Some(joined.display().to_string());
        }
    }
    std::fs::canonicalize(path)
        .ok()
        .map(|path| path.display().to_string())
        .or(Some(exe))
}

fn gpu_line(gpu: &GpuInfo, theme: &Theme, width: usize) -> Line<'static> {
    let usage = gpu.utilization_percent.unwrap_or(0.0);
    let mut spans = vec![Span::styled(
        util::fit_width(&format!("{} ", util::truncate_width(&gpu.name, 16)), 18),
        theme.muted_style(),
    )];
    spans.extend(bar_spans(usage, 8, theme));
    let mut meta = vec![format!("{usage:.0}%")];
    if let (Some(used), Some(total)) = (gpu.memory_used_bytes, gpu.memory_total_bytes) {
        meta.push(format!(
            "{} / {}",
            util::human_bytes(used),
            util::human_bytes(total)
        ));
    }
    if let Some(temp) = gpu.temperature_c {
        meta.push(format!("{temp:.0}°C"));
    }
    spans.push(Span::styled(
        format!(
            " {}",
            util::truncate_width(meta.join(" · "), width.saturating_sub(30))
        ),
        theme.text_style(),
    ));
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GpuInfo, NetworkUsage, ProcessInfo, Snapshot};

    fn fixture() -> (Snapshot, ProcessInfo) {
        let mut snapshot = Snapshot::new();
        snapshot.cpu.usage_percent = 20.0;
        snapshot.memory.total_bytes = 1000;
        snapshot.memory.used_bytes = 300;
        let process = ProcessInfo {
            pid: 42,
            name: "firefox".into(),
            cpu_percent: 12.5,
            memory_bytes: 500,
            threads: Some(8),
            ..Default::default()
        };
        snapshot.processes.push(process.clone());
        snapshot.hardware.gpus.push(GpuInfo {
            name: "Test GPU".into(),
            utilization_percent: Some(30.0),
            memory_used_bytes: Some(1024),
            memory_total_bytes: Some(4096),
            temperature_c: Some(50.0),
            ..Default::default()
        });
        (snapshot, process)
    }

    #[test]
    fn body_lines_include_network_and_absolute_path() {
        let (mut snapshot, mut process) = fixture();
        process.exe = Some("/opt/app/bin/demo".into());
        process.cwd = Some("/home/demo/work".into());
        snapshot.network_usage.push(NetworkUsage {
            pid: process.pid,
            process: process.name.clone(),
            protocol: "tcp".into(),
            local: "192.0.2.2".into(),
            local_port: 54321,
            remote: "1.2.3.4".into(),
            remote_ip: "1.2.3.4".into(),
            remote_port: 443,
            state: "ESTAB".into(),
            send_rate: 120.0,
            recv_rate: 340.0,
            ..Default::default()
        });
        let lines = build_body_lines(
            &snapshot,
            Some(&process),
            &["process.path".into(), "process.network".into()],
            Lang::En,
            140,
            &Theme::new(true),
        );
        let text: String = lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains("EXE /opt/app/bin/demo"));
        assert!(text.contains("CWD /home/demo/work"));
        assert!(text.contains("1.2.3.4:443"));
        assert!(text.contains("tcp"));
        assert!(text.contains("54321"));
    }

    #[test]
    fn field_parsing_validates_keys() {
        assert_eq!(
            parse_fields(Some("process.cpu,gpu"), &[]).unwrap(),
            vec!["process.cpu", "gpu"]
        );
        assert!(parse_fields(Some("nope"), &[]).is_err());
        assert_eq!(
            parse_fields(None, &["process.name".to_string()]).unwrap(),
            vec!["process.name"]
        );
        assert!(!parse_fields(None, &[]).unwrap().is_empty());
    }

    #[test]
    fn body_lines_include_selected_values() {
        let (snapshot, process) = fixture();
        let lines = build_body_lines(
            &snapshot,
            Some(&process),
            &[
                "process.name".into(),
                "process.cpu".into(),
                "gpu".into(),
                "system.mem".into(),
            ],
            Lang::En,
            100,
            &Theme::new(true),
        );
        let text: String = lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.as_ref())
            .collect();
        assert!(text.contains("firefox"));
        assert!(text.contains("12.5%"));
        assert!(text.contains("Test GPU"));
        assert!(text.contains("30%"));
        assert!(text.contains("RAM") || text.contains("System memory"));
    }
}
