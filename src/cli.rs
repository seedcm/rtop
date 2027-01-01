//! Command-line interface. All flags have bilingual help; rtop without a
//! subcommand starts the TUI (or prints a report when stdout is not a TTY).

use std::fmt::Write as _;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::VERSION;
use crate::collect::{self, CollectOptions};
use crate::config::Config;
use crate::daemon;
use crate::desktop;
use crate::diskops::{self, Filesystem};
use crate::error::{Error, Result};
use crate::export::{self, ExportFormat};
use crate::focus;
use crate::i18n::{Lang, tr};
use crate::model::{LockedFocus, Section, Snapshot};
use crate::netops;
use crate::partops;
use crate::report::{self, ReportOptions};
use crate::service::{self, UnitOptions};
use crate::tui::{self, TuiOptions};
use crate::util::{self, ProcessSort};
use crate::watch::{self, WatchOptions};

#[derive(Debug, Parser)]
#[command(
    name = "rtop",
    version,
    about = "rtop — 系统信息查看、监视与修改 / human-friendly system monitor",
    long_about = "rtop — 系统信息查看、监视与修改工具 / system information viewer, monitor and modifier\n\n以 top 风格实时查看 CPU、内存、进程、磁盘、网络、传感器、systemd 服务与硬件，\n并可通过指导式快捷键、命令面板、鼠标、CLI 参数和 HTTP API 操作。\nA top-style live view of CPU, memory, processes, disks, network, sensors, systemd\nservices and hardware, with guided keys, a command palette, mouse support, a\nfull CLI and an HTTP API.",
    after_help = "示例 / Examples:\n  rtop                                 启动 TUI / start the TUI\n  rtop info --format json              JSON 快照 / JSON snapshot\n  rtop info --lang en --no-services    英文报告 / English report\n  rtop processes --sort mem -n 20      内存 Top 20 / top 20 by memory\n  rtop export --format markdown -o ~/rtop.md\n  rtop daemon --bind 127.0.0.1:8642 --open\n  rtop service install                 安装 systemd 用户服务 / install a user unit\n  rtop doctor                          环境自检 / environment checks"
)]
pub struct Cli {
    /// 界面语言：auto / zh / en · UI language: auto, zh, en
    #[arg(long, global = true, value_name = "auto|zh|en")]
    pub lang: Option<String>,

    #[command(subcommand)]
    pub command: Option<CliCommand>,
}

#[derive(Debug, Subcommand)]
pub enum CliCommand {
    /// 启动 TUI / start the TUI
    Tui(TuiArgs),
    /// 输出当前系统快照 / print a system snapshot
    Info(InfoArgs),
    /// 列出进程 / list processes
    Processes(ProcessArgs),
    /// 导出快照到文件 / export a snapshot
    Export(ExportArgs),
    /// 启动后台守护与 API / run the background daemon and API
    Daemon(DaemonArgs),
    /// 启动守护并打开网页面板 / open the web dashboard
    Gui(DaemonArgs),
    /// 打开锁定焦点进程的悬浮面板 / open a floating panel locked to the focused process
    Popup(PopupArgs),
    /// 打开焦点监视窗口 / open the focus-watch window
    Watch(WatchArgs),
    /// 安装/检查弹窗快捷键 / install or check the panel shortcut
    Hotkey(HotkeyArgs),
    /// 磁盘列表、挂载、格式化、写入镜像 / disk list, mount, format, dd
    Disk(DiskArgs),
    /// 网络配置、VPN、代理与启停 / network configuration, VPN, proxy, up/down
    Net(NetArgs),
    /// 文件操作（供 sudo 文件管理器调用）/ file operations for the sudo file browser
    File(FileArgs),
    /// 安装/管理 systemd 用户服务 / manage the systemd user unit
    Service(ServiceArgs),
    /// 环境自检 / environment diagnostics
    Doctor,
    /// 配置查看与管理 / inspect and manage configuration
    Config(ConfigArgs),
}

#[derive(Debug, Args)]
pub struct TuiArgs {
    /// 启动分区（例如 processes 或 2）· starting section (name or 1-7)
    #[arg(short, long, value_name = "NAME|1-7")]
    pub section: Option<String>,
    /// 刷新间隔毫秒 / refresh interval in milliseconds
    #[arg(long, value_name = "MS")]
    pub refresh: Option<u64>,
    /// 启动时监视的进程 PID / process pid to watch on start
    #[arg(short, long, value_name = "PID")]
    pub watch: Option<u32>,
    /// 启动文件浏览器并跳转到路径 / start in the file browser at a path
    #[arg(long, value_name = "PATH")]
    pub files: Option<std::path::PathBuf>,
}

#[derive(Debug, Args)]
pub struct PopupArgs {
    /// 启动分区 / starting section
    #[arg(short, long, value_name = "NAME|1-7")]
    pub section: Option<String>,
    /// 切换已有悬浮窗 / toggle the existing floating window
    #[arg(long, conflicts_with = "lock_focus")]
    pub toggle: bool,
    /// 切换当前焦点窗口的面板（最小化/恢复，必要时新建）/ toggle the focused popup (minimize/restore or create)
    #[arg(long)]
    pub toggle_focus: bool,
    /// 锁定当前焦点窗口并打开新面板（可重复）/ capture the focused window and open a new locked panel (repeatable)
    #[arg(long)]
    pub lock_focus: bool,
    /// 内部参数：锁定 PID / internal: locked pid
    #[arg(long, hide = true)]
    pub locked_pid: Option<u32>,
    /// 内部参数：锁定窗口标题 / internal: locked title
    #[arg(long, hide = true)]
    pub locked_title: Option<String>,
    /// 内部参数：锁定窗口应用 / internal: locked app
    #[arg(long, hide = true)]
    pub locked_app: Option<String>,
    /// 内部参数：锁定窗口类名 / internal: locked class
    #[arg(long, hide = true)]
    pub locked_class: Option<String>,
}

#[derive(Debug, Args)]
pub struct WatchArgs {
    /// 固定监视一个 PID / watch a fixed pid
    #[arg(short, long, value_name = "PID")]
    pub pid: Option<u32>,
    /// 跟随焦点窗口（默认）/ follow the focused window (default)
    #[arg(long)]
    pub follow_focus: bool,
    /// 逗号分隔的字段列表 / comma separated field keys
    #[arg(short, long, value_name = "FIELDS")]
    pub fields: Option<String>,
    /// 刷新间隔毫秒 / refresh interval in milliseconds
    #[arg(long, value_name = "MS")]
    pub interval: Option<u64>,
    /// 列出可显示字段 / list available fields
    #[arg(long)]
    pub list_fields: bool,
}

#[derive(Debug, Args)]
pub struct DiskArgs {
    #[command(subcommand)]
    pub command: DiskCmd,
}

#[derive(Debug, Args)]
pub struct FileArgs {
    #[command(subcommand)]
    pub command: FileCmd,
}

#[derive(Debug, Subcommand)]
pub enum FileCmd {
    /// 创建目录 / create a directory
    Mkdir { path: String },
    /// 创建空文件 / create an empty file
    Touch { path: String },
    /// 删除文件或目录 / remove a file or directory
    Rm {
        path: String,
        #[arg(long)]
        yes: bool,
    },
    /// 移动/重命名 / move or rename
    Mv { from: String, to: String },
    /// 修改权限 / change permissions
    Chmod { mode: String, path: String },
}
#[derive(Debug, Args)]
pub struct NetArgs {
    #[command(subcommand)]
    pub command: NetCmd,
}

#[derive(Debug, Subcommand)]
pub enum NetCmd {
    /// 显示接口、VPN、代理详情 / show interface, VPN and proxy details
    Show {
        /// 接口名；留空显示全部 / interface; all when omitted
        interface: Option<String>,
        /// JSON 输出 / JSON output
        #[arg(long)]
        json: bool,
    },
    /// 启用接口 / bring an interface up
    Up { interface: String },
    /// 关闭接口 / take an interface down
    Down { interface: String },
    /// 重启接口 / restart an interface
    Restart { interface: String },
    /// 修改 DNS / change DNS
    Dns { interface: String, servers: String },
    /// 修改 MTU / change MTU
    Mtu { interface: String, mtu: u32 },
    /// 切回 DHCP / switch back to DHCP
    Dhcp { interface: String },
    /// 设置静态 IPv4 / set a static IPv4 address
    Static {
        interface: String,
        address: String,
        gateway: String,
    },
    /// 列出 VPN / list VPN connections
    VpnList,
    /// 启动 VPN / bring a VPN up
    VpnUp { name: String },
    /// 停止 VPN / bring a VPN down
    VpnDown { name: String },
    /// 编辑 VPN 连接 / edit a VPN connection
    VpnEdit { name: String },
    /// 显示代理 / show proxy settings
    ProxyShow,
    /// 设置连接代理 / set a connection proxy
    ProxySet { interface: String, url: String },
    /// 关闭连接代理 / disable a connection proxy
    ProxyOff { interface: String },
    /// 启用 NetworkManager / enable networking
    NetworkingOn,
    /// 关闭 NetworkManager / disable networking
    NetworkingOff,
    /// 显示软件源镜像编辑命令 / show mirror source commands
    Mirror,
    /// 编辑软件源镜像列表 / edit the mirror list
    MirrorEdit,
}

#[derive(Debug, Subcommand)]
pub enum DiskCmd {
    /// 列出磁盘与分区 / list disks and partitions
    List {
        /// JSON 输出 / JSON output
        #[arg(long)]
        json: bool,
    },
    /// 通过 udisks 挂载 / mount through udisks
    Mount {
        /// 设备或挂载点 / device path, name or mountpoint
        device: String,
    },
    /// 卸载设备 / unmount a device
    Unmount {
        /// 设备或挂载点 / device path, name or mountpoint
        device: String,
    },
    /// 格式化设备（危险）/ format a device (destructive)
    Format {
        /// 设备路径或名称 / device path or name
        device: String,
        /// 文件系统 / filesystem: ext4, exfat, vfat, btrfs, xfs, f2fs
        #[arg(short, long, default_value = "ext4")]
        fs: String,
        /// 卷标 / filesystem label
        #[arg(short = 'L', long)]
        label: Option<String>,
        /// 确认执行 / confirm execution
        #[arg(long)]
        yes: bool,
        /// 允许非可移动设备 / allow a non-removable device
        #[arg(long)]
        force: bool,
        /// 只打印命令 / print the command only
        #[arg(long)]
        dry_run: bool,
    },
    /// 用 dd 写入镜像（危险）/ write an image with dd (destructive)
    Dd {
        /// ISO/IMG 镜像 / image file
        image: PathBuf,
        /// 目标设备 / target device
        device: String,
        /// 确认执行 / confirm execution
        #[arg(long)]
        yes: bool,
        /// 允许非可移动设备 / allow a non-removable device
        #[arg(long)]
        force: bool,
        /// 只打印命令 / print the command only
        #[arg(long)]
        dry_run: bool,
    },
    /// 查看分区表 / show the partition table
    Table {
        /// 整盘设备 / whole-disk device
        device: String,
        /// JSON 输出 / JSON output
        #[arg(long)]
        json: bool,
    },
    /// 备份分区表 / back up the partition table
    Backup {
        /// 整盘设备 / whole-disk device
        device: String,
    },
    /// 创建新的分区表（会擦除旧表）/ create a new partition table (destructive)
    NewTable {
        device: String,
        /// gpt 或 msdos / gpt or msdos
        #[arg(long, default_value = "gpt")]
        label: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// 创建分区 / create a partition
    Add {
        device: String,
        /// 起点，例如 1MiB 或 50% / start, e.g. 1MiB or 50%
        start: String,
        /// 终点，例如 100% / end, e.g. 100%
        end: String,
        /// 文件系统提示 / filesystem hint
        #[arg(long)]
        fs_type: Option<String>,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// 删除分区 / delete a partition
    Delete {
        device: String,
        number: u32,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// 调整分区结束位置 / resize a partition
    Resize {
        device: String,
        number: u32,
        /// 新终点 / new end
        end: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// 设置分区标志 / set a partition flag
    Flag {
        device: String,
        number: u32,
        /// esp / boot / msftdata / ...
        flag: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// 设置分区类型 / set a partition type
    Type {
        device: String,
        number: u32,
        /// parted 类型 ID / parted type code
        code: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// 修复 Windows 分区类型/ESP 标志 / repair Windows partition types and ESP
    RepairWindows {
        device: String,
        /// ESP 分区号；默认自动检测 / ESP number; auto-detected by default
        #[arg(long)]
        esp: Option<u32>,
        /// Windows 分区号；默认自动检测 / Windows number; auto-detected by default
        #[arg(long)]
        windows: Option<u32>,
        /// gpt/msdos；默认自动检测 / table type; auto-detected by default
        #[arg(long)]
        table: Option<String>,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// 合并相邻分区（删除后一个并扩展前一个，危险）/ merge adjacent partitions
    Merge {
        device: String,
        keep: u32,
        remove: u32,
        /// 扩展终点 / new end
        end: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// 让内核重新读取分区表 / reload the partition table
    Probe { device: String },
}

#[derive(Debug, Args)]
pub struct HotkeyArgs {
    #[command(subcommand)]
    pub command: HotkeyCmd,
}

#[derive(Debug, Subcommand)]
pub enum HotkeyCmd {
    /// 打印生成的热键/窗口规则配置 / print generated hotkey config
    Print {
        /// 目标桌面 / target desktop
        #[arg(long, value_enum, default_value_t = HotkeyBackend::Omarchy)]
        backend: HotkeyBackend,
    },
    /// 安装到 Omarchy/Hyprland（含备份与校验）/ install with backup + validation
    Install {
        /// 已有冲突时仍然安装 / install even if a key is already bound
        #[arg(long)]
        force: bool,
    },
    /// 移除 rtop 生成的热键与窗口规则 / remove generated bindings
    Uninstall,
    /// 检查与现有快捷键的冲突 / check for conflicts
    Check,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum HotkeyBackend {
    Omarchy,
    Hyprland,
    Sway,
    Sxhkd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum InfoFormat {
    Text,
    Json,
    Markdown,
    Csv,
}

#[derive(Debug, Args)]
pub struct InfoArgs {
    /// 输出格式 / output format
    #[arg(short, long, value_enum, default_value_t = InfoFormat::Text)]
    pub format: InfoFormat,
    /// 不读取 systemd 服务 / skip systemd services
    #[arg(long)]
    pub no_services: bool,
    /// 不输出硬件详情 / skip hardware details
    #[arg(long)]
    pub no_hardware: bool,
    /// 进程列表条数 / number of processes
    #[arg(short = 'n', long, default_value_t = 15, value_name = "N")]
    pub top: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ProcessOutput {
    Table,
    Json,
    Csv,
}

#[derive(Debug, Args)]
pub struct ProcessArgs {
    /// 排序字段 / sort field (cpu, mem, pid, name, user, start)
    #[arg(short, long, default_value = "cpu", value_name = "FIELD")]
    pub sort: String,
    /// 显示条数 / row limit
    #[arg(short = 'l', long, default_value_t = 30, value_name = "N")]
    pub limit: usize,
    /// 过滤字符串 / filter substring
    #[arg(short = 'f', long, value_name = "TEXT")]
    pub filter: Option<String>,
    /// 输出格式 / output format
    #[arg(short = 'o', long, value_enum, default_value_t = ProcessOutput::Table)]
    pub output: ProcessOutput,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    /// 格式 / format: json, csv, markdown, text
    #[arg(short, long, default_value = "json", value_name = "FORMAT")]
    pub format: String,
    /// 输出路径，- 表示标准输出 / output path, - for stdout
    #[arg(short = 'o', long, value_name = "PATH")]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct DaemonArgs {
    /// 监听地址 / listen address (default from config)
    #[arg(short, long, value_name = "ADDR")]
    pub bind: Option<String>,
    /// Bearer 令牌 / bearer token (overrides config)
    #[arg(long, value_name = "TOKEN")]
    pub token: Option<String>,
    /// 启动后打开浏览器 / open the dashboard in a browser
    #[arg(long)]
    pub open: bool,
}

#[derive(Debug, Args)]
pub struct ServiceArgs {
    #[command(subcommand)]
    pub command: ServiceCmd,
}

#[derive(Debug, Subcommand)]
pub enum ServiceCmd {
    /// 安装并启动 systemd 用户服务 / install and start the user service
    Install {
        /// 只打印 unit 文件 / print the unit instead of installing it
        #[arg(long)]
        print: bool,
        /// 守护监听地址 / listen address for the daemon
        #[arg(long, value_name = "ADDR")]
        bind: Option<String>,
    },
    /// 停止并移除用户服务 / stop and remove the user service
    Uninstall,
    /// 查看服务状态 / show service status
    Status,
}

#[derive(Debug, Args)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub command: ConfigCmd,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCmd {
    /// 打印配置文件路径 / print the config file path
    Path,
    /// 打印当前配置 / print the current configuration
    Show,
    /// 写入默认配置 / write a default configuration
    Init {
        /// 覆盖已有文件 / overwrite an existing file
        #[arg(long)]
        force: bool,
    },
    /// 校验配置文件 / validate the config file
    Check,
}

/// Entry point used by main.
pub fn run() -> Result<()> {
    let cli = Cli::parse();
    let config = match Config::load() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("rtop: {error}");
            Config::default()
        }
    };
    let lang = resolve_lang(cli.lang.as_deref(), &config)?;

    match cli.command {
        None => {
            if std::io::stdout().is_terminal() && std::io::stdin().is_terminal() {
                run_tui(
                    config,
                    TuiOptions {
                        lang,
                        ..Default::default()
                    },
                )
            } else {
                print_info(&config, lang, InfoFormat::Text, false, false, 15)
            }
        }
        Some(CliCommand::Tui(args)) => {
            let section = match args.section.as_deref() {
                Some(value) => Some(
                    Section::parse(value)
                        .ok_or_else(|| Error::invalid(format!("unknown section: {value:?}")))?,
                ),
                None => None,
            };
            run_tui(
                config,
                TuiOptions {
                    section,
                    refresh_ms: args.refresh,
                    watch_pid: args.watch,
                    files: args.files,
                    lang,
                    locked: None,
                    instance_kind: crate::instances::InstanceKind::Tui,
                },
            )
        }
        Some(CliCommand::Info(args)) => print_info(
            &config,
            lang,
            args.format,
            args.no_services,
            args.no_hardware,
            args.top,
        ),
        Some(CliCommand::Processes(args)) => print_processes(&config, lang, args),
        Some(CliCommand::Export(args)) => run_export(&config, lang, args),
        Some(CliCommand::Daemon(args)) => run_daemon(config, lang, args, false),
        Some(CliCommand::Gui(args)) => run_daemon(config, lang, args, true),
        Some(CliCommand::Popup(args)) => run_popup(config, lang, args),
        Some(CliCommand::Watch(args)) => run_watch(config, lang, args),
        Some(CliCommand::Hotkey(args)) => run_hotkey(&config, lang, args),
        Some(CliCommand::Disk(args)) => run_disk(&config, lang, args),
        Some(CliCommand::Net(args)) => run_net(&config, lang, args),
        Some(CliCommand::File(args)) => run_file(lang, args),
        Some(CliCommand::Service(args)) => run_service(&config, lang, args),
        Some(CliCommand::Doctor) => run_doctor(&config, lang),
        Some(CliCommand::Config(args)) => run_config(&config, lang, args),
    }
}

fn resolve_lang(value: Option<&str>, config: &Config) -> Result<Lang> {
    match value {
        None => Ok(config.lang()),
        Some("auto") => Ok(config.lang()),
        Some(value) => Lang::parse(value)
            .ok_or_else(|| Error::invalid(format!("unknown language {value:?} (use auto/zh/en)"))),
    }
}

fn run_tui(config: Config, options: TuiOptions) -> Result<()> {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        return Err(Error::invalid(
            "TUI requires an interactive terminal; use rtop info for pipes/scripts / TUI 需要交互式终端，管道中请使用 rtop info",
        ));
    }
    tui::run(config, options)
}

fn collect_snapshot(config: &Config, lang: Lang, services: bool, limit: usize) -> Snapshot {
    let options = CollectOptions {
        processes: true,
        services,
        include_kernel_threads: config.show_kernel_threads,
        process_limit: limit.max(50),
        lang,
    };
    match collect::snapshot_once(&options) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!("rtop: {error}");
            Snapshot::new()
        }
    }
}

fn print_info(
    config: &Config,
    lang: Lang,
    format: InfoFormat,
    no_services: bool,
    no_hardware: bool,
    top: usize,
) -> Result<()> {
    let snapshot = collect_snapshot(config, lang, !no_services, 5_000);
    let options = ReportOptions {
        process_limit: top,
        include_services: !no_services,
        include_hardware: !no_hardware,
        lang,
    };
    let text = match format {
        InfoFormat::Text => report::render_text(&snapshot, &options),
        InfoFormat::Markdown => report::render_markdown(&snapshot, &options),
        InfoFormat::Json => serde_json::to_string_pretty(&snapshot)?,
        InfoFormat::Csv => export::render_csv(&snapshot),
    };
    write_stdout(&format!("{text}\n"))
}

fn print_processes(config: &Config, lang: Lang, args: ProcessArgs) -> Result<()> {
    let snapshot = collect_snapshot(config, lang, false, 5_000);
    let sort = ProcessSort::parse(&args.sort)
        .ok_or_else(|| Error::invalid(format!("unknown sort field: {:?}", args.sort)))?;
    let filter = args.filter.unwrap_or_default().to_lowercase();
    let mut processes: Vec<crate::model::ProcessInfo> = snapshot
        .processes
        .iter()
        .filter(|process| process.matches(&filter))
        .cloned()
        .collect();
    util::sort_processes(&mut processes, sort, sort != ProcessSort::Name);
    processes.truncate(args.limit.max(1));

    match args.output {
        ProcessOutput::Json => {
            let body = serde_json::json!({
                "count": processes.len(),
                "total": snapshot.processes.len(),
                "processes": processes,
            });
            write_stdout(&format!("{}\n", serde_json::to_string_pretty(&body)?))
        }
        ProcessOutput::Csv => {
            let mut view = snapshot.clone();
            view.processes = processes;
            write_stdout(&export::render_csv(&view))
        }
        ProcessOutput::Table => {
            let mut out = String::new();
            let _ = writeln!(
                out,
                "rtop {VERSION} · {} {} · {} {:?} · {} {} {}",
                snapshot.processes.len(),
                tr(lang, "进程", "processes"),
                tr(lang, "过滤", "filter"),
                filter,
                tr(lang, "排序", "sort"),
                sort.label(lang),
                if sort == ProcessSort::Name {
                    "↑"
                } else {
                    "↓"
                }
            );
            let _ = writeln!(
                out,
                "  {:>7} {:<12} {:>4} {:<2} {:>6} {:>6} {:>10} {:>9}  {}",
                "PID",
                tr(lang, "用户", "USER"),
                "NI",
                "S",
                "CPU%",
                "MEM%",
                "RSS",
                "TIME+",
                tr(lang, "命令", "COMMAND")
            );
            for process in &processes {
                let _ = writeln!(
                    out,
                    "  {:>7} {:<12} {:>4} {:<2} {:>6.1} {:>6.1} {:>10} {:>9}  {}",
                    process.pid,
                    util::truncate_width(process.user.as_deref().unwrap_or("—"), 12),
                    process.nice.map(util::signed).unwrap_or_else(|| "-".into()),
                    process.status_letter(),
                    util::finite(process.cpu_percent),
                    process.mem_percent(snapshot.total_memory()),
                    util::human_bytes(process.memory_bytes),
                    util::process_time(process.run_time_secs),
                    util::truncate_width(process.command_line(), 120)
                );
            }
            if processes.is_empty() {
                let _ = writeln!(
                    out,
                    "  {}",
                    tr(lang, "没有匹配的进程", "no matching processes")
                );
            }
            write_stdout(&out)
        }
    }
}

fn run_export(config: &Config, lang: Lang, args: ExportArgs) -> Result<()> {
    let format = ExportFormat::parse(&args.format)
        .ok_or_else(|| Error::invalid(format!("unknown format: {:?}", args.format)))?;
    let snapshot = collect_snapshot(config, lang, true, 5_000);
    if args.output.as_deref() == Some(std::path::Path::new("-")) {
        let text = export::render(&snapshot, format, lang)?;
        return write_stdout(&format!("{text}\n"));
    }
    let target = args
        .output
        .unwrap_or_else(|| config.export_dir().join(export::default_filename(format)));
    let path = export::export_to(&snapshot, format, &target, lang)?;
    write_stdout(&format!(
        "{}: {}\n",
        tr(lang, "已导出", "Exported"),
        path.display()
    ))
}

fn run_daemon(config: Config, lang: Lang, args: DaemonArgs, force_open: bool) -> Result<()> {
    let mut config = config;
    config.language = lang.code().to_string();
    daemon::run(config, args.bind, args.token, args.open || force_open)
}

fn parse_section(value: Option<&str>) -> Result<Option<Section>> {
    match value {
        Some(value) => {
            Ok(Some(Section::parse(value).ok_or_else(|| {
                Error::invalid(format!("unknown section: {value:?}"))
            })?))
        }
        None => Ok(None),
    }
}

fn run_popup(config: Config, lang: Lang, args: PopupArgs) -> Result<()> {
    let section = parse_section(args.section.as_deref())?;

    // Child process launched by --lock-focus: run the TUI in this terminal.
    if let Some(pid) = args.locked_pid {
        let locked = LockedFocus {
            pid,
            app: args.locked_app.unwrap_or_default(),
            title: args.locked_title.unwrap_or_default(),
            class: args.locked_class.unwrap_or_default(),
        };
        return run_tui(
            config,
            TuiOptions {
                section,
                lang,
                locked: Some(locked),
                instance_kind: crate::instances::InstanceKind::Popup,
                ..Default::default()
            },
        );
    }

    if args.toggle_focus {
        let outcome = crate::instances::toggle_focus(&config, section, lang)?;
        let message = match outcome {
            crate::instances::ToggleOutcome::Minimized => tr(
                lang,
                "已最小化当前 rtop 弹窗",
                "Minimized the current rtop popup",
            ),
            crate::instances::ToggleOutcome::Restored => {
                tr(lang, "已恢复 rtop 弹窗", "Restored the rtop popup")
            }
            crate::instances::ToggleOutcome::Spawned => {
                tr(lang, "已打开新的锁定面板", "Opened a new locked panel")
            }
            crate::instances::ToggleOutcome::NoFocus => {
                tr(lang, "未检测到焦点窗口", "No focused window detected")
            }
        };
        return write_stdout(&format!("{message}\n"));
    }

    if args.lock_focus {
        let focus = focus::detect().ok_or_else(|| {
            Error::invalid(
                "no focused window detected; focus a normal window and try again / 未检测到焦点窗口，请先聚焦普通窗口",
            )
        })?;
        let pid = focus.pid.ok_or_else(|| {
            Error::invalid("the focused window has no pid / 焦点窗口没有可用 PID")
        })?;
        let mut focus = focus;
        if focus.app.is_empty() {
            focus.app = focus::process_name(pid).unwrap_or_default();
        }
        if focus.class.is_empty() {
            focus.class = focus.app.clone();
        }
        desktop::spawn_popup_locked(&config, section, lang, &focus)?;
        let label = if focus.title.is_empty() {
            focus.app.clone()
        } else {
            focus.title.clone()
        };
        return write_stdout(&format!(
            "{} PID {pid} · {}\n",
            tr(lang, "已打开锁定面板", "Opened locked panel"),
            util::truncate_width(&label, 64)
        ));
    }

    if args.toggle {
        let outcome = desktop::toggle_popup(&config, section, lang)?;
        let message = match outcome {
            desktop::ToggleOutcome::Spawned => {
                tr(lang, "已打开 rtop 悬浮面板", "Opened the rtop panel")
            }
            desktop::ToggleOutcome::Closed => {
                tr(lang, "已关闭 rtop 悬浮面板", "Closed the rtop panel")
            }
            desktop::ToggleOutcome::Switched => {
                tr(lang, "已切换到所选分区", "Switched the panel section")
            }
        };
        return write_stdout(&format!("{message}\n"));
    }
    run_tui(
        config,
        TuiOptions {
            section,
            lang,
            instance_kind: crate::instances::InstanceKind::Popup,
            ..Default::default()
        },
    )
}

fn run_disk(config: &Config, lang: Lang, args: DiskArgs) -> Result<()> {
    let snapshot = collect_snapshot(config, lang, false, 5_000);
    match args.command {
        DiskCmd::List { json } => {
            if json {
                let body = serde_json::json!({
                    "count": snapshot.hardware.block_devices.len(),
                    "devices": snapshot.hardware.block_devices,
                });
                return write_stdout(&format!("{}\n", serde_json::to_string_pretty(&body)?));
            }
            let mut out = String::new();
            let _ = writeln!(
                out,
                "{:<18} {:>10} {:<10} {:<8} {:<8} {:<16} {}",
                tr(lang, "设备", "DEVICE"),
                tr(lang, "容量", "SIZE"),
                tr(lang, "类型", "TYPE"),
                tr(lang, "挂载", "MOUNT"),
                tr(lang, "属性", "FLAGS"),
                tr(lang, "型号", "MODEL"),
                tr(lang, "文件系统", "FS")
            );
            for device in &snapshot.hardware.block_devices {
                let mut flags = Vec::new();
                if device.is_system {
                    flags.push(tr(lang, "系统", "system"));
                }
                if device.removable {
                    flags.push(tr(lang, "可移动", "removable"));
                }
                let _ = writeln!(
                    out,
                    "{:<18} {:>10} {:<10} {:<8} {:<8} {:<16} {}",
                    device.path,
                    util::human_bytes(device.size_bytes),
                    device.kind,
                    util::truncate_width(device.mountpoints.join(","), 8),
                    util::truncate_width(flags.join(","), 8),
                    util::truncate_width(device.model.as_deref().unwrap_or("—"), 16),
                    device.fstype.as_deref().unwrap_or("—")
                );
            }
            write_stdout(&out)
        }
        DiskCmd::Mount { device } => {
            let device = diskops::find_device(&snapshot, &device)?;
            let plan = diskops::mount_plan(device)?;
            let message = diskops::execute_user(&plan)?;
            write_stdout(&format!("{}\n", message.text(lang)))
        }
        DiskCmd::Unmount { device } => {
            let device = diskops::find_device(&snapshot, &device)?;
            let plan = diskops::unmount_plan(device)?;
            let message = diskops::execute_user(&plan)?;
            write_stdout(&format!("{}\n", message.text(lang)))
        }
        DiskCmd::Format {
            device,
            fs,
            label,
            yes,
            force,
            dry_run,
        } => {
            let filesystem = Filesystem::parse(&fs)
                .ok_or_else(|| Error::invalid(format!("unknown filesystem: {fs}")))?;
            let device = diskops::find_device(&snapshot, &device)?;
            let plan = diskops::format_plan(device, filesystem, label.as_deref(), force)?;
            if !yes && !dry_run {
                return Err(Error::invalid(format!(
                    "refusing to format {} without --yes / 需要 --yes 确认",
                    device.path
                )));
            }
            let mut out = String::new();
            let _ = writeln!(
                out,
                "{} {} · {} · {} · {}",
                tr(lang, "目标", "target"),
                device.path,
                util::human_bytes(device.size_bytes),
                device.model.as_deref().unwrap_or("—"),
                filesystem.label(lang)
            );
            let _ = writeln!(out, "{}", plan.display());
            write_stdout(&out)?;
            if dry_run {
                return Ok(());
            }
            let message = diskops::execute(&plan, false, lang)?;
            write_stdout(&format!("{}\n", message.text(lang)))
        }
        DiskCmd::Dd {
            image,
            device,
            yes,
            force,
            dry_run,
        } => {
            let device = diskops::find_device(&snapshot, &device)?;
            let plan = diskops::dd_plan(&image, device, force)?;
            if !yes && !dry_run {
                return Err(Error::invalid(format!(
                    "refusing to write {} to {} without --yes / 需要 --yes 确认",
                    image.display(),
                    device.path
                )));
            }
            let mut out = String::new();
            let _ = writeln!(
                out,
                "{} {} → {} · {}",
                tr(lang, "目标", "target"),
                image.display(),
                device.path,
                util::human_bytes(device.size_bytes)
            );
            let _ = writeln!(out, "{}", plan.display());
            write_stdout(&out)?;
            if dry_run {
                return Ok(());
            }
            let message = diskops::execute(&plan, false, lang)?;
            write_stdout(&format!("{}\n", message.text(lang)))
        }
        DiskCmd::Table { device, json } => {
            let rows = partops::rows(&device)?;
            if json {
                return write_stdout(&format!("{}\n", serde_json::to_string_pretty(&rows)?));
            }
            let mut out = String::new();
            let _ = writeln!(
                out,
                "{:<20} {:>10} {:<10} {:<12} {:<18} {}",
                tr(lang, "分区", "PARTITION"),
                tr(lang, "容量", "SIZE"),
                tr(lang, "类型", "TYPE"),
                tr(lang, "文件系统", "FS"),
                tr(lang, "分区类型名", "PART TYPE"),
                tr(lang, "挂载点", "MOUNTPOINTS")
            );
            for row in rows {
                let _ = writeln!(
                    out,
                    "{:<20} {:>10} {:<10} {:<12} {:<18} {}",
                    row.path,
                    util::human_bytes(row.size_bytes),
                    row.kind,
                    row.fstype.as_deref().unwrap_or("—"),
                    row.type_name.as_deref().unwrap_or("—"),
                    if row.mountpoints.is_empty() {
                        "—".into()
                    } else {
                        row.mountpoints.join(",")
                    }
                );
            }
            let _ = writeln!(out, "{}", partops::tool_summary());
            write_stdout(&out)
        }
        DiskCmd::Backup { device } => {
            let path = partops::backup(&device)?;
            write_stdout(&format!(
                "{} {}\n",
                tr(lang, "分区表已备份到", "partition table backed up to"),
                path.display()
            ))
        }
        DiskCmd::NewTable {
            device,
            label,
            yes,
            dry_run,
        } => run_partition(
            lang,
            partops::PartitionAction::NewTable { device, label },
            yes,
            dry_run,
        ),
        DiskCmd::Add {
            device,
            start,
            end,
            fs_type,
            yes,
            dry_run,
        } => run_partition(
            lang,
            partops::PartitionAction::Add {
                device,
                start,
                end,
                fs_type,
            },
            yes,
            dry_run,
        ),
        DiskCmd::Delete {
            device,
            number,
            yes,
            dry_run,
        } => run_partition(
            lang,
            partops::PartitionAction::Delete { device, number },
            yes,
            dry_run,
        ),
        DiskCmd::Resize {
            device,
            number,
            end,
            yes,
            dry_run,
        } => run_partition(
            lang,
            partops::PartitionAction::Resize {
                device,
                number,
                end,
            },
            yes,
            dry_run,
        ),
        DiskCmd::Flag {
            device,
            number,
            flag,
            yes,
            dry_run,
        } => run_partition(
            lang,
            partops::PartitionAction::SetFlag {
                device,
                number,
                flag,
            },
            yes,
            dry_run,
        ),
        DiskCmd::Type {
            device,
            number,
            code,
            yes,
            dry_run,
        } => run_partition(
            lang,
            partops::PartitionAction::SetType {
                device,
                number,
                code,
            },
            yes,
            dry_run,
        ),
        DiskCmd::RepairWindows {
            device,
            esp,
            windows,
            table,
            yes,
            dry_run,
        } => {
            let rows = partops::rows(&device)?;
            let (auto_windows, auto_esp) = partops::detect_windows(&rows);
            let windows = windows.or(auto_windows).ok_or_else(|| {
                Error::invalid("cannot detect a Windows/NTFS partition; pass --windows N")
            })?;
            let esp = esp.or(auto_esp).ok_or_else(|| {
                Error::invalid("cannot detect an EFI System partition; pass --esp N")
            })?;
            let table = table
                .or_else(|| partops::detect_table(&device))
                .ok_or_else(|| {
                    Error::invalid(
                        "cannot detect the partition table; pass --table gpt or --table msdos",
                    )
                })?;
            run_partition(
                lang,
                partops::PartitionAction::RepairWindows {
                    device,
                    esp,
                    windows,
                    table,
                },
                yes,
                dry_run,
            )
        }
        DiskCmd::Merge {
            device,
            keep,
            remove,
            end,
            yes,
            dry_run,
        } => run_partition(
            lang,
            partops::PartitionAction::Merge {
                device,
                keep,
                remove,
                end,
            },
            yes,
            dry_run,
        ),
        DiskCmd::Probe { device } => run_partition(
            lang,
            partops::PartitionAction::Probe { device },
            false,
            false,
        ),
    }
}

fn run_file(lang: Lang, args: FileArgs) -> Result<()> {
    if !desktop::is_root() {
        return Err(Error::Command(
            "file operations require root; use the TUI root mode or sudo".into(),
        ));
    }
    match args.command {
        FileCmd::Mkdir { path } => {
            std::fs::create_dir_all(&path)
                .map_err(|error| Error::Command(format!("mkdir {path}: {error}")))?;
            write_stdout(&format!(
                "{} {path}\\n",
                tr(lang, "已创建目录", "created directory")
            ))
        }
        FileCmd::Touch { path } => {
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)
                .map_err(|error| Error::Command(format!("touch {path}: {error}")))?;
            write_stdout(&format!(
                "{} {path}\\n",
                tr(lang, "已创建文件", "created file")
            ))
        }
        FileCmd::Rm { path, yes } => {
            if !yes {
                return Err(Error::invalid(
                    "refusing rm without --yes / 需要 --yes 确认",
                ));
            }
            let metadata = std::fs::symlink_metadata(&path);
            let result = if metadata
                .as_ref()
                .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
            {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            result.map_err(|error| Error::Command(format!("rm {path}: {error}")))?;
            write_stdout(&format!("{} {path}\\n", tr(lang, "已删除", "removed")))
        }
        FileCmd::Mv { from, to } => {
            std::fs::rename(&from, &to)
                .map_err(|error| Error::Command(format!("mv {from} {to}: {error}")))?;
            write_stdout(&format!("{}\\n", tr(lang, "已移动", "moved")))
        }
        FileCmd::Chmod { mode, path } => {
            let mode = u32::from_str_radix(&mode, 8)
                .map_err(|_| Error::invalid("mode must be octal, e.g. 644"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
                    .map_err(|error| Error::Command(format!("chmod {path}: {error}")))?;
                write_stdout(&format!(
                    "{}\\n",
                    tr(lang, "权限已修改", "permissions changed")
                ))
            }
            #[cfg(not(unix))]
            {
                let _ = (mode, path);
                Err(Error::Unsupported("chmod is Unix-only".into()))
            }
        }
    }
}

fn run_net(_config: &Config, lang: Lang, args: NetArgs) -> Result<()> {
    match args.command {
        NetCmd::Show { interface, json } => {
            let names = interface
                .map(|name| vec![name])
                .unwrap_or_else(netops::interfaces);
            let mut all = Vec::new();
            for name in names {
                match netops::inspect(&name) {
                    Ok(details) => all.push(details),
                    Err(error) => eprintln!("{} {name}: {error}", tr(lang, "网络", "network")),
                }
            }
            if json {
                return write_stdout(&format!("{}\n", serde_json::to_string_pretty(&all)?));
            }
            let mut out = String::new();
            for details in all {
                let _ = writeln!(out, "{}:", details.interface);
                let _ = writeln!(out, "  {}: {}", tr(lang, "状态", "state"), details.state);
                if let Some(connection) = &details.connection {
                    let _ = writeln!(out, "  {}: {connection}", tr(lang, "连接", "connection"));
                }
                if let Some(gateway) = &details.gateway {
                    let _ = writeln!(out, "  {}: {gateway}", tr(lang, "网关", "gateway"));
                }
                if !details.dns.is_empty() {
                    let _ = writeln!(out, "  DNS: {}", details.dns.join(", "));
                }
                if !details.addresses.is_empty() {
                    let _ = writeln!(
                        out,
                        "  {}: {}",
                        tr(lang, "地址", "addresses"),
                        details.addresses.join(", ")
                    );
                }
                for vpn in &details.vpns {
                    let _ = writeln!(
                        out,
                        "  VPN: {} ({}{})",
                        vpn.name,
                        vpn.kind,
                        vpn.device
                            .as_deref()
                            .map(|d| format!(" · {d}"))
                            .unwrap_or_default()
                    );
                }
                if let Some(proxy) = details
                    .proxy
                    .http
                    .as_deref()
                    .or(details.proxy.https.as_deref())
                {
                    let _ = writeln!(out, "  proxy: {proxy}");
                }
            }
            write_stdout(&out)
        }
        NetCmd::VpnList => {
            let vpns = netops::vpns();
            let mut out = String::new();
            for vpn in vpns {
                let _ = writeln!(
                    out,
                    "{}  {}  {}",
                    vpn.name,
                    vpn.kind,
                    vpn.device.unwrap_or_else(|| "—".into())
                );
            }
            write_stdout(&out)
        }
        NetCmd::ProxyShow => {
            let proxy = netops::proxy();
            write_stdout(&format!("{}\n", serde_json::to_string_pretty(&proxy)?))
        }
        NetCmd::VpnUp { name } => run_net_action(lang, netops::NetAction::VpnUp(name)),
        NetCmd::VpnDown { name } => run_net_action(lang, netops::NetAction::VpnDown(name)),
        NetCmd::VpnEdit { name } => run_net_action(lang, netops::NetAction::VpnEdit(name)),
        NetCmd::Up { interface } => run_net_action(lang, netops::NetAction::Up(interface)),
        NetCmd::Down { interface } => run_net_action(lang, netops::NetAction::Down(interface)),
        NetCmd::Restart { interface } => {
            run_net_action(lang, netops::NetAction::Restart(interface))
        }
        NetCmd::Dns { interface, servers } => {
            run_net_action(lang, netops::NetAction::Dns(interface, servers))
        }
        NetCmd::Mtu { interface, mtu } => {
            run_net_action(lang, netops::NetAction::Mtu(interface, mtu))
        }
        NetCmd::Dhcp { interface } => run_net_action(lang, netops::NetAction::Dhcp(interface)),
        NetCmd::Static {
            interface,
            address,
            gateway,
        } => run_net_action(
            lang,
            netops::NetAction::Static {
                interface,
                address,
                gateway,
            },
        ),
        NetCmd::ProxySet { interface, url } => {
            run_net_action(lang, netops::NetAction::ProxySet { interface, url })
        }
        NetCmd::ProxyOff { interface } => {
            run_net_action(lang, netops::NetAction::ProxyOff { interface })
        }
        NetCmd::NetworkingOn => run_net_action(lang, netops::NetAction::Networking(true)),
        NetCmd::NetworkingOff => run_net_action(lang, netops::NetAction::Networking(false)),
        NetCmd::Mirror => run_net_action(lang, netops::NetAction::Mirror),
        NetCmd::MirrorEdit => run_net_action(lang, netops::NetAction::MirrorEdit),
    }
}

fn run_net_action(lang: Lang, action: netops::NetAction) -> Result<()> {
    let message = netops::execute(&action, false)?;
    write_stdout(&format!("{}\n", message.text(lang)))
}

fn run_partition(
    lang: Lang,
    action: partops::PartitionAction,
    yes: bool,
    dry_run: bool,
) -> Result<()> {
    if !yes && !dry_run && !matches!(action, partops::PartitionAction::Probe { .. }) {
        return Err(Error::invalid(
            "refusing a partition operation without --yes / 需要 --yes 确认",
        ));
    }
    let message = partops::execute(&action, dry_run)?;
    write_stdout(&format!("{}\n", message.text(lang)))
}

fn run_watch(config: Config, lang: Lang, args: WatchArgs) -> Result<()> {
    if args.list_fields {
        let mut out = String::new();
        for field in watch::available_fields() {
            let _ = writeln!(out, "  {:<18} {} / {}", field.key, field.zh, field.en);
        }
        return write_stdout(&out);
    }
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        return Err(Error::invalid(
            "focus-watch requires an interactive terminal / 焦点监视需要交互式终端",
        ));
    }
    let follow_focus = args.follow_focus || args.pid.is_none();
    let fields = watch::parse_fields(args.fields.as_deref(), &config.watch.fields)?;
    let interval_ms = args
        .interval
        .unwrap_or(config.watch.interval_ms)
        .clamp(300, 10_000);
    watch::run(
        config,
        WatchOptions {
            pid: args.pid,
            follow_focus,
            fields,
            interval_ms,
            lang,
        },
    )
}

fn run_hotkey(config: &Config, lang: Lang, args: HotkeyArgs) -> Result<()> {
    match args.command {
        HotkeyCmd::Print { backend } => {
            let text = match backend {
                HotkeyBackend::Omarchy => desktop::generate_omarchy_lua(config, lang)?,
                HotkeyBackend::Hyprland => desktop::generate_hyprland_conf(config, lang)?,
                HotkeyBackend::Sway => desktop::generate_sway(config, lang)?,
                HotkeyBackend::Sxhkd => desktop::generate_sxhkd(config, lang)?,
            };
            write_stdout(&text)
        }
        HotkeyCmd::Check => {
            let conflicts = desktop::check_hotkey_conflicts(config, lang)?;
            if conflicts.is_empty() {
                write_stdout(&format!(
                    "{}\n",
                    tr(lang, "没有发现快捷键冲突", "No hotkey conflicts found")
                ))
            } else {
                let mut out = String::new();
                let _ = writeln!(
                    out,
                    "{}",
                    tr(
                        lang,
                        "以下快捷键已被占用:",
                        "These shortcuts are already bound:"
                    )
                );
                for conflict in conflicts {
                    let _ = writeln!(out, "  {conflict}");
                }
                let _ = writeln!(
                    out,
                    "{}",
                    tr(
                        lang,
                        "请修改配置文件中的 [hotkeys] 后重新检查。",
                        "Edit [hotkeys] in the config file and check again."
                    )
                );
                write_stdout(&out)
            }
        }
        HotkeyCmd::Install { force } => {
            let conflicts = desktop::check_hotkey_conflicts(config, lang)?;
            if !conflicts.is_empty() && !force {
                return Err(Error::invalid(format!(
                    "{}: {} (use --force to override / 使用 --force 覆盖)",
                    tr(lang, "快捷键冲突", "hotkey conflicts"),
                    conflicts.join(", ")
                )));
            }
            let report = desktop::install_omarchy_hotkeys(config, lang)?;
            let mut out = String::new();
            let _ = writeln!(
                out,
                "{} {}",
                tr(lang, "已安装 rtop 热键:", "Installed rtop hotkeys:"),
                report.config_path.display()
            );
            let _ = writeln!(
                out,
                "{} {}",
                tr(lang, "主配置:", "main config:"),
                report.main_config.display()
            );
            for binding in report.bindings {
                let _ = writeln!(out, "  {binding}");
            }
            let _ = writeln!(
                out,
                "{}",
                tr(
                    lang,
                    "Hyprland 已重新加载并校验；修改 [hotkeys] 后重新运行本命令即可更新。",
                    "Hyprland was reloaded and validated; re-run after editing [hotkeys]."
                )
            );
            write_stdout(&out)
        }
        HotkeyCmd::Uninstall => {
            desktop::uninstall_omarchy_hotkeys()?;
            write_stdout(&format!(
                "{}\n",
                tr(
                    lang,
                    "已移除 rtop 热键与窗口规则",
                    "Removed rtop hotkeys and window rules"
                )
            ))
        }
    }
}

fn run_service(config: &Config, lang: Lang, args: ServiceArgs) -> Result<()> {
    match args.command {
        ServiceCmd::Install { print, bind } => {
            let executable = std::env::current_exe()?;
            let options = UnitOptions {
                executable,
                bind: bind.unwrap_or_else(|| config.api_bind.clone()),
                config: Some(Config::path()),
            };
            let unit = service::unit_contents(&options);
            let path = service::user_unit_path();
            if print {
                return write_stdout(&format!(
                    "{unit}\n# {}: {}\n",
                    tr(lang, "安装路径", "install path"),
                    path.display()
                ));
            }
            let installed = service::install_user_unit(&options)?;
            write_stdout(&format!(
                "{} {}\n{}\n{}\n",
                tr(lang, "已安装并启动:", "Installed and started:"),
                installed.display(),
                tr(
                    lang,
                    "查看状态: systemctl --user status rtop-daemon.service",
                    "Check status: systemctl --user status rtop-daemon.service"
                ),
                tr(
                    lang,
                    "查看日志: journalctl --user -u rtop-daemon.service -f",
                    "Follow logs: journalctl --user -u rtop-daemon.service -f"
                )
            ))
        }
        ServiceCmd::Uninstall => {
            service::uninstall_user_unit()?;
            write_stdout(&format!(
                "{}\n",
                tr(
                    lang,
                    "已停止并移除 rtop 用户服务",
                    "Stopped and removed the rtop user service"
                )
            ))
        }
        ServiceCmd::Status => {
            let status = service::user_unit_status()?;
            write_stdout(&format!("{status}\n"))
        }
    }
}

fn run_config(config: &Config, lang: Lang, args: ConfigArgs) -> Result<()> {
    match args.command {
        ConfigCmd::Path => write_stdout(&format!("{}\n", Config::path().display())),
        ConfigCmd::Show => {
            let mut current = Config::load()?;
            if current.api_token.is_some() {
                current.api_token = Some("***redacted***".to_string());
            }
            write_stdout(&current.to_toml()?)
        }
        ConfigCmd::Init { force } => {
            let path = Config::path();
            if path.exists() && !force {
                return Err(Error::invalid(format!(
                    "config already exists: {} (use --force) / 配置已存在（使用 --force 覆盖）",
                    path.display()
                )));
            }
            config.save_to(&path)?;
            write_stdout(&format!(
                "{} {}\n",
                tr(lang, "已写入默认配置:", "Wrote default configuration to:"),
                path.display()
            ))
        }
        ConfigCmd::Check => match Config::load() {
            Ok(loaded) => {
                let refresh = format!("{} ms", loaded.refresh_ms);
                let token = if loaded.api_token.is_some() {
                    "configured"
                } else {
                    "none"
                };
                write_stdout(&format!(
                    "{} {}\n  {}: {} · {}: {} · {}: {}\n  {}: {}\n",
                    tr(lang, "配置有效:", "Configuration OK:"),
                    Config::path().display(),
                    tr(lang, "语言", "language"),
                    loaded.language,
                    tr(lang, "刷新", "refresh"),
                    refresh,
                    tr(lang, "监听", "bind"),
                    loaded.api_bind,
                    tr(lang, "令牌", "token"),
                    token
                ))
            }
            Err(error) => Err(error),
        },
    }
}

fn run_doctor(config: &Config, lang: Lang) -> Result<()> {
    let mut out = String::new();
    let _ = writeln!(out, "rtop {VERSION} · {}", tr(lang, "环境自检", "doctor"));
    let _ = writeln!(
        out,
        "{}: {}",
        tr(lang, "平台", "platform"),
        std::env::consts::OS
    );
    let _ = writeln!(
        out,
        "{}: {}",
        tr(lang, "架构", "arch"),
        std::env::consts::ARCH
    );
    let _ = writeln!(
        out,
        "{}: {}",
        tr(lang, "配置", "config"),
        Config::path().display()
    );
    let _ = writeln!(
        out,
        "  {} {}",
        if Config::load().is_ok() {
            "[ok]"
        } else {
            "[!!]"
        },
        tr(lang, "配置可读取", "config readable")
    );
    let _ = writeln!(
        out,
        "{}: {} ({})",
        tr(lang, "语言", "language"),
        lang.name(),
        lang.code()
    );
    let _ = writeln!(
        out,
        "{}: {}",
        tr(lang, "终端", "terminal"),
        if std::io::stdout().is_terminal() {
            tr(lang, "交互式", "interactive")
        } else {
            tr(
                lang,
                "非交互式（TUI 不可用）",
                "not interactive (TUI unavailable)",
            )
        }
    );
    let _ = writeln!(
        out,
        "{}: {} · token {}",
        tr(lang, "API", "API"),
        config.api_bind,
        if config.api_token.is_some() {
            "configured"
        } else {
            "none"
        }
    );

    let checks = [
        (
            "systemctl",
            which("systemctl").map(|path| path.display().to_string()),
        ),
        (
            "hyprctl",
            which("hyprctl").map(|path| path.display().to_string()),
        ),
        (
            "xdotool",
            which("xdotool").map(|path| path.display().to_string()),
        ),
        (
            "pci.ids",
            [
                "/usr/share/hwdata/pci.ids",
                "/usr/share/misc/pci.ids",
                "/usr/share/pci.ids",
            ]
            .into_iter()
            .find(|path| std::path::Path::new(path).exists())
            .map(str::to_string),
        ),
        (
            "hwmon",
            Some("/sys/class/hwmon".to_string()).filter(|path| std::path::Path::new(path).exists()),
        ),
        (
            "DMI",
            Some("/sys/class/dmi/id".to_string())
                .filter(|path| std::path::Path::new(path).exists()),
        ),
        (
            "sysctl",
            Some("/proc/sys".to_string()).filter(|path| std::path::Path::new(path).exists()),
        ),
        (
            "proc",
            Some("/proc/stat".to_string()).filter(|path| std::path::Path::new(path).exists()),
        ),
    ];
    for (name, found) in checks {
        let _ = writeln!(
            out,
            "  {} {}: {}",
            if found.is_some() { "[ok]" } else { "[--]" },
            name,
            found.as_deref().unwrap_or(tr(lang, "未找到", "not found"))
        );
    }

    let export_dir = config.export_dir();
    let writable = std::fs::create_dir_all(&export_dir).is_ok()
        && std::fs::write(export_dir.join(".rtop-write-test"), b"ok").is_ok();
    let _ = std::fs::remove_file(export_dir.join(".rtop-write-test"));
    let _ = writeln!(
        out,
        "  {} {}: {}",
        if writable { "[ok]" } else { "[!!]" },
        tr(lang, "导出目录可写", "export dir writable"),
        export_dir.display()
    );

    match collect::Collector::new() {
        Ok(mut collector) => {
            collector.warm_up();
            let snapshot = collector.collect(&CollectOptions::from_config(config));
            let _ = writeln!(
                out,
                "  [ok] {}: {} · {} {} · CPU {} · {} {} · {} {}",
                tr(lang, "采集", "sampler"),
                snapshot.host.hostname,
                snapshot.cpu.logical_cores,
                tr(lang, "核心", "cores"),
                util::format_percent(snapshot.cpu.usage_percent),
                tr(lang, "内存", "memory"),
                util::format_percent(snapshot.memory.used_percent()),
                snapshot.processes.len(),
                tr(lang, "进程", "processes")
            );
            let _ = writeln!(
                out,
                "  [{}] {}: {}",
                if snapshot.focus.is_some() { "ok" } else { "--" },
                tr(lang, "焦点窗口", "focused window"),
                snapshot
                    .focus
                    .as_ref()
                    .map(|focus| focus.label())
                    .unwrap_or_else(|| tr(lang, "未检测到", "not detected").to_string())
            );
        }
        Err(error) => {
            let _ = writeln!(out, "  [!!] {}: {error}", tr(lang, "采集", "sampler"));
        }
    }
    let _ = writeln!(
        out,
        "  [ok] {}: signals=true nice={} affinity={} services={} sensors={} sysctl={}",
        tr(lang, "能力", "capabilities"),
        cfg!(unix),
        cfg!(target_os = "linux"),
        cfg!(target_os = "linux"),
        cfg!(target_os = "linux"),
        cfg!(target_os = "linux")
    );
    write_stdout(&out)
}

fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| {
            #[allow(unused_mut)]
            let mut candidates = vec![dir.join(program)];
            #[cfg(windows)]
            candidates.push(dir.join(format!("{program}.exe")));
            candidates
        })
        .find(|candidate| candidate.is_file())
}

fn write_stdout(text: &str) -> Result<()> {
    let mut output = std::io::stdout().lock();
    match output
        .write_all(text.as_bytes())
        .and_then(|_| output.flush())
    {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(Error::Io(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_help_parses_bilingual_flags() {
        let cli = Cli::try_parse_from(["rtop", "--lang", "en", "info", "--format", "json"])
            .expect("parse");
        assert_eq!(cli.lang.as_deref(), Some("en"));
        match cli.command {
            Some(CliCommand::Info(args)) => {
                assert_eq!(args.format, InfoFormat::Json);
            }
            _ => panic!("expected info command"),
        }
    }

    #[test]
    fn cli_parses_processes_and_export() {
        let cli = Cli::try_parse_from([
            "rtop",
            "processes",
            "--sort",
            "mem",
            "--limit",
            "10",
            "--output",
            "json",
        ])
        .expect("parse");
        match cli.command {
            Some(CliCommand::Processes(args)) => {
                assert_eq!(args.sort, "mem");
                assert_eq!(args.limit, 10);
                assert_eq!(args.output, ProcessOutput::Json);
            }
            _ => panic!("expected processes"),
        }
        let cli = Cli::try_parse_from(["rtop", "info", "--lang", "en", "--format", "csv"])
            .expect("parse");
        assert_eq!(cli.lang.as_deref(), Some("en"));
        let cli =
            Cli::try_parse_from(["rtop", "export", "-f", "md", "-o", "/tmp/a.md"]).expect("parse");
        match cli.command {
            Some(CliCommand::Export(args)) => {
                assert_eq!(args.format, "md");
                assert_eq!(args.output, Some(PathBuf::from("/tmp/a.md")));
            }
            _ => panic!("expected export"),
        }
    }

    #[test]
    fn language_resolution() {
        let config = Config::default();
        assert_eq!(resolve_lang(Some("en"), &config).unwrap(), Lang::En);
        assert_eq!(resolve_lang(Some("zh"), &config).unwrap(), Lang::Zh);
        assert!(resolve_lang(Some("de"), &config).is_err());
    }
}
