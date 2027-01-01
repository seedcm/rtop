//! Help, command palette, filter, action menu, confirm, export and text popups.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Wrap};

use crate::app::App;
use crate::commands;
use crate::export::ExportFormat;
use crate::i18n::tr;
use crate::util;

use super::panel;
use super::theme::Theme;

fn popup(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width.saturating_sub(2)).max(20);
    let height = height.min(area.height.saturating_sub(2)).max(6);
    Rect::new(
        area.x + (area.width.saturating_sub(width)) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    )
}

fn bottom_sheet(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width.saturating_sub(2)).max(20);
    let height = height.min(area.height.saturating_sub(2)).max(6);
    Rect::new(
        area.x + (area.width.saturating_sub(width)) / 2,
        area.y + area.height.saturating_sub(height + 1),
        width,
        height,
    )
}

pub fn help(frame: &mut Frame, app: &App) {
    let theme = Theme::new(app.dark);
    let area = popup(frame.area(), 96, 34);
    frame.render_widget(Clear, area);
    let block = panel(
        tr(app.lang, "帮助 · 按键与命令", "Help · keys and commands"),
        &theme,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = help_lines(app, &theme);
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((app.help_scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

fn help_lines(app: &App, theme: &Theme) -> Vec<Line<'static>> {
    let lang = app.lang;
    let mut lines = Vec::new();
    add_section(
        &mut lines,
        tr(lang, "全局", "Global"),
        &[
            ("? / F1", tr(lang, "打开本帮助", "open this help")),
            (
                ":",
                tr(
                    lang,
                    "命令面板（带说明与补全）",
                    "command palette with help and completion",
                ),
            ),
            (
                "L",
                tr(lang, "切换中文 / English", "switch Chinese / English"),
            ),
            (
                "T",
                tr(lang, "切换深色 / 浅色主题", "toggle dark / light theme"),
            ),
            (
                "p",
                tr(lang, "暂停 / 继续刷新", "pause / resume refreshing"),
            ),
            ("r", tr(lang, "立即刷新", "refresh now")),
            (
                "o",
                tr(
                    lang,
                    "管理所有 rtop 实例（暂停/最小化/关闭）",
                    "manage all rtop instances (pause/minimize/close)",
                ),
            ),
            (
                "+ / -",
                tr(lang, "加快 / 放慢刷新", "faster / slower refresh"),
            ),
            ("e", tr(lang, "导出当前快照", "export the current snapshot")),
            ("q / Ctrl+C", tr(lang, "退出", "quit")),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(lang, "分区", "Sections"),
        &[
            ("1-7", tr(lang, "直接切换分区", "jump to a section")),
            (
                "Tab / Shift+Tab",
                tr(
                    lang,
                    "列表 / 详情 / 上下文窗格切换（文件对照除外）",
                    "switch list/details/context panes (file comparison excluded)",
                ),
            ),
            (
                "← / →",
                tr(
                    lang,
                    "切换模块；详情打开时调整详情宽度",
                    "switch sections; resize the open detail page",
                ),
            ),
            ("1", tr(lang, "概览", "overview")),
            ("2", tr(lang, "进程", "processes")),
            ("3", tr(lang, "磁盘", "disks")),
            ("4", tr(lang, "网络", "network")),
            ("5", tr(lang, "传感器", "sensors")),
            ("6", tr(lang, "服务", "services")),
            ("7", tr(lang, "硬件", "hardware")),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(lang, "列表", "Lists"),
        &[
            ("↑↓ / j k", tr(lang, "移动选择", "move selection")),
            ("g / G", tr(lang, "跳到开头 / 结尾", "jump to start / end")),
            ("PgUp/PgDn", tr(lang, "翻页", "page up / down")),
            (
                "/",
                tr(
                    lang,
                    "搜索/过滤（进程/服务/网络活动）",
                    "search/filter (processes/services/network activity)",
                ),
            ),
            (
                "c / Esc",
                tr(
                    lang,
                    "清除搜索/过滤 · 关闭详情",
                    "clear filter · close details",
                ),
            ),
            (
                "s / v",
                tr(
                    lang,
                    "切换排序字段 / 方向（进程或网络活动）",
                    "cycle sort field / direction (processes or network activity)",
                ),
            ),
            (
                "Enter",
                tr(
                    lang,
                    "打开动作详情；↑↓ 选择动作，Enter 执行",
                    "open action details; ↑↓ select, Enter run",
                ),
            ),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(
            lang,
            "内存编辑（锁定进程）",
            "Memory editor (locked process)",
        ),
        &[
            (
                "m",
                tr(
                    lang,
                    "打开内存工作区（映射/扫描/结果/修改表/Hex）",
                    "open the memory workspace (maps/scans/results/table/hex)",
                ),
            ),
            ("1-5", tr(lang, "切换内存页", "switch memory pages")),
            (
                "P",
                tr(
                    lang,
                    "设置 helper 的 CAP_SYS_PTRACE（一次性）",
                    "grant the helper CAP_SYS_PTRACE (one-time)",
                ),
            ),
            (
                "写入",
                tr(
                    lang,
                    "内存写入立即生效，错误地址可能导致进程崩溃",
                    "memory writes are immediate; a wrong address can crash the process",
                ),
            ),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(lang, "锁定面板", "Locked panel"),
        &[
            (
                "SUPER+ALT+R",
                tr(
                    lang,
                    "捕获当前焦点进程并打开新的锁定面板",
                    "capture the focused process and open a new locked panel",
                ),
            ),
            (
                "← / →",
                tr(
                    lang,
                    "切换模块；详情打开时调整详情宽度",
                    "switch sections; resize the open detail page",
                ),
            ),
            (
                "锁定后",
                tr(
                    lang,
                    "进程、磁盘、网络、服务按该 PID 收敛；传感器与硬件显示其宿主上下文",
                    "processes, disks, network and services are scoped to the PID; sensors and hardware show its host context",
                ),
            ),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(lang, "进程与服务", "Processes & services"),
        &[
            (
                "x",
                tr(
                    lang,
                    "打开操作菜单（含说明）",
                    "open the guided action menu",
                ),
            ),
            (
                "w",
                tr(
                    lang,
                    "开关选中进程的监视",
                    "toggle watching the selected process",
                ),
            ),
            (
                "W",
                tr(
                    lang,
                    "打开/聚焦锁定监视进程的弹窗",
                    "open/focus the locked watched-process popup",
                ),
            ),
            (
                "a",
                tr(lang, "进入窗口所属应用视图", "enter the app process view"),
            ),
            (
                "f",
                tr(
                    lang,
                    "跟随焦点窗口并打开监视小窗",
                    "follow the focused window and open the watch window",
                ),
            ),
            (
                "Enter",
                tr(lang, "显示进程/服务详情", "show process/service details"),
            ),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(lang, "活动、审计与文件", "Activity, audit & files"),
        &[
            (
                "A",
                tr(
                    lang,
                    "锁定/监视进程的活动记录",
                    "activity log for the locked/watched process",
                ),
            ),
            (
                "D / N / E",
                tr(
                    lang,
                    "活动内启动深度文件审计 / 网络抓包 / eBPF",
                    "inside activity: deep file audit / network capture / eBPF",
                ),
            ),
            (
                "i / O",
                tr(
                    lang,
                    "文件操作详情 / 新窗口打开选中路径",
                    "file operation details / open path in a new window",
                ),
            ),
            (
                "F",
                tr(
                    lang,
                    "在磁盘/硬件分区打开文件浏览器",
                    "open the file browser from disks/hardware",
                ),
            ),
            (
                "Y",
                tr(
                    lang,
                    "打开权限中心（sudo/polkit/helper 能力）",
                    "open the privilege center (sudo/polkit/helper capability)",
                ),
            ),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(lang, "网络活动", "Network activity"),
        &[
            (
                "Tab",
                tr(
                    lang,
                    "从接口列表切到网络活动层",
                    "switch from interfaces to network activity",
                ),
            ),
            (
                "/ c s v",
                tr(
                    lang,
                    "过滤 / 清空 / 排序字段 / 反向",
                    "filter / clear / sort field / reverse",
                ),
            ),
            (
                "Enter / x / Esc",
                tr(
                    lang,
                    "打开活动详情 / 活动操作菜单 / 退出详情",
                    "open activity details / activity actions / leave details",
                ),
            ),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(lang, "硬件与磁盘", "Hardware & disks"),
        &[
            (
                "x",
                tr(
                    lang,
                    "在硬件分区打开磁盘操作菜单",
                    "open disk actions in the hardware section",
                ),
            ),
            (
                "mount",
                tr(
                    lang,
                    "挂载选中的磁盘/分区（udisks）",
                    "mount the selected device (udisks)",
                ),
            ),
            (
                "format",
                tr(
                    lang,
                    "格式化（仅可移动、未挂载、非系统盘）",
                    "format (removable, unmounted, non-system only)",
                ),
            ),
            (
                "dd",
                tr(
                    lang,
                    "选择 ISO/IMG 后在新终端用 sudo 写入",
                    "write an ISO/IMG with sudo in a new terminal",
                ),
            ),
            (
                "F",
                tr(
                    lang,
                    "打开选中挂载点的文件浏览器",
                    "open the file browser at the selected mountpoint",
                ),
            ),
            (
                ":disk list",
                tr(
                    lang,
                    "查看全部设备与命令用法",
                    "list devices and command usage",
                ),
            ),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(
            lang,
            "命令面板（输入 : 后执行）",
            "Command palette (after :)",
        ),
        &[],
        theme,
    );
    for entry in commands::COMMANDS {
        lines.push(Line::from(vec![
            Span::styled(format!("  {:<34}", entry.usage), theme.accent_style()),
            Span::styled(
                tr(lang, entry.summary_zh, entry.summary_en),
                theme.text_style(),
            ),
        ]));
    }
    add_section(
        &mut lines,
        tr(lang, "鼠标", "Mouse"),
        &[
            ("单击分区", tr(lang, "切换分区", "switch section")),
            (
                "单击行",
                tr(
                    lang,
                    "选择；再次单击打开详情",
                    "select; click again for details",
                ),
            ),
            ("滚轮", tr(lang, "上下移动选择", "scroll the selection")),
        ],
        theme,
    );
    add_section(
        &mut lines,
        tr(lang, "安全与权限", "Safety & permissions"),
        &[
            (
                tr(lang, "确认", "confirm"),
                tr(
                    lang,
                    "默认所有修改都会二次确认",
                    "all mutations are confirmed by default",
                ),
            ),
            (
                tr(lang, "权限", "privileges"),
                tr(
                    lang,
                    "信号/服务需要同一用户或 root；sysctl 写入需要 root",
                    "signals/services need the same user or root; sysctl writes need root",
                ),
            ),
            (
                tr(lang, "API", "API"),
                tr(
                    lang,
                    "远程操作需要 Bearer 令牌，绑定非回环地址时应配置",
                    "remote actions need a bearer token when bound off loopback",
                ),
            ),
        ],
        theme,
    );
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(lang, "Esc 关闭帮助", "Esc closes help"),
        theme.info_style(),
    )));
    lines
}

fn add_section(
    lines: &mut Vec<Line<'static>>,
    title: &str,
    entries: &[(&str, &str)],
    theme: &Theme,
) {
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!(" {title}"),
        theme.title_style(),
    )));
    for (key, description) in entries {
        lines.push(Line::from(vec![
            Span::styled(format!("  {key:<20}"), theme.accent_style()),
            Span::styled(description.to_string(), theme.text_style()),
        ]));
    }
}

pub fn palette(frame: &mut Frame, app: &App) {
    let theme = Theme::new(app.dark);
    let area = frame.area();
    let height = (area.height.saturating_sub(4)).clamp(8, 15);
    let rect = bottom_sheet(area, 108, height);
    frame.render_widget(Clear, rect);
    let block = panel(tr(app.lang, "命令", "Command"), &theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let suggestions = commands::suggestions(&app.palette_input.value, 8);
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled(": ", theme.accent_style()),
        Span::styled(app.palette_input.display_with_cursor(), theme.text_style()),
    ]));
    lines.push(Line::from(""));
    let selected = app
        .palette_selected
        .min(suggestions.len().saturating_sub(1));
    let start = selected.saturating_sub(5);
    let width = inner.width.saturating_sub(2) as usize;
    for (index, help) in suggestions.iter().enumerate().skip(start).take(7) {
        let style = if index == selected {
            theme.selected_style()
        } else {
            Style::new()
        };
        let text = format!(
            " {:<32} {}",
            help.usage,
            tr(app.lang, help.summary_zh, help.summary_en)
        );
        lines.push(Line::from(Span::styled(
            format!("{:<width$}", util::truncate_width(&text, width)),
            style,
        )));
    }
    lines.push(Line::from(""));
    if suggestions.is_empty() {
        lines.push(Line::from(Span::styled(
            tr(
                app.lang,
                " 未知命令 — 输入命令名查看说明",
                " unknown command - type a command name to see help",
            ),
            theme.warn_style(),
        )));
    }
    lines.push(Line::from(Span::styled(
        tr(
            app.lang,
            " Tab 补全 · Enter 执行 · Esc 关闭",
            " Tab completes · Enter runs · Esc closes",
        ),
        theme.muted_style(),
    )));
    frame.render_widget(Paragraph::new(lines), inner);
}

pub fn filter(frame: &mut Frame, app: &App) {
    let theme = Theme::new(app.dark);
    let area = frame.area();
    let rect = bottom_sheet(area, 76, 3);
    frame.render_widget(Clear, rect);
    let block = panel(tr(app.lang, "搜索 / Search", "Search / 搜索"), &theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("/ ", theme.accent_style()),
            Span::styled(app.filter_input.display_with_cursor(), theme.text_style()),
        ])),
        inner,
    );
}

pub fn action_menu(frame: &mut Frame, app: &App) {
    let theme = Theme::new(app.dark);
    let Some(menu) = &app.menu else {
        return;
    };
    let height = (menu.choices.len() as u16 + 5).min(frame.area().height.saturating_sub(2));
    let area = popup(frame.area(), 78, height);
    frame.render_widget(Clear, area);
    let block = panel(menu.title.clone(), &theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let width = inner.width.saturating_sub(2) as usize;
    let visible = inner.height.saturating_sub(3).max(1) as usize;
    let start = menu.index.saturating_sub(visible.saturating_sub(1));
    for (index, choice) in menu.choices.iter().enumerate().skip(start).take(visible) {
        let style = if index == menu.index {
            theme.selected_style()
        } else {
            Style::new()
        };
        lines.push(Line::from(Span::styled(
            format!(
                " {:<12} {}",
                choice.label,
                util::truncate_width(&choice.description, width.saturating_sub(13))
            ),
            style,
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(
            app.lang,
            " ↑↓ 选择 · Enter 执行 · Esc 关闭",
            " ↑↓ select · Enter run · Esc close",
        ),
        theme.muted_style(),
    )));
    frame.render_widget(Paragraph::new(lines), inner);
}

pub fn confirm(frame: &mut Frame, app: &App) {
    let theme = Theme::new(app.dark);
    let Some(confirm) = &app.confirm else {
        return;
    };
    let area = popup(frame.area(), 84, 14);
    frame.render_widget(Clear, area);
    let block = panel(confirm.action.title.clone(), &theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<Line<'static>> = confirm
        .action
        .body
        .lines()
        .map(|line| Line::from(Span::styled(line.to_string(), theme.text_style())))
        .collect();
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(
            app.lang,
            "y / Enter 确认 · n / Esc 取消",
            "y / Enter confirm · n / Esc cancel",
        ),
        theme.info_style(),
    )));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

pub fn export(frame: &mut Frame, app: &App) {
    let theme = Theme::new(app.dark);
    let area = popup(frame.area(), 68, 11);
    frame.render_widget(Clear, area);
    let block = panel(tr(app.lang, "导出快照", "Export snapshot"), &theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines = Vec::new();
    for (index, format) in ExportFormat::ALL.iter().enumerate() {
        let style = if index == app.export_index {
            theme.selected_style()
        } else {
            Style::new()
        };
        lines.push(Line::from(Span::styled(
            format!(
                " {:<22} {}",
                format.label(app.lang),
                tr(
                    app.lang,
                    match format {
                        ExportFormat::Json => "完整数据，适合程序处理",
                        ExportFormat::Csv => "进程表，适合表格软件",
                        ExportFormat::Markdown => "可粘贴到 issue 的报告",
                        ExportFormat::Text => "终端友好的纯文本报告",
                    },
                    match format {
                        ExportFormat::Json => "complete data for tooling",
                        ExportFormat::Csv => "process table for spreadsheets",
                        ExportFormat::Markdown => "report ready for issues",
                        ExportFormat::Text => "terminal-friendly plain text",
                    },
                )
            ),
            style,
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        util::truncate_width(
            format!(
                " {}: {}",
                tr(app.lang, "目录", "directory"),
                app.config.export_dir().display()
            ),
            inner.width.saturating_sub(2) as usize,
        ),
        theme.muted_style(),
    )));
    lines.push(Line::from(Span::styled(
        tr(
            app.lang,
            " Enter 导出 · ↑↓ 选择格式 · Esc 取消",
            " Enter export · ↑↓ choose format · Esc cancel",
        ),
        theme.info_style(),
    )));
    frame.render_widget(Paragraph::new(lines), inner);
}

pub fn input(frame: &mut Frame, app: &App) {
    let theme = Theme::new(app.dark);
    let area = frame.area();
    let rect = bottom_sheet(area, 88, 4);
    frame.render_widget(Clear, rect);
    let block = panel(app.input_title.clone(), &theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let lines = vec![
        Line::from(vec![
            Span::styled("> ", theme.accent_style()),
            Span::styled(app.input.display_with_cursor(), theme.text_style()),
        ]),
        Line::from(Span::styled(
            if matches!(
                app.input_purpose,
                Some(crate::app::InputPurpose::SaveRecords { .. })
            ) {
                tr(
                    app.lang,
                    " 编辑保存路径后按 Enter；默认已填充应用数据目录",
                    " Edit the save path and press Enter; the app data directory is prefilled",
                )
            } else {
                tr(
                    app.lang,
                    " 输入路径后按 Enter；确认框中再次确认才会执行",
                    " Enter a path, then confirm in the confirmation dialog",
                )
            },
            theme.muted_style(),
        )),
    ];
    frame.render_widget(Paragraph::new(lines), inner);
}

pub fn text_modal(frame: &mut Frame, app: &App) {
    let theme = Theme::new(app.dark);
    let Some(modal) = &app.text_modal else {
        return;
    };
    let area = popup(
        frame.area(),
        (frame.area().width * 85 / 100).max(40),
        (frame.area().height * 80 / 100).max(10),
    );
    frame.render_widget(Clear, area);
    let block = panel(modal.title.clone(), &theme);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<Line<'static>> = modal
        .lines
        .iter()
        .map(|line| {
            Line::from(Span::styled(
                util::truncate_width(line, inner.width.saturating_sub(2) as usize),
                theme.text_style(),
            ))
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            tr(app.lang, "没有数据", "no data"),
            theme.muted_style(),
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        tr(app.lang, " Esc 关闭 · ↑↓ 滚动", " Esc close · ↑↓ scroll"),
        theme.info_style(),
    )));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((modal.scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}
