//! Guided command palette parser.
//!
//! Commands are short, lowercase and documented in both languages. The TUI
//! shows [\`command_help\`] next to the input and completes by prefix.

use crate::actions::{self, ServiceAction, Signal};
use crate::export::ExportFormat;
use crate::i18n::{Lang, tr};
use crate::model::{Section, ServiceScope};
use crate::netops;
use crate::partops;
use crate::util::ProcessSort;

/// Parsed palette command.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Help,
    Quit,
    Section(Section),
    Sort {
        key: ProcessSort,
        descending: Option<bool>,
    },
    Filter(String),
    ClearFilter,
    Export {
        format: ExportFormat,
        path: Option<String>,
    },
    Signal {
        pid: u32,
        signal: Signal,
    },
    Nice {
        pid: u32,
        nice: i32,
    },
    Affinity {
        pid: u32,
        cpus: Vec<usize>,
    },
    Service {
        name: String,
        action: ServiceAction,
        scope: Option<ServiceScope>,
    },
    DiskList,
    DiskMount(String),
    DiskUnmount(String),
    DiskFormat {
        device: String,
        filesystem: String,
        label: Option<String>,
    },
    DiskDd {
        image: String,
        device: String,
    },
    DiskTable(String),
    DiskBackup(String),
    DiskPartition(partops::PartitionAction),
    DiskRepairWindows {
        device: String,
        esp: Option<u32>,
        windows: Option<u32>,
        table: Option<String>,
    },
    NetShow(Option<String>),
    NetVpnList,
    NetProxyShow,
    NetAction(netops::NetAction),
    Files(Option<std::path::PathBuf>),
    Refresh(u64),
    Pause,
    Resume,
    Theme(String),
    Language(Lang),
    Watch(Option<u32>),
    FollowFocus(bool),
    SysctlGet(String),
    SysctlSet {
        key: String,
        value: String,
    },
    SysctlList(String),
    SaveConfig,
}

/// One palette entry with bilingual documentation.
#[derive(Debug, Clone, Copy)]
pub struct CommandHelp {
    pub usage: &'static str,
    pub summary_zh: &'static str,
    pub summary_en: &'static str,
    pub aliases: &'static [&'static str],
}

pub const COMMANDS: &[CommandHelp] = &[
    CommandHelp {
        usage: ":section <1-7|name>",
        summary_zh: "切换分区（概览/进程/磁盘/网络/传感器/服务/硬件）",
        summary_en: "switch section (overview/processes/disks/network/sensors/services/hardware)",
        aliases: &["goto", "tab", "go"],
    },
    CommandHelp {
        usage: ":sort <cpu|mem|pid|name|user|start> [asc|desc]",
        summary_zh: "按字段排序进程",
        summary_en: "sort processes by a field",
        aliases: &["order"],
    },
    CommandHelp {
        usage: ":filter <text>",
        summary_zh: "过滤当前列表（进程/服务/磁盘）",
        summary_en: "filter the current list (processes/services/disks)",
        aliases: &["search", "find"],
    },
    CommandHelp {
        usage: ":clear",
        summary_zh: "清除过滤条件",
        summary_en: "clear the filter",
        aliases: &["unfilter"],
    },
    CommandHelp {
        usage: ":export [json|csv|md|text] [path]",
        summary_zh: "导出当前快照到文件",
        summary_en: "export the current snapshot to a file",
        aliases: &["dump"],
    },
    CommandHelp {
        usage: ":signal <pid> [SIGTERM]",
        summary_zh: "向进程发送信号（默认 TERM）",
        summary_en: "send a signal to a process (default TERM)",
        aliases: &["kill", "sig"],
    },
    CommandHelp {
        usage: ":nice <pid> <-20..19>",
        summary_zh: "调整进程优先级",
        summary_en: "change process nice value",
        aliases: &["renice"],
    },
    CommandHelp {
        usage: ":affinity <pid> <0-3,6>",
        summary_zh: "绑定进程到 CPU（Linux）",
        summary_en: "pin a process to CPUs (Linux)",
        aliases: &["taskset"],
    },
    CommandHelp {
        usage: ":service <name> <start|stop|restart|enable|disable> [--user]",
        summary_zh: "管理系统服务",
        summary_en: "manage a systemd service",
        aliases: &["svc", "unit"],
    },
    CommandHelp {
        usage: ":disk list|table|mount|unmount|format|add|delete|resize|flag|type|repair-windows|merge|backup|dd ...",
        summary_zh: "磁盘/分区：列表、分区表、创建/删除/调整/标志/修复 Windows、格式化、dd",
        summary_en: "disk/partitions: list, table, create/delete/resize/flag/repair Windows, format, dd",
        aliases: &["disks"],
    },
    CommandHelp {
        usage: ":net show|up|down|restart|dns|mtu|dhcp|static|vpn|proxy|networking|mirror|mirror-edit ...",
        summary_zh: "网络配置：启停/重启、DNS/MTU、静态地址、VPN、代理、编辑软件源",
        summary_en: "network: up/down/restart, DNS/MTU, static IP, VPN, proxy, mirror editor",
        aliases: &["network"],
    },
    CommandHelp {
        usage: ":files [path]",
        summary_zh: "打开文件浏览器与文件对照（可指定目录）",
        summary_en: "open the file browser and directory comparison (optional path)",
        aliases: &["file-browser", "browse"],
    },
    CommandHelp {
        usage: ":watch <pid|off>",
        summary_zh: "固定监视某个进程并在概览中显示",
        summary_en: "pin a process and show it in the overview",
        aliases: &["pin"],
    },
    CommandHelp {
        usage: ":follow <on|off>",
        summary_zh: "自动跟随焦点窗口的进程",
        summary_en: "follow the focused window's process",
        aliases: &["focus"],
    },
    CommandHelp {
        usage: ":refresh <ms>",
        summary_zh: "设置刷新间隔（200–60000 毫秒）",
        summary_en: "set refresh interval (200–60000 ms)",
        aliases: &["interval"],
    },
    CommandHelp {
        usage: ":pause | :resume",
        summary_zh: "暂停或继续刷新",
        summary_en: "pause or resume refreshing",
        aliases: &[],
    },
    CommandHelp {
        usage: ":theme <dark|light|auto>",
        summary_zh: "切换界面主题",
        summary_en: "switch the colour theme",
        aliases: &["colors"],
    },
    CommandHelp {
        usage: ":lang <zh|en>",
        summary_zh: "切换中英文界面",
        summary_en: "switch Chinese/English interface",
        aliases: &["language"],
    },
    CommandHelp {
        usage: ":sysctl <get|set|list> ...",
        summary_zh: "查看或修改内核参数（需要 root 才能写入）",
        summary_en: "read or write kernel tunables (writes need root)",
        aliases: &[],
    },
    CommandHelp {
        usage: ":save",
        summary_zh: "保存当前设置到配置文件",
        summary_en: "save current settings to the config file",
        aliases: &["write"],
    },
    CommandHelp {
        usage: ":help",
        summary_zh: "显示完整快捷键与命令帮助",
        summary_en: "show full key and command help",
        aliases: &["?"],
    },
    CommandHelp {
        usage: ":quit",
        summary_zh: "退出 rtop",
        summary_en: "quit rtop",
        aliases: &["q", "exit"],
    },
];

/// Commands matching what the user has typed so far.
pub fn suggestions(input: &str, limit: usize) -> Vec<&'static CommandHelp> {
    let needle = input
        .trim_start_matches(':')
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    COMMANDS
        .iter()
        .filter(|entry| {
            if needle.is_empty() {
                return true;
            }
            let command = entry
                .usage
                .trim_start_matches(':')
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_lowercase();
            command.starts_with(&needle)
                || entry.aliases.iter().any(|alias| alias.starts_with(&needle))
        })
        .take(limit)
        .collect()
}

/// Split a command line, honouring single/double quotes and backslash escapes.
pub fn tokenize(input: &str) -> std::result::Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut started = false;
    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            started = true;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            started = true;
            continue;
        }
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {
                current.push(ch);
                started = true;
            }
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                started = true;
            }
            None if ch.is_whitespace() => {
                if started {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(ch);
                started = true;
            }
        }
    }
    if escaped {
        current.push('\\');
    }
    if quote.is_some() {
        return Err("unclosed quote in command".to_string());
    }
    if started {
        tokens.push(current);
    }
    Ok(tokens)
}

fn parse_u32(value: &str) -> std::result::Result<u32, String> {
    value
        .parse()
        .map_err(|_| format!("expected a number, got {value:?}"))
}

fn parse_pid(input: &str) -> std::result::Result<u32, String> {
    let pid = input
        .parse::<u32>()
        .map_err(|_| format!("invalid pid: {input:?}"))?;
    if pid == 0 {
        return Err("pid 0 is not allowed".to_string());
    }
    Ok(pid)
}

/// Parse a palette line (with or without the leading \`:\`).
pub fn parse(input: &str) -> std::result::Result<Command, String> {
    let trimmed = input.trim();
    let trimmed = trimmed.strip_prefix(':').unwrap_or(trimmed);
    let tokens = tokenize(trimmed)?;
    let Some(name) = tokens.first() else {
        return Err("empty command".to_string());
    };
    let name = name.to_lowercase();
    let args = &tokens[1..];
    let argument = |index: usize, what: &str| -> std::result::Result<&str, String> {
        args.get(index)
            .map(String::as_str)
            .ok_or_else(|| format!("missing {what}"))
    };
    match name.as_str() {
        "help" | "h" | "?" => Ok(Command::Help),
        "quit" | "q" | "exit" => Ok(Command::Quit),
        "section" | "sec" | "goto" | "go" | "tab" => {
            let target = argument(0, "section")?;
            Section::parse(target)
                .map(Command::Section)
                .ok_or_else(|| format!("unknown section: {target:?}"))
        }
        "sort" | "order" => {
            let key = ProcessSort::parse(argument(0, "sort key")?)
                .ok_or_else(|| "sort key must be cpu/mem/pid/name/user/start".to_string())?;
            let descending = match args.get(1).map(String::as_str) {
                Some("asc" | "up") => Some(false),
                Some("desc" | "down") => Some(true),
                Some(other) => return Err(format!("unknown direction: {other:?}")),
                None => None,
            };
            Ok(Command::Sort { key, descending })
        }
        "filter" | "search" | "find" | "/" => {
            let text = args.join(" ");
            if text.is_empty() {
                return Err("filter needs text".to_string());
            }
            Ok(Command::Filter(text))
        }
        "clear" | "unfilter" => Ok(Command::ClearFilter),
        "export" | "dump" => {
            let mut format = ExportFormat::Json;
            let mut path = None;
            if let Some(first) = args.first() {
                if let Some(parsed) = ExportFormat::parse(first) {
                    format = parsed;
                } else {
                    path = Some(first.clone());
                }
            }
            if let Some(second) = args.get(1) {
                if path.is_some() {
                    return Err("export takes at most a format and a path".to_string());
                }
                path = Some(second.clone());
            }
            Ok(Command::Export { format, path })
        }
        "signal" | "sig" | "kill" => {
            let pid = parse_pid(argument(0, "pid")?)?;
            let signal = match args.get(1) {
                Some(value) => Signal::parse(value).map_err(|error| error.to_string())?,
                None => Signal::Term,
            };
            Ok(Command::Signal { pid, signal })
        }
        "nice" | "renice" => {
            let pid = parse_pid(argument(0, "pid")?)?;
            let nice: i32 = argument(1, "nice value")?
                .parse()
                .map_err(|_| "nice value must be an integer".to_string())?;
            if !(-20..=19).contains(&nice) {
                return Err("nice value must be within -20..=19".to_string());
            }
            Ok(Command::Nice { pid, nice })
        }
        "affinity" | "taskset" => {
            let pid = parse_pid(argument(0, "pid")?)?;
            let list = argument(1, "CPU list")?;
            let cpus = actions::parse_cpu_set(list).map_err(|error| error.to_string())?;
            Ok(Command::Affinity { pid, cpus })
        }
        "service" | "svc" | "unit" => {
            let name = argument(0, "service name")?.to_string();
            let action = ServiceAction::parse(argument(1, "service action")?)
                .map_err(|error| error.to_string())?;
            let scope = match args.get(2).map(String::as_str) {
                Some("--user" | "user") => Some(ServiceScope::User),
                Some("--system" | "system") => Some(ServiceScope::System),
                Some(other) => return Err(format!("unknown scope: {other:?}")),
                None => None,
            };
            Ok(Command::Service {
                name,
                action,
                scope,
            })
        }
        "disk" | "disks" => match argument(0, "disk action")?.to_lowercase().as_str() {
            "list" | "ls" => Ok(Command::DiskList),
            "mount" => Ok(Command::DiskMount(argument(1, "device")?.to_string())),
            "unmount" | "umount" => Ok(Command::DiskUnmount(argument(1, "device")?.to_string())),
            "format" => {
                let device = argument(1, "device")?.to_string();
                let filesystem = argument(2, "filesystem")?.to_string();
                let mut label = None;
                let mut index = 3;
                while index < args.len() {
                    match args[index].as_str() {
                        "--label" | "-L" => {
                            label = Some(
                                args.get(index + 1)
                                    .ok_or_else(|| "missing label value".to_string())?
                                    .clone(),
                            );
                            index += 2;
                        }
                        other => return Err(format!("unknown disk format option: {other:?}")),
                    }
                }
                Ok(Command::DiskFormat {
                    device,
                    filesystem,
                    label,
                })
            }
            "dd" => Ok(Command::DiskDd {
                image: argument(1, "image")?.to_string(),
                device: argument(2, "device")?.to_string(),
            }),
            "table" => Ok(Command::DiskTable(argument(1, "device")?.to_string())),
            "backup" => Ok(Command::DiskBackup(argument(1, "device")?.to_string())),
            "new-table" | "mklabel" => {
                let device = argument(1, "device")?.to_string();
                let label = args.get(2).cloned().unwrap_or_else(|| "gpt".into());
                Ok(Command::DiskPartition(partops::PartitionAction::NewTable {
                    device,
                    label,
                }))
            }
            "add" | "mkpart" => {
                let device = argument(1, "device")?.to_string();
                let start = argument(2, "start")?.to_string();
                let end = argument(3, "end")?.to_string();
                let mut fs_type = None;
                let mut index = 4;
                while index < args.len() {
                    match args[index].as_str() {
                        "--fs-type" | "--fs" => {
                            fs_type = Some(
                                args.get(index + 1)
                                    .ok_or_else(|| "missing filesystem type".to_string())?
                                    .clone(),
                            );
                            index += 2;
                        }
                        other => return Err(format!("unknown disk add option: {other:?}")),
                    }
                }
                Ok(Command::DiskPartition(partops::PartitionAction::Add {
                    device,
                    start,
                    end,
                    fs_type,
                }))
            }
            "delete" | "rm" => Ok(Command::DiskPartition(partops::PartitionAction::Delete {
                device: argument(1, "device")?.to_string(),
                number: parse_u32(argument(2, "partition number")?)?,
            })),
            "resize" | "resizepart" => {
                Ok(Command::DiskPartition(partops::PartitionAction::Resize {
                    device: argument(1, "device")?.to_string(),
                    number: parse_u32(argument(2, "partition number")?)?,
                    end: argument(3, "end")?.to_string(),
                }))
            }
            "flag" | "set" => Ok(Command::DiskPartition(partops::PartitionAction::SetFlag {
                device: argument(1, "device")?.to_string(),
                number: parse_u32(argument(2, "partition number")?)?,
                flag: argument(3, "flag")?.to_string(),
            })),
            "type" => Ok(Command::DiskPartition(partops::PartitionAction::SetType {
                device: argument(1, "device")?.to_string(),
                number: parse_u32(argument(2, "partition number")?)?,
                code: argument(3, "type code")?.to_string(),
            })),
            "merge" => Ok(Command::DiskPartition(partops::PartitionAction::Merge {
                device: argument(1, "device")?.to_string(),
                keep: parse_u32(argument(2, "keep partition")?)?,
                remove: parse_u32(argument(3, "remove partition")?)?,
                end: argument(4, "end")?.to_string(),
            })),
            "probe" | "reread" => Ok(Command::DiskPartition(partops::PartitionAction::Probe {
                device: argument(1, "device")?.to_string(),
            })),
            "repair-windows" | "repair" => {
                let mut esp = None;
                let mut windows = None;
                let mut table = None;
                let mut index = 1;
                let device = argument(1, "device")?.to_string();
                index += 1;
                while index < args.len() {
                    match args[index].as_str() {
                        "--esp" => {
                            esp = Some(parse_u32(
                                args.get(index + 1)
                                    .ok_or_else(|| "missing ESP number".to_string())?,
                            )?);
                            index += 2;
                        }
                        "--windows" => {
                            windows = Some(parse_u32(
                                args.get(index + 1)
                                    .ok_or_else(|| "missing Windows number".to_string())?,
                            )?);
                            index += 2;
                        }
                        "--table" => {
                            table = Some(
                                args.get(index + 1)
                                    .ok_or_else(|| "missing table type".to_string())?
                                    .clone(),
                            );
                            index += 2;
                        }
                        other => return Err(format!("unknown repair option: {other:?}")),
                    }
                }
                Ok(Command::DiskRepairWindows {
                    device,
                    esp,
                    windows,
                    table,
                })
            }
            other => Err(format!("unknown disk action: {other:?}")),
        },
        "net" | "network" => match argument(0, "network action")?.to_lowercase().as_str() {
            "show" | "status" => Ok(Command::NetShow(args.get(1).cloned())),
            "up" => Ok(Command::NetAction(netops::NetAction::Up(
                argument(1, "interface")?.to_string(),
            ))),
            "down" => Ok(Command::NetAction(netops::NetAction::Down(
                argument(1, "interface")?.to_string(),
            ))),
            "restart" => Ok(Command::NetAction(netops::NetAction::Restart(
                argument(1, "interface")?.to_string(),
            ))),
            "dns" => Ok(Command::NetAction(netops::NetAction::Dns(
                argument(1, "interface")?.to_string(),
                argument(2, "servers")?.to_string(),
            ))),
            "mtu" => Ok(Command::NetAction(netops::NetAction::Mtu(
                argument(1, "interface")?.to_string(),
                parse_u32(argument(2, "mtu")?)?,
            ))),
            "dhcp" => Ok(Command::NetAction(netops::NetAction::Dhcp(
                argument(1, "interface")?.to_string(),
            ))),
            "static" => Ok(Command::NetAction(netops::NetAction::Static {
                interface: argument(1, "interface")?.to_string(),
                address: argument(2, "address")?.to_string(),
                gateway: argument(3, "gateway")?.to_string(),
            })),
            "vpn" => match argument(1, "vpn action")?.to_lowercase().as_str() {
                "list" | "ls" => Ok(Command::NetVpnList),
                "up" => Ok(Command::NetAction(netops::NetAction::VpnUp(
                    argument(2, "vpn name")?.to_string(),
                ))),
                "down" => Ok(Command::NetAction(netops::NetAction::VpnDown(
                    argument(2, "vpn name")?.to_string(),
                ))),
                "edit" => Ok(Command::NetAction(netops::NetAction::VpnEdit(
                    argument(2, "vpn name")?.to_string(),
                ))),
                other => Err(format!("unknown vpn action: {other:?}")),
            },
            "proxy" => match argument(1, "proxy action")?.to_lowercase().as_str() {
                "show" | "status" => Ok(Command::NetProxyShow),
                "set" => Ok(Command::NetAction(netops::NetAction::ProxySet {
                    interface: argument(2, "interface")?.to_string(),
                    url: argument(3, "proxy url")?.to_string(),
                })),
                "off" | "none" => Ok(Command::NetAction(netops::NetAction::ProxyOff {
                    interface: argument(2, "interface")?.to_string(),
                })),
                other => Err(format!("unknown proxy action: {other:?}")),
            },
            "networking" => match argument(1, "on/off")?.to_lowercase().as_str() {
                "on" => Ok(Command::NetAction(netops::NetAction::Networking(true))),
                "off" => Ok(Command::NetAction(netops::NetAction::Networking(false))),
                _ => Err("networking expects on or off".to_string()),
            },
            "mirror" | "source" | "sources" => Ok(Command::NetAction(netops::NetAction::Mirror)),
            "mirror-edit" | "edit-mirror" => Ok(Command::NetAction(netops::NetAction::MirrorEdit)),
            other => Err(format!("unknown network action: {other:?}")),
        },
        "files" | "file-browser" | "browse" => {
            Ok(Command::Files(args.first().map(std::path::PathBuf::from)))
        }
        "refresh" | "interval" => {
            let value: u64 = argument(0, "interval in ms")?
                .parse()
                .map_err(|_| "interval must be a number in milliseconds".to_string())?;
            Ok(Command::Refresh(value))
        }
        "pause" => Ok(Command::Pause),
        "resume" | "unpause" => Ok(Command::Resume),
        "theme" | "colors" => {
            let value = argument(0, "theme")?.to_lowercase();
            if !matches!(value.as_str(), "dark" | "light" | "auto") {
                return Err("theme must be dark/light/auto".to_string());
            }
            Ok(Command::Theme(value))
        }
        "lang" | "language" => {
            let value = argument(0, "language")?;
            Lang::parse(value)
                .map(Command::Language)
                .ok_or_else(|| "language must be zh or en".to_string())
        }
        "watch" | "pin" => {
            let value = argument(0, "pid or off")?;
            if matches!(value, "off" | "none" | "0") {
                Ok(Command::Watch(None))
            } else {
                Ok(Command::Watch(Some(parse_pid(value)?)))
            }
        }
        "follow" | "focus" => match argument(0, "on/off")?.to_lowercase().as_str() {
            "on" | "yes" | "true" => Ok(Command::FollowFocus(true)),
            "off" | "no" | "false" => Ok(Command::FollowFocus(false)),
            _ => Err("follow expects on or off".to_string()),
        },
        "sysctl" => match argument(0, "get/set/list")?.to_lowercase().as_str() {
            "get" => Ok(Command::SysctlGet(argument(1, "key")?.to_string())),
            "set" => Ok(Command::SysctlSet {
                key: argument(1, "key")?.to_string(),
                value: args.get(2).cloned().ok_or("missing value")?,
            }),
            "list" => Ok(Command::SysctlList(
                args.get(1).cloned().unwrap_or_default(),
            )),
            other => Err(format!("unknown sysctl action: {other:?}")),
        },
        "save" | "write" | "config-save" => Ok(Command::SaveConfig),
        other => Err(format!("unknown command: {other}")),
    }
}

/// Short hint shown under the palette input while typing.
pub fn guide_for(input: &str, lang: Lang) -> Option<String> {
    let first = suggestions(input, 1).first().copied()?;
    Some(format!(
        "{} · {}",
        first.usage,
        tr(lang, first.summary_zh, first.summary_en)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_handles_quotes_and_escapes() {
        assert_eq!(
            tokenize("export json \"/tmp/my file.json\"").unwrap(),
            vec!["export", "json", "/tmp/my file.json"]
        );
        assert_eq!(
            tokenize("filter 'hello world'").unwrap(),
            vec!["filter", "hello world"]
        );
        assert_eq!(tokenize(r"filter a\ b").unwrap(), vec!["filter", "a b"]);
        assert_eq!(tokenize("a ''").unwrap(), vec!["a", ""]);
        assert!(tokenize("filter 'oops").is_err());
    }

    #[test]
    fn parses_navigation_and_sorting() {
        assert_eq!(
            parse(":section processes").unwrap(),
            Command::Section(Section::Processes)
        );
        assert_eq!(parse("goto 3").unwrap(), Command::Section(Section::Disks));
        assert_eq!(
            parse("sort mem desc").unwrap(),
            Command::Sort {
                key: ProcessSort::Mem,
                descending: Some(true)
            }
        );
        assert_eq!(
            parse("sort cpu").unwrap(),
            Command::Sort {
                key: ProcessSort::Cpu,
                descending: None
            }
        );
        assert!(parse("sort nonsense").is_err());
        assert!(parse("section 99").is_err());
    }

    #[test]
    fn parses_process_actions() {
        assert_eq!(
            parse("kill 4242").unwrap(),
            Command::Signal {
                pid: 4242,
                signal: Signal::Term
            }
        );
        assert_eq!(
            parse("signal 42 SIGKILL").unwrap(),
            Command::Signal {
                pid: 42,
                signal: Signal::Kill
            }
        );
        assert_eq!(
            parse("nice 42 10").unwrap(),
            Command::Nice { pid: 42, nice: 10 }
        );
        assert_eq!(
            parse("affinity 42 0-2,5").unwrap(),
            Command::Affinity {
                pid: 42,
                cpus: vec![0, 1, 2, 5]
            }
        );
        assert!(parse("kill").is_err());
        assert!(parse("kill 1").is_ok()); // refused later by the action layer
        assert!(parse("nice 42 99").is_err());
    }

    #[test]
    fn parses_services_and_settings() {
        assert_eq!(
            parse("service nginx restart --user").unwrap(),
            Command::Service {
                name: "nginx".into(),
                action: ServiceAction::Restart,
                scope: Some(ServiceScope::User)
            }
        );
        assert_eq!(
            parse("theme light").unwrap(),
            Command::Theme("light".into())
        );
        assert!(parse("theme neon").is_err());
        assert_eq!(parse("lang en").unwrap(), Command::Language(Lang::En));
        assert!(parse("lang de").is_err());
        assert_eq!(parse("pause").unwrap(), Command::Pause);
        assert_eq!(parse("refresh 500").unwrap(), Command::Refresh(500));
        assert_eq!(parse("watch off").unwrap(), Command::Watch(None));
        assert_eq!(parse("follow on").unwrap(), Command::FollowFocus(true));
        assert_eq!(
            parse("sysctl get vm.swappiness").unwrap(),
            Command::SysctlGet("vm.swappiness".into())
        );
        assert_eq!(
            parse("sysctl set vm.swappiness 10").unwrap(),
            Command::SysctlSet {
                key: "vm.swappiness".into(),
                value: "10".into()
            }
        );
        assert_eq!(parse("save").unwrap(), Command::SaveConfig);
    }

    #[test]
    fn parses_disk_commands() {
        assert_eq!(parse("disk list").unwrap(), Command::DiskList);
        assert_eq!(
            parse("disk mount /dev/sdb1").unwrap(),
            Command::DiskMount("/dev/sdb1".into())
        );
        assert_eq!(
            parse("disk format /dev/sdb1 exfat --label USB").unwrap(),
            Command::DiskFormat {
                device: "/dev/sdb1".into(),
                filesystem: "exfat".into(),
                label: Some("USB".into()),
            }
        );
        assert_eq!(
            parse("disk dd ~/boot.iso /dev/sdb").unwrap(),
            Command::DiskDd {
                image: "~/boot.iso".into(),
                device: "/dev/sdb".into(),
            }
        );
        assert!(parse("disk format /dev/sdb1").is_err());
        assert!(parse("disk explode").is_err());
    }

    #[test]
    fn parses_export_forms() {
        assert_eq!(
            parse("export json /tmp/a.json").unwrap(),
            Command::Export {
                format: ExportFormat::Json,
                path: Some("/tmp/a.json".into())
            }
        );
        assert_eq!(
            parse("export /tmp/a.json").unwrap(),
            Command::Export {
                format: ExportFormat::Json,
                path: Some("/tmp/a.json".into())
            }
        );
        assert_eq!(
            parse("export csv").unwrap(),
            Command::Export {
                format: ExportFormat::Csv,
                path: None
            }
        );
        assert_eq!(
            parse("export").unwrap(),
            Command::Export {
                format: ExportFormat::Json,
                path: None
            }
        );
    }

    #[test]
    fn suggestions_and_guides_work_in_both_languages() {
        let all = suggestions("", 100);
        assert!(all.len() >= 15);
        let filtered = suggestions("serv", 10);
        assert!(filtered.iter().any(|entry| entry.usage.contains("service")));
        assert!(suggestions("zzz", 10).is_empty());
        let guide_zh = guide_for("sort", Lang::Zh).unwrap();
        assert!(guide_zh.contains("排序"));
        let guide_en = guide_for("sort", Lang::En).unwrap();
        assert!(guide_en.contains("sort processes"));
    }

    #[test]
    fn unknown_commands_fail_with_a_hint() {
        let error = parse("frobnicate").unwrap_err();
        assert!(error.contains("unknown command"));
    }
}
