//! NetworkManager inspection and guarded network/VPN/proxy changes.

use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::actions::{ActionMessage, CommandSpec};
use crate::desktop;
use crate::error::{Error, Result};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VpnInfo {
    pub name: String,
    pub kind: String,
    pub device: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProxyInfo {
    pub http: Option<String>,
    pub https: Option<String>,
    pub all: Option<String>,
    pub no_proxy: Option<String>,
    pub nmcli: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkDetails {
    pub interface: String,
    pub connection: Option<String>,
    pub state: String,
    pub addresses: Vec<String>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub mtu: Option<u64>,
    pub vpns: Vec<VpnInfo>,
    pub proxy: ProxyInfo,
}

pub fn nmcli_available() -> bool {
    which("nmcli").is_some()
}

fn which(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn command(program: &str, args: &[&str]) -> CommandSpec {
    CommandSpec {
        program: program.to_string(),
        args: args.iter().map(|arg| (*arg).to_string()).collect(),
    }
}

fn nmcli(args: &[&str]) -> CommandSpec {
    command("nmcli", args)
}

pub fn interfaces() -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        let native = crate::nm_dbus::interfaces();
        if !native.is_empty() {
            return native;
        }
    }
    let output = match Command::new("nmcli")
        .args(["-t", "-f", "DEVICE", "device", "status"])
        .output()
    {
        Ok(output) if output.status.success() => output,
        _ => return Vec::new(),
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.split(':').next().unwrap_or("").trim().to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

fn connection_proxy(connection: &str) -> Option<String> {
    let output = Command::new("nmcli")
        .args([
            "-t",
            "-f",
            "proxy.method,proxy.http,proxy.https",
            "connection",
            "show",
            connection,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut method = None;
    let mut http = None;
    let mut https = None;
    for line in text.lines() {
        if let Some((key, value)) = line.split_once(':') {
            match key {
                "proxy.method" => method = Some(value.trim().to_string()),
                "proxy.http" => http = Some(value.trim().to_string()),
                "proxy.https" => https = Some(value.trim().to_string()),
                _ => {}
            }
        }
    }
    if method.as_deref() == Some("none") {
        return None;
    }
    http.filter(|value| !value.is_empty())
        .or_else(|| https.filter(|value| !value.is_empty()))
        .map(|value| format!("nmcli: {value}"))
}

pub fn connection_name(interface: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    if let Some(name) = crate::nm_dbus::connection_name(interface) {
        return Some(name);
    }
    let output = Command::new("nmcli")
        .args([
            "-t",
            "-f",
            "GENERAL.CONNECTION",
            "device",
            "show",
            interface,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .find_map(|line| line.strip_prefix("GENERAL.CONNECTION:"))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn nmcli_fields(interface: &str, fields: &str) -> Vec<(String, String)> {
    let output = Command::new("nmcli")
        .args(["-t", "-f", fields, "device", "show", interface])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.to_string(), value.trim().to_string()))
        .collect()
}

pub fn vpns() -> Vec<VpnInfo> {
    let output = match Command::new("nmcli")
        .args(["-t", "-f", "NAME,TYPE,DEVICE", "connection", "show"])
        .output()
    {
        Ok(output) if output.status.success() => output,
        _ => return Vec::new(),
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, ':');
            let name = fields.next()?.to_string();
            let kind = fields.next()?.to_string();
            let device = fields.next().map(|value| value.trim().to_string());
            if kind == "vpn" || kind == "wireguard" {
                Some(VpnInfo {
                    name,
                    kind,
                    device: device.filter(|value| !value.is_empty()),
                })
            } else {
                None
            }
        })
        .collect()
}

pub fn proxy() -> ProxyInfo {
    let env = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|value| !value.trim().is_empty())
    };
    ProxyInfo {
        http: env("http_proxy").or_else(|| env("HTTP_PROXY")),
        https: env("https_proxy").or_else(|| env("HTTPS_PROXY")),
        all: env("all_proxy").or_else(|| env("ALL_PROXY")),
        no_proxy: env("no_proxy").or_else(|| env("NO_PROXY")),
        nmcli: None,
    }
}

pub fn inspect(interface: &str) -> Result<NetworkDetails> {
    if interface.is_empty() || interface.contains(char::is_whitespace) {
        return Err(Error::invalid("invalid network interface"));
    }
    #[cfg(target_os = "linux")]
    if let Some(mut details) = crate::nm_dbus::inspect(interface) {
        details.vpns = vpns();
        details.proxy = proxy();
        if let Some(connection) = &details.connection
            && let Some(proxy) = connection_proxy(connection)
        {
            details.proxy.nmcli = Some(proxy);
        }
        return Ok(details);
    }
    let fields = nmcli_fields(
        interface,
        "GENERAL.STATE,GENERAL.CONNECTION,IP4.GATEWAY,IP4.DNS,IP4.ADDRESS,IP6.ADDRESS",
    );
    let mut details = NetworkDetails {
        interface: interface.to_string(),
        vpns: vpns(),
        proxy: proxy(),
        ..Default::default()
    };
    for (key, value) in fields {
        match key.as_str() {
            "GENERAL.STATE" => details.state = value,
            "GENERAL.CONNECTION" => {
                if !value.is_empty() {
                    details.connection = Some(value);
                }
            }
            "IP4.GATEWAY" => {
                if !value.is_empty() {
                    details.gateway = Some(value);
                }
            }
            key if key.starts_with("IP4.DNS") => {
                if !value.is_empty() {
                    details.dns.push(value);
                }
            }
            key if (key.starts_with("IP4.ADDRESS") || key.starts_with("IP6.ADDRESS"))
                && !value.is_empty() =>
            {
                details.addresses.push(value);
            }
            _ => {}
        }
    }
    if let Some(connection) = &details.connection
        && let Some(proxy) = connection_proxy(connection)
    {
        details.proxy.nmcli = Some(proxy);
    }
    Ok(details)
}

fn validate_interface(interface: &str) -> Result<()> {
    if interface.is_empty()
        || !interface
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | ':'))
    {
        return Err(Error::invalid(format!("invalid interface: {interface:?}")));
    }
    Ok(())
}

pub fn resolve_connection(interface: &str) -> Result<String> {
    connection_name(interface).ok_or_else(|| {
        Error::NotFound(format!(
            "no NetworkManager connection for interface {interface}"
        ))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetAction {
    Up(String),
    Down(String),
    Restart(String),
    Dns(String, String),
    Mtu(String, u32),
    Dhcp(String),
    Static {
        interface: String,
        address: String,
        gateway: String,
    },
    VpnUp(String),
    VpnDown(String),
    VpnEdit(String),
    ProxySet {
        interface: String,
        url: String,
    },
    ProxyOff {
        interface: String,
    },
    Networking(bool),
    Mirror,
    MirrorEdit,
}

impl NetAction {
    pub fn describe(&self) -> String {
        match self {
            Self::Up(interface) => format!("bring up {interface}"),
            Self::Down(interface) => format!("take down {interface}"),
            Self::Restart(interface) => format!("restart {interface}"),
            Self::Dns(interface, servers) => format!("set DNS on {interface} to {servers}"),
            Self::Mtu(interface, mtu) => format!("set MTU on {interface} to {mtu}"),
            Self::Dhcp(interface) => format!("switch {interface} to DHCP"),
            Self::Static {
                interface,
                address,
                gateway,
            } => {
                format!("set {interface} static {address} via {gateway}")
            }
            Self::VpnUp(name) => format!("bring VPN {name} up"),
            Self::VpnDown(name) => format!("bring VPN {name} down"),
            Self::VpnEdit(name) => format!("edit VPN {name}"),
            Self::ProxySet { interface, url } => {
                format!("set proxy {url} on {interface}")
            }
            Self::ProxyOff { interface } => format!("disable proxy on {interface}"),
            Self::Networking(on) => {
                format!("turn NetworkManager {}", if *on { "on" } else { "off" })
            }
            Self::Mirror => "show package mirror commands".into(),
            Self::MirrorEdit => "edit /etc/pacman.d/mirrorlist".into(),
        }
    }
}

pub fn commands(action: &NetAction) -> Result<Vec<CommandSpec>> {
    match action.clone() {
        NetAction::Up(interface) => {
            validate_interface(&interface)?;
            Ok(vec![nmcli(&["device", "connect", &interface])])
        }
        NetAction::Down(interface) => {
            validate_interface(&interface)?;
            Ok(vec![nmcli(&["device", "disconnect", &interface])])
        }
        NetAction::Restart(interface) => {
            validate_interface(&interface)?;
            Ok(vec![
                nmcli(&["device", "disconnect", &interface]),
                nmcli(&["device", "connect", &interface]),
            ])
        }
        NetAction::Dns(interface, servers) => {
            validate_interface(&interface)?;
            if servers.is_empty()
                || !servers
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | ':' | ',' | ' '))
            {
                return Err(Error::invalid("invalid DNS server list"));
            }
            let connection = resolve_connection(&interface)?;
            Ok(vec![
                nmcli(&["connection", "modify", &connection, "ipv4.dns", &servers]),
                nmcli(&["connection", "up", &connection]),
            ])
        }
        NetAction::Mtu(interface, mtu) => {
            validate_interface(&interface)?;
            if !(576..=9000).contains(&mtu) {
                return Err(Error::invalid("MTU must be between 576 and 9000"));
            }
            Ok(vec![command(
                "ip",
                &["link", "set", "dev", &interface, "mtu", &mtu.to_string()],
            )])
        }
        NetAction::Dhcp(interface) => {
            validate_interface(&interface)?;
            let connection = resolve_connection(&interface)?;
            Ok(vec![
                nmcli(&[
                    "connection",
                    "modify",
                    &connection,
                    "ipv4.method",
                    "auto",
                    "ipv4.addresses",
                    "",
                    "ipv4.gateway",
                    "",
                ]),
                nmcli(&["connection", "up", &connection]),
            ])
        }
        NetAction::Static {
            interface,
            address,
            gateway,
        } => {
            validate_interface(&interface)?;
            for value in [&address, &gateway] {
                if value.is_empty()
                    || !value
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | ':' | '/' | '-'))
                {
                    return Err(Error::invalid(format!("invalid address: {value:?}")));
                }
            }
            let connection = resolve_connection(&interface)?;
            Ok(vec![
                nmcli(&[
                    "connection",
                    "modify",
                    &connection,
                    "ipv4.method",
                    "manual",
                    "ipv4.addresses",
                    &address,
                    "ipv4.gateway",
                    &gateway,
                ]),
                nmcli(&["connection", "up", &connection]),
            ])
        }
        NetAction::VpnUp(name) | NetAction::VpnDown(name) => {
            if name.is_empty() {
                return Err(Error::invalid("VPN name cannot be empty"));
            }
            let verb = if matches!(action, NetAction::VpnUp(_)) {
                "up"
            } else {
                "down"
            };
            Ok(vec![nmcli(&["connection", verb, &name])])
        }
        NetAction::VpnEdit(name) => {
            if name.is_empty() {
                return Err(Error::invalid("VPN name cannot be empty"));
            }
            Ok(Vec::new())
        }
        NetAction::ProxySet { interface, url } => {
            validate_interface(&interface)?;
            if !(url.starts_with("http://")
                || url.starts_with("https://")
                || url.starts_with("socks://")
                || url.starts_with("socks5://"))
            {
                return Err(Error::invalid(
                    "proxy must start with http://, https:// or socks://",
                ));
            }
            let connection = resolve_connection(&interface)?;
            Ok(vec![
                nmcli(&[
                    "connection",
                    "modify",
                    &connection,
                    "proxy.method",
                    "manual",
                    "proxy.http",
                    &url,
                    "proxy.https",
                    &url,
                ]),
                nmcli(&["connection", "up", &connection]),
            ])
        }
        NetAction::ProxyOff { interface } => {
            validate_interface(&interface)?;
            let connection = resolve_connection(&interface)?;
            Ok(vec![
                nmcli(&["connection", "modify", &connection, "proxy.method", "none"]),
                nmcli(&["connection", "up", &connection]),
            ])
        }
        NetAction::Networking(enabled) => Ok(vec![nmcli(&[
            "networking",
            if enabled { "on" } else { "off" },
        ])]),
        NetAction::Mirror | NetAction::MirrorEdit => Ok(Vec::new()),
    }
}

pub fn execute(action: &NetAction, dry_run: bool) -> Result<ActionMessage> {
    if matches!(action, NetAction::Mirror) {
        return Ok(ActionMessage::new(
            "sudoedit /etc/pacman.d/mirrorlist  然后 sudo pacman -Syy\n（Omarchy 也可用 omarchy-pkg-mirror，如果已安装）",
            "sudoedit /etc/pacman.d/mirrorlist  then sudo pacman -Syy\n(Omarchy: omarchy-pkg-mirror if installed)",
        ));
    }
    if let NetAction::VpnEdit(name) = action {
        if dry_run {
            return Ok(ActionMessage::new(
                format!("将运行 nmcli connection edit {name}"),
                format!("Would run nmcli connection edit {name}"),
            ));
        }
        if !desktop::is_root() {
            return Err(Error::Command(
                "editing a VPN requires root; use the TUI root prompt or sudo".into(),
            ));
        }
        let status = Command::new("nmcli")
            .args(["connection", "edit", name])
            .status()
            .map_err(|error| Error::Command(format!("cannot start nmcli: {error}")))?;
        if !status.success() {
            return Err(Error::Command(format!("nmcli exited with {status}")));
        }
        return Ok(ActionMessage::new(
            "VPN 连接已关闭编辑；修改会在保存后生效。",
            "VPN editor closed; changes apply after saving.",
        ));
    }
    if matches!(action, NetAction::MirrorEdit) {
        if dry_run {
            return Ok(ActionMessage::new(
                "将用 vi 编辑 /etc/pacman.d/mirrorlist",
                "Would edit /etc/pacman.d/mirrorlist with vi",
            ));
        }
        if !desktop::is_root() {
            return Err(Error::Command(
                "editing the mirror list requires root; use the TUI root prompt or sudo".into(),
            ));
        }
        let editor = std::env::var("EDITOR")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "vi".to_string());
        let status = Command::new(&editor)
            .arg("/etc/pacman.d/mirrorlist")
            .status()
            .map_err(|error| Error::Command(format!("cannot start {editor}: {error}")))?;
        if !status.success() {
            return Err(Error::Command(format!("{editor} exited with {status}")));
        }
        return Ok(ActionMessage::new(
            "镜像源文件已关闭；如需立即生效可运行 sudo pacman -Syy",
            "Mirror list closed; run sudo pacman -Syy to refresh package databases",
        ));
    }
    let commands = commands(action)?;
    let display = commands
        .iter()
        .map(CommandSpec::display)
        .collect::<Vec<_>>()
        .join("\n");
    if dry_run {
        return Ok(ActionMessage::new(
            format!("将执行:\n{display}"),
            format!("Would run:\n{display}"),
        ));
    }
    if !desktop::is_root() {
        return Err(Error::Command(
            "network configuration requires root; use the TUI root prompt or sudo".into(),
        ));
    }
    for command in commands {
        command.run()?;
    }
    Ok(ActionMessage::new(
        format!("网络操作完成:\n{display}"),
        format!("Network operation completed:\n{display}"),
    ))
}

pub fn cli_args(action: &NetAction) -> Vec<String> {
    let mut args = vec!["net".to_string()];
    match action {
        NetAction::Up(i) => args.extend(["up".into(), i.clone()]),
        NetAction::Down(i) => args.extend(["down".into(), i.clone()]),
        NetAction::Restart(i) => args.extend(["restart".into(), i.clone()]),
        NetAction::Dns(i, servers) => args.extend(["dns".into(), i.clone(), servers.clone()]),
        NetAction::Mtu(i, mtu) => args.extend(["mtu".into(), i.clone(), mtu.to_string()]),
        NetAction::Dhcp(i) => args.extend(["dhcp".into(), i.clone()]),
        NetAction::Static {
            interface,
            address,
            gateway,
        } => args.extend([
            "static".into(),
            interface.clone(),
            address.clone(),
            gateway.clone(),
        ]),
        NetAction::VpnUp(name) => args.extend(["vpn-up".into(), name.clone()]),
        NetAction::VpnDown(name) => args.extend(["vpn-down".into(), name.clone()]),
        NetAction::VpnEdit(name) => args.extend(["vpn-edit".into(), name.clone()]),
        NetAction::ProxySet { interface, url } => {
            args.extend(["proxy-set".into(), interface.clone(), url.clone()])
        }
        NetAction::ProxyOff { interface } => args.extend(["proxy-off".into(), interface.clone()]),
        NetAction::Networking(enabled) => args.push(if *enabled {
            "networking-on".into()
        } else {
            "networking-off".into()
        }),
        NetAction::Mirror => args.extend(["mirror".into()]),
        NetAction::MirrorEdit => args.extend(["mirror-edit".into()]),
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_commands_and_validation() {
        let up = commands(&NetAction::Up("wlan0".into())).unwrap();
        assert_eq!(up[0].program, "nmcli");
        assert_eq!(up[0].args, vec!["device", "connect", "wlan0"]);

        let restart = commands(&NetAction::Restart("wlan0".into())).unwrap();
        assert_eq!(restart.len(), 2);

        let mtu = commands(&NetAction::Mtu("wlan0".into(), 1500)).unwrap();
        assert_eq!(mtu[0].program, "ip");
        assert!(commands(&NetAction::Mtu("wlan0".into(), 100)).is_err());
        assert!(commands(&NetAction::Up("bad iface".into())).is_err());
        assert!(commands(&NetAction::VpnUp("".into())).is_err());
        assert!(
            commands(&NetAction::Networking(true)).unwrap()[0]
                .args
                .iter()
                .any(|arg| arg == "on")
        );
    }
}
