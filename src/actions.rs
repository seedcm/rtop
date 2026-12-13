//! Explicit, auditable mutations: signals, nice, CPU affinity, systemd units
//! and sysctl keys.
//!
//! Success messages are bilingual so the TUI/CLI can pick one; errors are
//! English technical detail. Dangerous targets (PID 1, rtop itself) are refused.

use std::process::Command;

use crate::error::{Error, Result};
use crate::i18n::Lang;
use crate::model::ServiceScope;

/// A success message in both supported languages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionMessage {
    pub zh: String,
    pub en: String,
}

impl ActionMessage {
    pub fn new(zh: impl Into<String>, en: impl Into<String>) -> Self {
        Self {
            zh: zh.into(),
            en: en.into(),
        }
    }

    pub fn text(&self, lang: Lang) -> &str {
        match lang {
            Lang::Zh => &self.zh,
            Lang::En => &self.en,
        }
    }
}

/// A portable subset of Unix signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Hup,
    Int,
    Quit,
    Kill,
    Usr1,
    Usr2,
    Term,
    Stop,
    Cont,
}

impl Signal {
    pub const ALL: [Signal; 9] = [
        Signal::Term,
        Signal::Kill,
        Signal::Int,
        Signal::Hup,
        Signal::Quit,
        Signal::Usr1,
        Signal::Usr2,
        Signal::Stop,
        Signal::Cont,
    ];

    pub fn parse(input: &str) -> Result<Self> {
        let normalized = input.trim().to_uppercase();
        let normalized = normalized.strip_prefix("SIG").unwrap_or(&normalized);
        match normalized {
            "HUP" | "1" => Ok(Signal::Hup),
            "INT" | "2" => Ok(Signal::Int),
            "QUIT" | "3" => Ok(Signal::Quit),
            "KILL" | "9" => Ok(Signal::Kill),
            "USR1" | "10" => Ok(Signal::Usr1),
            "USR2" | "12" => Ok(Signal::Usr2),
            "TERM" | "15" => Ok(Signal::Term),
            "STOP" | "19" => Ok(Signal::Stop),
            "CONT" | "18" => Ok(Signal::Cont),
            _ => Err(Error::invalid(format!(
                "unknown signal {input:?} (use TERM, KILL, INT, HUP, QUIT, USR1, USR2, STOP, CONT)"
            ))),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Signal::Hup => "SIGHUP",
            Signal::Int => "SIGINT",
            Signal::Quit => "SIGQUIT",
            Signal::Kill => "SIGKILL",
            Signal::Usr1 => "SIGUSR1",
            Signal::Usr2 => "SIGUSR2",
            Signal::Term => "SIGTERM",
            Signal::Stop => "SIGSTOP",
            Signal::Cont => "SIGCONT",
        }
    }

    pub fn short(self) -> &'static str {
        self.name().trim_start_matches("SIG")
    }

    pub fn description(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Signal::Hup, Lang::Zh) => "挂起/重载配置",
            (Signal::Hup, Lang::En) => "hang up / reload config",
            (Signal::Int, Lang::Zh) => "中断（Ctrl+C 语义）",
            (Signal::Int, Lang::En) => "interrupt (Ctrl+C)",
            (Signal::Quit, Lang::Zh) => "退出并生成 core",
            (Signal::Quit, Lang::En) => "quit and dump core",
            (Signal::Kill, Lang::Zh) => "强制杀死（不可捕获）",
            (Signal::Kill, Lang::En) => "force kill (uncatchable)",
            (Signal::Usr1, Lang::Zh) => "用户自定义 1",
            (Signal::Usr1, Lang::En) => "user-defined 1",
            (Signal::Usr2, Lang::Zh) => "用户自定义 2",
            (Signal::Usr2, Lang::En) => "user-defined 2",
            (Signal::Term, Lang::Zh) => "请求优雅退出（推荐）",
            (Signal::Term, Lang::En) => "graceful shutdown (recommended)",
            (Signal::Stop, Lang::Zh) => "暂停进程",
            (Signal::Stop, Lang::En) => "pause the process",
            (Signal::Cont, Lang::Zh) => "继续暂停的进程",
            (Signal::Cont, Lang::En) => "resume a stopped process",
        }
    }

    #[cfg(unix)]
    pub fn number(self) -> i32 {
        match self {
            Signal::Hup => libc::SIGHUP as i32,
            Signal::Int => libc::SIGINT as i32,
            Signal::Quit => libc::SIGQUIT as i32,
            Signal::Kill => libc::SIGKILL as i32,
            Signal::Usr1 => libc::SIGUSR1 as i32,
            Signal::Usr2 => libc::SIGUSR2 as i32,
            Signal::Term => libc::SIGTERM as i32,
            Signal::Stop => libc::SIGSTOP as i32,
            Signal::Cont => libc::SIGCONT as i32,
        }
    }

    #[cfg(windows)]
    pub fn number(self) -> i32 {
        match self {
            Signal::Kill => 9,
            _ => 15,
        }
    }
}

fn guard_pid(pid: u32) -> Result<()> {
    if pid == 0 {
        return Err(Error::invalid(
            "PID 0 targets a process group and is refused",
        ));
    }
    if pid == 1 {
        return Err(Error::invalid(
            "refusing to operate on PID 1 (init/systemd)",
        ));
    }
    if pid == std::process::id() {
        return Err(Error::invalid("refusing to operate on rtop itself"));
    }
    Ok(())
}

/// Send a signal to a process.
pub fn send_signal(pid: u32, signal: Signal) -> Result<ActionMessage> {
    guard_pid(pid)?;
    #[cfg(unix)]
    {
        let rc = unsafe { libc::kill(pid as libc::pid_t, signal.number()) };
        if rc == 0 {
            Ok(ActionMessage::new(
                format!("已向 PID {pid} 发送 {}", signal.name()),
                format!("Sent {} to PID {pid}", signal.name()),
            ))
        } else {
            let error = std::io::Error::last_os_error();
            let hint = match error.raw_os_error() {
                Some(libc::EPERM) => " (root or same-user privileges required)",
                Some(libc::ESRCH) => " (process does not exist)",
                _ => "",
            };
            Err(Error::Command(format!(
                "failed to send {} to PID {pid}: {error}{hint}",
                signal.name()
            )))
        }
    }
    #[cfg(windows)]
    {
        if !matches!(signal, Signal::Kill | Signal::Term) {
            return Err(Error::unsupported(
                "Windows only supports terminating processes (TERM/KILL)",
            ));
        }
        let output = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .output()
            .map_err(|error| Error::Command(format!("cannot run taskkill: {error}")))?;
        if output.status.success() {
            Ok(ActionMessage::new(
                format!("已终止 PID {pid}（taskkill）"),
                format!("Terminated PID {pid} with taskkill"),
            ))
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(Error::Command(format!(
                "failed to terminate PID {pid}: {stderr}"
            )))
        }
    }
}

#[cfg(unix)]
pub fn process_alive(pid: u32) -> bool {
    pid != 0 && unsafe { libc::kill(pid as libc::pid_t, 0) } == 0
}

#[cfg(windows)]
pub fn process_alive(pid: u32) -> bool {
    Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).contains(&pid.to_string()))
        .unwrap_or(false)
}

/// Change a process' nice value.
pub fn set_nice(pid: u32, nice: i32) -> Result<ActionMessage> {
    guard_pid(pid)?;
    if !(-20..=19).contains(&nice) {
        return Err(Error::invalid("nice must be within -20..=19"));
    }
    #[cfg(unix)]
    {
        let rc = unsafe { libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, nice) };
        if rc == 0 {
            Ok(ActionMessage::new(
                format!("已将 PID {pid} 的 nice 设置为 {nice}"),
                format!("Set nice of PID {pid} to {nice}"),
            ))
        } else {
            let error = std::io::Error::last_os_error();
            let hint = if error.raw_os_error() == Some(libc::EPERM) {
                " (lowering nice requires root/CAP_SYS_NICE)"
            } else {
                ""
            };
            Err(Error::Command(format!(
                "failed to set nice of PID {pid}: {error}{hint}"
            )))
        }
    }
    #[cfg(windows)]
    {
        let _ = (pid, nice);
        Err(Error::unsupported("Windows does not support nice"))
    }
}

/// Parse a CPU list such as \`0-3,6,8-9\`.
pub fn parse_cpu_set(input: &str) -> Result<Vec<usize>> {
    let input = input.trim();
    if input.is_empty() {
        return Err(Error::invalid("CPU list cannot be empty, e.g. 0-3,6"));
    }
    let mut cpus = Vec::new();
    for part in input.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(Error::invalid(format!("malformed CPU list: {input:?}")));
        }
        let (start, end) = match part.split_once('-') {
            Some((start, end)) => {
                let start: usize = start
                    .trim()
                    .parse()
                    .map_err(|_| Error::invalid(format!("invalid CPU id: {start:?}")))?;
                let end: usize = end
                    .trim()
                    .parse()
                    .map_err(|_| Error::invalid(format!("invalid CPU id: {end:?}")))?;
                if end < start {
                    return Err(Error::invalid(format!("inverted CPU range: {part:?}")));
                }
                (start, end)
            }
            None => {
                let cpu: usize = part
                    .parse()
                    .map_err(|_| Error::invalid(format!("invalid CPU id: {part:?}")))?;
                (cpu, cpu)
            }
        };
        if end >= 4096 {
            return Err(Error::invalid("CPU id too large (max 4095)"));
        }
        for cpu in start..=end {
            if !cpus.contains(&cpu) {
                cpus.push(cpu);
            }
        }
    }
    if cpus.len() > 1024 {
        return Err(Error::invalid("CPU list too long"));
    }
    cpus.sort_unstable();
    Ok(cpus)
}

/// Pin a process to a set of CPUs (Linux only).
pub fn set_affinity(pid: u32, cpus: &[usize]) -> Result<ActionMessage> {
    guard_pid(pid)?;
    if cpus.is_empty() {
        return Err(Error::invalid("at least one CPU is required"));
    }
    #[cfg(target_os = "linux")]
    {
        let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
        unsafe { libc::CPU_ZERO(&mut set) };
        for cpu in cpus {
            if *cpu >= libc::CPU_SETSIZE as usize {
                return Err(Error::invalid(format!("CPU {cpu} exceeds CPU_SETSIZE")));
            }
            unsafe { libc::CPU_SET(*cpu, &mut set) };
        }
        let rc = unsafe {
            libc::sched_setaffinity(
                pid as libc::pid_t,
                std::mem::size_of::<libc::cpu_set_t>(),
                &set,
            )
        };
        if rc == 0 {
            let list = cpus
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",");
            Ok(ActionMessage::new(
                format!("已将 PID {pid} 绑定到 CPU {list}"),
                format!("Pinned PID {pid} to CPU {list}"),
            ))
        } else {
            let error = std::io::Error::last_os_error();
            Err(Error::Command(format!(
                "failed to set CPU affinity of PID {pid}: {error}"
            )))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (pid, cpus);
        Err(Error::unsupported(
            "CPU affinity is only supported on Linux",
        ))
    }
}

/// systemd unit operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

impl ServiceAction {
    pub const ALL: [ServiceAction; 5] = [
        ServiceAction::Restart,
        ServiceAction::Start,
        ServiceAction::Stop,
        ServiceAction::Enable,
        ServiceAction::Disable,
    ];

    pub fn parse(input: &str) -> Result<Self> {
        match input.trim().to_lowercase().as_str() {
            "start" | "s" => Ok(ServiceAction::Start),
            "stop" => Ok(ServiceAction::Stop),
            "restart" | "r" => Ok(ServiceAction::Restart),
            "enable" => Ok(ServiceAction::Enable),
            "disable" => Ok(ServiceAction::Disable),
            _ => Err(Error::invalid(format!(
                "unknown service action {input:?} (start/stop/restart/enable/disable)"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ServiceAction::Start => "start",
            ServiceAction::Stop => "stop",
            ServiceAction::Restart => "restart",
            ServiceAction::Enable => "enable",
            ServiceAction::Disable => "disable",
        }
    }

    pub fn verb(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (ServiceAction::Start, Lang::Zh) => "启动",
            (ServiceAction::Start, Lang::En) => "start",
            (ServiceAction::Stop, Lang::Zh) => "停止",
            (ServiceAction::Stop, Lang::En) => "stop",
            (ServiceAction::Restart, Lang::Zh) => "重启",
            (ServiceAction::Restart, Lang::En) => "restart",
            (ServiceAction::Enable, Lang::Zh) => "启用",
            (ServiceAction::Enable, Lang::En) => "enable",
            (ServiceAction::Disable, Lang::Zh) => "禁用",
            (ServiceAction::Disable, Lang::En) => "disable",
        }
    }

    pub fn description(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (ServiceAction::Start, Lang::Zh) => "立即启动服务",
            (ServiceAction::Start, Lang::En) => "start the service now",
            (ServiceAction::Stop, Lang::Zh) => "立即停止服务",
            (ServiceAction::Stop, Lang::En) => "stop the service now",
            (ServiceAction::Restart, Lang::Zh) => "重启服务（先停后启）",
            (ServiceAction::Restart, Lang::En) => "restart the service",
            (ServiceAction::Enable, Lang::Zh) => "开机自动启动",
            (ServiceAction::Enable, Lang::En) => "enable at boot",
            (ServiceAction::Disable, Lang::Zh) => "取消开机自启",
            (ServiceAction::Disable, Lang::En) => "disable at boot",
        }
    }

    pub fn is_destructive(self) -> bool {
        matches!(
            self,
            ServiceAction::Stop | ServiceAction::Restart | ServiceAction::Disable
        )
    }
}

fn unit_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::invalid("service name cannot be empty"));
    }
    if name.len() > 256 {
        return Err(Error::invalid("service name is too long"));
    }
    if name.starts_with('-')
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | ':' | '-'))
    {
        return Err(Error::invalid(format!("invalid service name: {name:?}")));
    }
    Ok(if name.ends_with(".service") {
        name.to_string()
    } else {
        format!("{name}.service")
    })
}

/// A resolved external command, kept separate so injection checks are testable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

impl CommandSpec {
    pub fn display(&self) -> String {
        if self.args.is_empty() {
            self.program.clone()
        } else {
            format!("{} {}", self.program, self.args.join(" "))
        }
    }

    pub fn run(&self) -> Result<String> {
        let output = Command::new(&self.program)
            .args(&self.args)
            .output()
            .map_err(|error| Error::Command(format!("cannot run {}: {error}", self.display())))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(Error::Command(if stderr.is_empty() {
                format!("{} exited with {}", self.display(), output.status)
            } else {
                format!("{} failed: {stderr}", self.display())
            }))
        }
    }
}

pub fn service_command(
    name: &str,
    action: ServiceAction,
    scope: ServiceScope,
) -> Result<CommandSpec> {
    let unit = unit_name(name)?;
    let mut args = Vec::new();
    if scope == ServiceScope::User {
        args.push("--user".to_string());
    }
    args.push(action.as_str().to_string());
    args.push(unit);
    Ok(CommandSpec {
        program: "systemctl".to_string(),
        args,
    })
}

pub fn run_service_action(
    name: &str,
    action: ServiceAction,
    scope: ServiceScope,
) -> Result<ActionMessage> {
    let spec = service_command(name, action, scope)?;
    spec.run()?;
    let scope_zh = match scope {
        ServiceScope::System => "系统",
        ServiceScope::User => "用户",
    };
    Ok(ActionMessage::new(
        format!(
            "已{} {scope_zh}服务 {}",
            action.verb(Lang::Zh),
            name.trim_end_matches(".service")
        ),
        format!(
            "{} {} {} service",
            match action {
                ServiceAction::Start => "Started",
                ServiceAction::Stop => "Stopped",
                ServiceAction::Restart => "Restarted",
                ServiceAction::Enable => "Enabled",
                ServiceAction::Disable => "Disabled",
            },
            scope.as_str(),
            name.trim_end_matches(".service")
        ),
    ))
}

pub fn sysctl_get(key: &str) -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        crate::collect::linux::sysctl_read(key)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = key;
        Err(Error::unsupported("sysctl is only available on Linux"))
    }
}

pub fn sysctl_set(key: &str, value: &str) -> Result<ActionMessage> {
    #[cfg(target_os = "linux")]
    {
        crate::collect::linux::sysctl_write(key, value)?;
        Ok(ActionMessage::new(
            format!("已设置 {key} = {value}"),
            format!("Set {key} = {value}"),
        ))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (key, value);
        Err(Error::unsupported("sysctl is only available on Linux"))
    }
}

pub fn sysctl_list(prefix: &str) -> Result<Vec<(String, String)>> {
    #[cfg(target_os = "linux")]
    {
        let mut entries = crate::collect::linux::sysctl_list(prefix);
        entries.retain(|(key, _)| key.starts_with(prefix));
        Ok(entries)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = prefix;
        Err(Error::unsupported("sysctl is only available on Linux"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ServiceScope;

    #[test]
    fn signals_parse_in_all_common_spellings() {
        assert_eq!(Signal::parse("TERM").unwrap(), Signal::Term);
        assert_eq!(Signal::parse("sigterm").unwrap(), Signal::Term);
        assert_eq!(Signal::parse(" 15 ").unwrap(), Signal::Term);
        assert_eq!(Signal::parse("KILL").unwrap(), Signal::Kill);
        assert_eq!(Signal::parse("9").unwrap(), Signal::Kill);
        assert_eq!(Signal::parse("usr1").unwrap(), Signal::Usr1);
        assert!(Signal::parse("SIGFOO").is_err());
        assert_eq!(Signal::Term.name(), "SIGTERM");
        assert_eq!(Signal::Term.short(), "TERM");
        assert_eq!(Signal::ALL.len(), 9);
        assert!(!Signal::Term.description(Lang::En).is_empty());
    }

    #[test]
    fn dangerous_pids_are_refused() {
        assert!(send_signal(0, Signal::Term).is_err());
        assert!(send_signal(1, Signal::Term).is_err());
        assert!(send_signal(std::process::id(), Signal::Term).is_err());
        assert!(set_nice(1, 5).is_err());
        assert!(set_nice(0, 5).is_err());
        assert!(set_nice(42, 99).is_err());
        assert!(set_affinity(std::process::id(), &[0]).is_err());
    }

    #[test]
    fn nice_bounds_are_validated() {
        let error = set_nice(12345, 20).unwrap_err();
        assert!(error.to_string().contains("nice"));
    }

    #[test]
    fn cpu_set_parsing() {
        assert_eq!(
            parse_cpu_set("0-3,6,8-9").unwrap(),
            vec![0, 1, 2, 3, 6, 8, 9]
        );
        assert_eq!(parse_cpu_set("3,1,1").unwrap(), vec![1, 3]);
        assert!(parse_cpu_set("").is_err());
        assert!(parse_cpu_set("3-1").is_err());
        assert!(parse_cpu_set("0,,2").is_err());
        assert!(parse_cpu_set("9999").is_err());
        assert!(parse_cpu_set("abc").is_err());
    }

    #[test]
    fn service_commands_are_built_safely() {
        let spec = service_command("sshd", ServiceAction::Restart, ServiceScope::System).unwrap();
        assert_eq!(spec.program, "systemctl");
        assert_eq!(spec.args, vec!["restart", "sshd.service"]);
        let spec =
            service_command("my-app.service", ServiceAction::Start, ServiceScope::User).unwrap();
        assert_eq!(spec.args, vec!["--user", "start", "my-app.service"]);
        assert_eq!(spec.display(), "systemctl --user start my-app.service");
        assert!(service_command("; rm -rf /", ServiceAction::Start, ServiceScope::System).is_err());
        assert!(service_command("-H", ServiceAction::Start, ServiceScope::System).is_err());
        assert!(service_command("", ServiceAction::Start, ServiceScope::System).is_err());
        assert!(service_command("a b", ServiceAction::Start, ServiceScope::System).is_err());
    }

    #[test]
    fn service_actions_parse_and_describe() {
        assert_eq!(
            ServiceAction::parse("RESTART").unwrap(),
            ServiceAction::Restart
        );
        assert_eq!(ServiceAction::parse("stop").unwrap(), ServiceAction::Stop);
        assert!(ServiceAction::parse("explode").is_err());
        assert!(ServiceAction::Stop.is_destructive());
        assert!(!ServiceAction::Start.is_destructive());
        assert_eq!(ServiceAction::Restart.verb(Lang::Zh), "重启");
        assert_eq!(ServiceAction::Restart.verb(Lang::En), "restart");
        assert!(
            ServiceAction::Restart
                .description(Lang::En)
                .contains("restart")
        );
    }

    #[test]
    fn action_messages_are_bilingual() {
        let message = ActionMessage::new("完成", "done");
        assert_eq!(message.text(Lang::Zh), "完成");
        assert_eq!(message.text(Lang::En), "done");
    }

    #[cfg(unix)]
    #[test]
    fn sends_sigterm_to_child() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        assert!(process_alive(pid));
        let message = send_signal(pid, Signal::Term).unwrap();
        assert!(message.text(Lang::En).contains("Sent"));
        let status = child.wait().unwrap();
        assert!(!status.success());
        assert!(!process_alive(pid));
    }

    #[cfg(unix)]
    #[test]
    fn we_are_alive() {
        assert!(process_alive(std::process::id()));
        assert!(!process_alive(0));
    }
}
