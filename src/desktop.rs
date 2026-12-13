//! Desktop integration: floating popups, focus-watch windows and Omarchy /
//! Hyprland global hotkeys.
//!
//! Everything here is explicit: window rules and keybindings are generated into
//! a dedicated file and validated with hyprctl reload plus hyprctl configerrors
//! before reporting success. A backup is kept and restored if Hyprland rejects
//! the configuration.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::i18n::{Lang, tr};
use crate::model::{FocusInfo, Section};

pub const POPUP_APP_ID: &str = "rtop-popup";
pub const WATCH_APP_ID: &str = "rtop-watch";

/// One external command, kept separate from execution so it can be tested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPlan {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl CommandPlan {
    pub fn display(&self) -> String {
        let mut parts = vec![shell_quote(&self.program.display().to_string())];
        parts.extend(self.args.iter().map(|arg| shell_quote(arg)));
        parts.join(" ")
    }

    /// Start the process and detach. The terminal emulator owns its pty.
    pub fn spawn_detached(&self) -> Result<u32> {
        let child = Command::new(&self.program)
            .args(&self.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                Error::Command(format!("cannot start {}: {error}", self.program.display()))
            })?;
        Ok(child.id())
    }
}

/// Terminals with known app-id/class flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Terminal {
    Foot,
    Kitty,
    Alacritty,
    Ghostty,
    Wezterm,
    Xterm,
}

impl Terminal {
    pub fn name(self) -> &'static str {
        match self {
            Terminal::Foot => "foot",
            Terminal::Kitty => "kitty",
            Terminal::Alacritty => "alacritty",
            Terminal::Ghostty => "ghostty",
            Terminal::Wezterm => "wezterm",
            Terminal::Xterm => "xterm",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "foot" => Some(Terminal::Foot),
            "kitty" => Some(Terminal::Kitty),
            "alacritty" => Some(Terminal::Alacritty),
            "ghostty" => Some(Terminal::Ghostty),
            "wezterm" => Some(Terminal::Wezterm),
            "xterm" | "xterm-256color" => Some(Terminal::Xterm),
            _ => None,
        }
    }

    fn args(self, app_id: &str, title: &str, command: &[String]) -> Vec<String> {
        match self {
            Terminal::Foot => {
                let mut args = vec![
                    format!("--app-id={app_id}"),
                    format!("--title={title}"),
                    "-e".to_string(),
                ];
                args.extend(command.iter().cloned());
                args
            }
            Terminal::Kitty => {
                let mut args = vec![
                    "--class".to_string(),
                    app_id.to_string(),
                    "--title".to_string(),
                    title.to_string(),
                ];
                args.extend(command.iter().cloned());
                args
            }
            Terminal::Alacritty => {
                let mut args = vec![
                    "--class".to_string(),
                    app_id.to_string(),
                    "--title".to_string(),
                    title.to_string(),
                    "-e".to_string(),
                ];
                args.extend(command.iter().cloned());
                args
            }
            Terminal::Ghostty => {
                let mut args = vec![
                    format!("--class={app_id}"),
                    format!("--title={title}"),
                    "-e".to_string(),
                ];
                args.extend(command.iter().cloned());
                args
            }
            Terminal::Wezterm => {
                let mut args = vec![
                    "start".to_string(),
                    "--class".to_string(),
                    app_id.to_string(),
                    "--".to_string(),
                ];
                args.extend(command.iter().cloned());
                args
            }
            Terminal::Xterm => {
                let mut args = vec![
                    "-class".to_string(),
                    app_id.to_string(),
                    "-T".to_string(),
                    title.to_string(),
                    "-e".to_string(),
                ];
                args.extend(command.iter().cloned());
                args
            }
        }
    }
}

pub fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

fn detect_terminal(preferred: Option<&str>) -> Result<Terminal> {
    if let Some(preferred) = preferred.map(str::trim).filter(|value| !value.is_empty()) {
        return Terminal::parse(preferred).ok_or_else(|| {
            Error::Unsupported(format!(
                "unsupported terminal {preferred:?}; use foot, kitty, alacritty, ghostty, wezterm or xterm"
            ))
        });
    }
    for terminal in [
        Terminal::Foot,
        Terminal::Kitty,
        Terminal::Alacritty,
        Terminal::Ghostty,
        Terminal::Wezterm,
        Terminal::Xterm,
    ] {
        if which(terminal.name()).is_some() {
            return Ok(terminal);
        }
    }
    Err(Error::Unsupported(
        "no supported terminal emulator found (foot/kitty/alacritty/ghostty/wezterm/xterm)".into(),
    ))
}

fn rtop_executable() -> Result<PathBuf> {
    std::env::current_exe().map_err(Into::into)
}

/// Build the terminal command for arbitrary argv (used for rtop itself).
pub fn terminal_plan(
    config: &Config,
    app_id: &str,
    title: &str,
    argv: &[String],
) -> Result<CommandPlan> {
    let terminal = detect_terminal(config.desktop.terminal.as_deref())?;
    let program = which(terminal.name()).ok_or_else(|| {
        Error::Unsupported(format!("terminal {} is not installed", terminal.name()))
    })?;
    Ok(CommandPlan {
        program,
        args: terminal.args(app_id, title, argv),
    })
}

fn rtop_argv(args: &[&str]) -> Result<Vec<String>> {
    let executable = rtop_executable()?;
    let mut argv = vec![executable.display().to_string()];
    argv.extend(args.iter().map(|arg| (*arg).to_string()));
    Ok(argv)
}

pub fn popup_plan(config: &Config, section: Option<Section>, lang: Lang) -> Result<CommandPlan> {
    let mut argv = rtop_argv(&["popup"])?;
    if let Some(section) = section {
        argv.push("--section".to_string());
        argv.push(section.as_str().to_string());
    }
    argv.push("--lang".to_string());
    argv.push(lang.code().to_string());
    let title = format!(
        "rtop · {}",
        section
            .map(|section| section.title(lang))
            .unwrap_or(tr(lang, "面板", "panel"))
    );
    terminal_plan(config, POPUP_APP_ID, &title, &argv)
}

/// Open a new panel locked to the window that had focus when the hotkey ran.
/// This deliberately never toggles an existing panel: several locked panels can
/// coexist, each targeting a different process.
pub fn popup_locked_plan(
    config: &Config,
    section: Option<Section>,
    lang: Lang,
    focus: &FocusInfo,
) -> Result<CommandPlan> {
    let pid = focus
        .pid
        .ok_or_else(|| Error::invalid("the focused window has no pid"))?;
    let mut argv = rtop_argv(&["popup"])?;
    argv.push("--locked-pid".to_string());
    argv.push(pid.to_string());
    if !focus.title.is_empty() {
        argv.push("--locked-title".to_string());
        argv.push(focus.title.clone());
    }
    if !focus.app.is_empty() {
        argv.push("--locked-app".to_string());
        argv.push(focus.app.clone());
    }
    if !focus.class.is_empty() {
        argv.push("--locked-class".to_string());
        argv.push(focus.class.clone());
    }
    if let Some(section) = section {
        argv.push("--section".to_string());
        argv.push(section.as_str().to_string());
    }
    argv.push("--lang".to_string());
    argv.push(lang.code().to_string());
    let label = if focus.title.is_empty() {
        focus.app.clone()
    } else {
        focus.title.clone()
    };
    let label: String = label.chars().take(48).collect();
    let title = format!("rtop · {label} [{pid}]");
    terminal_plan(config, POPUP_APP_ID, &title, &argv)
}

/// Locate the optional root fanotify helper next to the current binary.
pub fn audit_helper_path() -> Option<std::path::PathBuf> {
    let name = "rtop-audit-helper";
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let candidate = parent.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

pub fn spawn_sudo_check(config: &Config, lang: Lang) -> Result<u32> {
    let argv = vec!["sudo".to_string(), "-v".to_string()];
    terminal_plan(
        config,
        "rtop-privilege",
        tr(lang, "rtop · sudo 授权", "rtop · sudo authorization"),
        &argv,
    )?
    .spawn_detached()
}

pub fn ebpf_helper_path() -> Option<std::path::PathBuf> {
    helper_path("rtop-ebpf-helper")
}

pub fn spawn_ebpf(config: &Config, pid: u32, output: &std::path::Path, lang: Lang) -> Result<u32> {
    let helper = ebpf_helper_path()
        .ok_or_else(|| Error::Unsupported("rtop-ebpf-helper is not installed".into()))?;
    spawn_privileged(
        config,
        lang,
        &format!(
            "rtop · {} PID {pid}",
            tr(lang, "eBPF syscall 审计", "eBPF syscall audit")
        ),
        vec![
            helper.display().to_string(),
            "--pid".to_string(),
            pid.to_string(),
            "--output".to_string(),
            output.display().to_string(),
        ],
    )
}

pub fn netcap_helper_path() -> Option<std::path::PathBuf> {
    helper_path("rtop-netcap-helper")
}

fn helper_path(name: &str) -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let candidate = parent.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn privileged_script(lang: Lang, argv: &[String]) -> String {
    let quote = |value: &str| shell_quote(value);
    let command = argv
        .iter()
        .map(|arg| quote(arg.as_str()))
        .collect::<Vec<_>>()
        .join(" ");
    let intro = tr(
        lang,
        "rtop: 需要 sudo 权限，请在下方输入密码。",
        "rtop: sudo permission required; enter the password below.",
    );
    let ok = tr(
        lang,
        "rtop: sudo 权限获取成功。",
        "rtop: sudo permission granted.",
    );
    let running = tr(
        lang,
        "rtop: 审计运行中；关闭此窗口会停止审计。",
        "rtop: audit is running; closing this window stops it.",
    );
    let failed = tr(
        lang,
        "rtop: 密码错误或授权取消。按 Enter 重试，Ctrl+C 退出。",
        "rtop: wrong password or authorization cancelled. Press Enter to retry, Ctrl+C to quit.",
    );
    let ended = tr(lang, "rtop: 进程退出码", "rtop: exit code");
    let close = tr(
        lang,
        "rtop: 按 Enter 关闭此窗口。",
        "rtop: press Enter to close this window.",
    );
    format!(
        "printf '%s\\n' {intro}; \
         while :; do \
           if sudo -v; then \
             printf '%s\\n' {ok}; \
             printf '%s\\n' {running}; \
             sudo -n {command}; \
             status=$?; \
             printf '%s %s\\n' {ended} \"$status\"; \
             printf '%s\\n' {close}; \
             read -r _; \
             exit \"$status\"; \
           else \
             printf '%s\\n' {failed}; \
             read -r _ || exit 1; \
           fi; \
         done",
        intro = quote(intro),
        ok = quote(ok),
        running = quote(running),
        failed = quote(failed),
        ended = quote(ended),
        close = quote(close),
        command = command,
    )
}

pub fn spawn_privileged(
    config: &Config,
    lang: Lang,
    title: &str,
    argv: Vec<String>,
) -> Result<u32> {
    let script = privileged_script(lang, &argv);
    terminal_plan(
        config,
        "rtop-privileged",
        title,
        &["sh".to_string(), "-lc".to_string(), script],
    )?
    .spawn_detached()
}

pub fn spawn_netcap(
    config: &Config,
    pid: u32,
    output: &std::path::Path,
    lang: Lang,
) -> Result<u32> {
    let helper = netcap_helper_path()
        .ok_or_else(|| Error::Unsupported("rtop-netcap-helper is not installed".into()))?;
    spawn_privileged(
        config,
        lang,
        &format!(
            "rtop · {} PID {pid}",
            tr(lang, "网络抓包审计", "network capture audit")
        ),
        vec![
            helper.display().to_string(),
            "--pid".to_string(),
            pid.to_string(),
            "--output".to_string(),
            output.display().to_string(),
        ],
    )
}

pub fn spawn_deep_audit(
    config: &Config,
    pid: u32,
    output: &std::path::Path,
    lang: Lang,
) -> Result<u32> {
    let helper = audit_helper_path()
        .ok_or_else(|| Error::Unsupported("rtop-audit-helper is not installed".into()))?;
    spawn_privileged(
        config,
        lang,
        &format!(
            "rtop · {} PID {pid}",
            tr(lang, "深度文件审计", "deep file audit")
        ),
        vec![
            helper.display().to_string(),
            "--pid".to_string(),
            pid.to_string(),
            "--output".to_string(),
            output.display().to_string(),
        ],
    )
}

/// Run an executable file in a new terminal (no shell interpolation).
pub fn spawn_executable(config: &Config, lang: Lang, path: &std::path::Path) -> Result<u32> {
    let argv = vec![path.display().to_string()];
    let label: String = path.display().to_string().chars().take(48).collect();
    terminal_plan(
        config,
        "rtop-exec",
        &format!("rtop · {} {label}", tr(lang, "执行", "execute")),
        &argv,
    )?
    .spawn_detached()
}

pub fn spawn_editor(
    config: &Config,
    path: &std::path::Path,
    sudo: bool,
    lang: Lang,
) -> Result<u32> {
    let path = path.display().to_string();
    let argv = if sudo {
        vec!["sudoedit".to_string(), path.clone()]
    } else {
        let editor = std::env::var("VISUAL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                std::env::var("EDITOR")
                    .ok()
                    .filter(|value| !value.trim().is_empty())
            })
            .unwrap_or_else(|| "vi".to_string());
        vec![editor, path.clone()]
    };
    let title = format!("rtop · {} {path}", tr(lang, "编辑", "edit"));
    terminal_plan(config, "rtop-editor", &title, &argv)?.spawn_detached()
}

/// Open a normal terminal that runs the one-time setcap command for the
/// memory helper. This keeps sudo's password prompt out of the TUI.
pub fn spawn_memory_setup(config: &Config, _lang: Lang) -> Result<u32> {
    let helper = crate::memory::helper_path()
        .ok_or_else(|| Error::Unsupported("rtop-mem-helper is not installed".to_string()))?;
    let argv = vec![
        "sudo".to_string(),
        "setcap".to_string(),
        "cap_sys_ptrace=ep".to_string(),
        helper.display().to_string(),
    ];
    terminal_plan(config, "rtop-mem-setup", "rtop · memory permission", &argv)?.spawn_detached()
}

/// Open a popup locked to an explicitly selected process, not the compositor
/// focus. Used by the TUI's W shortcut after w enabled watching.
/// Open a new terminal file browser at a path. A file path opens its parent
/// and selects the file; a directory opens directly.
pub fn spawn_files_window(config: &Config, lang: Lang, path: &std::path::Path) -> Result<u32> {
    let mut argv = rtop_argv(&["tui"])?;
    argv.push("--files".to_string());
    argv.push(path.display().to_string());
    argv.push("--lang".to_string());
    argv.push(lang.code().to_string());
    let label: String = path.display().to_string().chars().take(48).collect();
    terminal_plan(
        config,
        "rtop-files",
        &format!("rtop files · {label}"),
        &argv,
    )?
    .spawn_detached()
}

pub fn spawn_popup_locked_for_process(
    config: &Config,
    section: Option<Section>,
    lang: Lang,
    pid: u32,
    name: &str,
    title: &str,
) -> Result<u32> {
    let focus = crate::model::FocusInfo {
        pid: Some(pid),
        app: name.to_string(),
        title: title.to_string(),
        class: name.to_string(),
        source: "watch".into(),
    };
    spawn_popup_locked(config, section, lang, &focus)
}

pub fn spawn_popup_locked(
    config: &Config,
    section: Option<Section>,
    lang: Lang,
    focus: &FocusInfo,
) -> Result<u32> {
    apply_runtime_rules(config);
    popup_locked_plan(config, section, lang, focus)?.spawn_detached()
}

pub fn watch_plan(config: &Config, lang: Lang, pid: Option<u32>) -> Result<CommandPlan> {
    let mut argv = rtop_argv(&["watch"])?;
    if let Some(pid) = pid {
        argv.push("--pid".to_string());
        argv.push(pid.to_string());
    }
    argv.push("--follow-focus".to_string());
    argv.push("--lang".to_string());
    argv.push(lang.code().to_string());
    terminal_plan(config, WATCH_APP_ID, "rtop watch", &argv)
}

/// Lua window rules used both by the generated config and at runtime.
pub fn window_rules_lua(config: &Config) -> String {
    format!(
        "hl.window_rule({{ match = {{ class = \"^({})$\" }}, float = true, center = true, size = {{ {}, {} }} }})\n\
         hl.window_rule({{ match = {{ class = \"^({})$\" }}, float = true, center = true, size = {{ {}, {} }} }})\n",
        POPUP_APP_ID,
        config.desktop.popup_width,
        config.desktop.popup_height,
        WATCH_APP_ID,
        config.desktop.watch_width,
        config.desktop.watch_height
    )
}

fn apply_runtime_rules(config: &Config) {
    if !hyprland_available() {
        return;
    }
    let script = format!("eval {}", window_rules_lua(config));
    if crate::hypr::request(&script).is_none() {
        let _ = Command::new("hyprctl")
            .args(["eval", &window_rules_lua(config)])
            .output();
    }
}

pub fn spawn_popup(config: &Config, section: Option<Section>, lang: Lang) -> Result<u32> {
    apply_runtime_rules(config);
    popup_plan(config, section, lang)?.spawn_detached()
}

pub fn spawn_watch(config: &Config, lang: Lang, pid: Option<u32>) -> Result<u32> {
    if hyprland_window(WATCH_APP_ID).ok().flatten().is_some() {
        return Ok(0);
    }
    apply_runtime_rules(config);
    watch_plan(config, lang, pid)?.spawn_detached()
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct HyprClient {
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub class: String,
    #[serde(default, rename = "initialClass")]
    pub initial_class: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub mapped: bool,
}

pub fn parse_hyprland_clients(json: &str) -> Result<Vec<HyprClient>> {
    serde_json::from_str(json)
        .map_err(|error| Error::Command(format!("cannot parse hyprctl clients: {error}")))
}

pub fn hyprland_available() -> bool {
    crate::hypr::available()
        || std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        || which("hyprctl").is_some()
}

pub fn hyprland_clients() -> Result<Vec<HyprClient>> {
    let json = crate::hypr::clients_json().or_else(|| {
        let output = Command::new("hyprctl")
            .args(["clients", "-j"])
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    });
    let Some(json) = json else {
        return Err(Error::Command("hyprctl clients failed".into()));
    };
    parse_hyprland_clients(&json)
}

pub fn hyprland_window(app_id: &str) -> Result<Option<HyprClient>> {
    if !hyprland_available() {
        return Ok(None);
    }
    Ok(hyprland_clients()?
        .into_iter()
        .find(|client| client.class == app_id || client.initial_class == app_id))
}

pub fn close_window(app_id: &str) -> Result<bool> {
    let Some(client) = hyprland_window(app_id)? else {
        return Ok(false);
    };
    let native = format!("dispatch closewindow address:{}", client.address);
    if let Some(reply) = crate::hypr::request(&native)
        && !reply.trim().starts_with("error")
    {
        return Ok(true);
    }
    // Hyprland 0.57+ parses dispatch arguments as Lua. Older releases use the
    // legacy "closewindow address:..." form, so try the modern call first.
    let lua = format!(
        "hl.dsp.window.close({{ window = \"address:{}\" }})",
        client.address
    );
    let modern = Command::new("hyprctl")
        .args(["dispatch", &lua])
        .output()
        .map_err(|error| Error::Command(format!("cannot run hyprctl: {error}")))?;
    if modern.status.success() {
        return Ok(true);
    }
    let legacy = Command::new("hyprctl")
        .args([
            "dispatch",
            "closewindow",
            &format!("address:{}", client.address),
        ])
        .output()
        .map_err(|error| Error::Command(format!("cannot run hyprctl: {error}")))?;
    if legacy.status.success() {
        Ok(true)
    } else {
        Err(Error::Command(format!(
            "could not close {}: {}",
            app_id,
            String::from_utf8_lossy(&modern.stderr).trim()
        )))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleOutcome {
    Spawned,
    Closed,
    Switched,
}

pub fn toggle_popup(
    config: &Config,
    section: Option<Section>,
    lang: Lang,
) -> Result<ToggleOutcome> {
    if let Some(client) = hyprland_window(POPUP_APP_ID)? {
        let expected = section
            .map(|section| section.title(lang))
            .unwrap_or_default();
        let title_matches = expected.is_empty() || client.title.contains(expected);
        close_window(POPUP_APP_ID)?;
        if !title_matches {
            spawn_popup(config, section, lang)?;
            return Ok(ToggleOutcome::Switched);
        }
        return Ok(ToggleOutcome::Closed);
    }
    spawn_popup(config, section, lang)?;
    Ok(ToggleOutcome::Spawned)
}

pub fn toggle_watch(config: &Config, lang: Lang) -> Result<ToggleOutcome> {
    if hyprland_window(WATCH_APP_ID)?.is_some() {
        close_window(WATCH_APP_ID)?;
        return Ok(ToggleOutcome::Closed);
    }
    spawn_watch(config, lang, None)?;
    Ok(ToggleOutcome::Spawned)
}

// ---------------------------------------------------------------------------
// Global hotkeys
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    pub modifiers: Vec<String>,
    pub key: String,
}

impl Hotkey {
    pub fn label(&self) -> String {
        format!("{} + {}", self.modifiers.join(" + "), self.key)
    }

    fn hyprland_mods(&self) -> String {
        self.modifiers.join(" ")
    }

    fn sway_label(&self) -> String {
        let mut modifiers: Vec<String> = self
            .modifiers
            .iter()
            .map(|modifier| match modifier.as_str() {
                "SUPER" => "Super".to_string(),
                "SHIFT" => "Shift".to_string(),
                "CTRL" => "Ctrl".to_string(),
                "ALT" => "Alt".to_string(),
                other => other.to_string(),
            })
            .collect();
        modifiers.push(self.key.clone());
        modifiers.join("+")
    }
}

/// Parse "SUPER + ALT + R" / "SUPER ALT, R" / "super+alt+r".
pub fn parse_hotkey(input: &str) -> Result<Hotkey> {
    let cleaned = input.replace(['+', ','], " ");
    let parts: Vec<String> = cleaned
        .split_whitespace()
        .map(|part| part.to_uppercase())
        .collect();
    if parts.len() < 2 {
        return Err(Error::invalid(format!(
            "hotkey {input:?} needs at least one modifier and a key"
        )));
    }
    let (key, modifiers) = parts.split_last().expect("non-empty");
    if matches!(key.as_str(), "SUPER" | "SHIFT" | "CTRL" | "CONTROL" | "ALT") {
        return Err(Error::invalid(format!("hotkey {input:?} has no key")));
    }
    let mut normalized = Vec::new();
    for modifier in modifiers {
        let modifier = match modifier.as_str() {
            "SUPER" | "WIN" | "META" => "SUPER",
            "SHIFT" => "SHIFT",
            "CTRL" | "CONTROL" => "CTRL",
            "ALT" => "ALT",
            other => {
                return Err(Error::invalid(format!(
                    "unknown hotkey modifier {other:?} (SUPER/SHIFT/CTRL/ALT)"
                )));
            }
        };
        if !normalized.contains(&modifier.to_string()) {
            normalized.push(modifier.to_string());
        }
    }
    Ok(Hotkey {
        modifiers: normalized,
        key: key.clone(),
    })
}

pub struct HotkeyBinding {
    pub hotkey: Hotkey,
    pub description: String,
    pub command: String,
}

pub fn hotkey_bindings(config: &Config, lang: Lang) -> Result<Vec<HotkeyBinding>> {
    let executable = shell_quote(&rtop_executable()?.display().to_string());
    let mut bindings = Vec::new();
    let popup = parse_hotkey(&config.hotkeys.popup)?;
    bindings.push(HotkeyBinding {
        hotkey: popup,
        description: "rtop · locked panel".to_string(),
        command: format!("{executable} popup --toggle-focus --lang {}", lang.code()),
    });
    Ok(bindings)
}

fn lua_quote(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Lua config loaded by Omarchy.
pub fn generate_omarchy_lua(config: &Config, lang: Lang) -> Result<String> {
    let bindings = if config.hotkeys.enabled {
        hotkey_bindings(config, lang)?
    } else {
        Vec::new()
    };
    let mut out = String::new();
    out.push_str("-- rtop managed file. Regenerate with: rtop hotkey install\n");
    out.push_str("-- Window rules for the floating panel and focus-watch windows.\n");
    out.push_str(&format!("o.window(\"^({})$\"", POPUP_APP_ID));
    out.push_str(&format!(
        ", {{ float = true, center = true, size = {{ {}, {} }} }})\n",
        config.desktop.popup_width, config.desktop.popup_height
    ));
    out.push_str(&format!("o.window(\"^({})$\"", WATCH_APP_ID));
    out.push_str(&format!(
        ", {{ float = true, center = true, size = {{ {}, {} }} }})\n",
        config.desktop.watch_width, config.desktop.watch_height
    ));
    for binding in bindings {
        out.push_str(&format!(
            "o.bind(\"{}\", \"{}\", \"{}\")\n",
            lua_quote(&binding.hotkey.label()),
            lua_quote(&binding.description),
            lua_quote(&binding.command)
        ));
    }
    Ok(out)
}

pub fn generate_hyprland_conf(config: &Config, lang: Lang) -> Result<String> {
    let mut out = String::new();
    out.push_str("# rtop managed window rules and hotkeys\n");
    out.push_str(&format!(
        "windowrulev2 = float, class:^({})$\nwindowrulev2 = center, class:^({})$\nwindowrulev2 = size {} {}, class:^({})$\n",
        POPUP_APP_ID,
        POPUP_APP_ID,
        config.desktop.popup_width,
        config.desktop.popup_height,
        POPUP_APP_ID
    ));
    out.push_str(&format!(
        "windowrulev2 = float, class:^({})$\nwindowrulev2 = center, class:^({})$\nwindowrulev2 = size {} {}, class:^({})$\n",
        WATCH_APP_ID,
        WATCH_APP_ID,
        config.desktop.watch_width,
        config.desktop.watch_height,
        WATCH_APP_ID
    ));
    if config.hotkeys.enabled {
        for binding in hotkey_bindings(config, lang)? {
            out.push_str(&format!(
                "bind = {}, {}, exec, {}\n",
                binding.hotkey.hyprland_mods(),
                binding.hotkey.key,
                binding.command
            ));
        }
    }
    Ok(out)
}

pub fn generate_sway(config: &Config, lang: Lang) -> Result<String> {
    let mut out = String::new();
    out.push_str(&format!(
        "for_window [app_id=\"{POPUP_APP_ID}\"] floating enable, resize set {} {}\n",
        config.desktop.popup_width, config.desktop.popup_height
    ));
    out.push_str(&format!(
        "for_window [app_id=\"{WATCH_APP_ID}\"] floating enable, resize set {} {}\n",
        config.desktop.watch_width, config.desktop.watch_height
    ));
    if config.hotkeys.enabled {
        for binding in hotkey_bindings(config, lang)? {
            out.push_str(&format!(
                "bindsym {} exec {}\n",
                binding.hotkey.sway_label(),
                binding.command
            ));
        }
    }
    Ok(out)
}

pub fn generate_sxhkd(config: &Config, lang: Lang) -> Result<String> {
    let mut out = String::new();
    if config.hotkeys.enabled {
        for binding in hotkey_bindings(config, lang)? {
            let key = binding
                .hotkey
                .sway_label()
                .replace("Super+", "super + ")
                .replace("Shift+", "shift + ")
                .replace("Ctrl+", "ctrl + ")
                .replace("Alt+", "alt + ");
            out.push_str(&format!("{key}\n    {}\n", binding.command));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct HotkeyInstallReport {
    pub config_path: PathBuf,
    pub main_config: PathBuf,
    pub bindings: Vec<String>,
    pub warnings: Vec<String>,
}

fn hypr_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(|home| PathBuf::from(home).join(".config/hypr"))
}

fn backup(path: &Path) -> Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let backup = path.with_extension(format!(
        "{}rtop.bak",
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| format!("{extension}."))
            .unwrap_or_default()
    ));
    std::fs::copy(path, &backup)?;
    Ok(Some(backup))
}

/// Ensure the generated Lua module is required exactly once.
pub fn ensure_lua_require(text: &str) -> String {
    if text.contains("require(\"hypr.rtop\")") || text.contains("require('hypr.rtop')") {
        return text.to_string();
    }
    let mut out = text.to_string();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("\n-- rtop global hotkeys (managed)\nrequire(\"hypr.rtop\")\n");
    out
}

pub fn strip_lua_require(text: &str) -> String {
    let mut lines: Vec<&str> = text
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            trimmed != "-- rtop global hotkeys (managed)" && !line.contains("hypr.rtop")
        })
        .collect();
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return String::new();
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn run_hyprctl(args: &[&str]) -> Result<String> {
    if let Some(reply) = crate::hypr::request(&args.join(" ")) {
        return Ok(reply.trim().to_string());
    }
    let output = Command::new("hyprctl")
        .args(args)
        .output()
        .map_err(|error| Error::Command(format!("cannot run hyprctl: {error}")))?;
    if !output.status.success() {
        return Err(Error::Command(format!(
            "hyprctl {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn validate_hyprland() -> Result<()> {
    let _ = run_hyprctl(&["reload"]);
    let errors = run_hyprctl(&["configerrors"])?;
    if errors.trim().is_empty() {
        Ok(())
    } else {
        Err(Error::Command(format!(
            "Hyprland rejected the generated configuration: {errors}"
        )))
    }
}

fn restore(path: &Path, backup: &Option<PathBuf>) -> Result<()> {
    match backup {
        Some(backup) => {
            std::fs::copy(backup, path)?;
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(())
}

/// Install Omarchy-style Lua bindings/window rules, with backup + validation.
pub fn install_omarchy_hotkeys(config: &Config, lang: Lang) -> Result<HotkeyInstallReport> {
    let dir = hypr_dir().ok_or_else(|| {
        Error::Unsupported("HOME is not set; cannot locate ~/.config/hypr".into())
    })?;
    let main = dir.join("hyprland.lua");
    if !main.is_file() {
        return Err(Error::Unsupported(
            "Omarchy Hyprland Lua config not found (~/.config/hypr/hyprland.lua)".into(),
        ));
    }
    let module = dir.join("rtop.lua");
    let lua = generate_omarchy_lua(config, lang)?;
    let main_text = std::fs::read_to_string(&main)?;
    let main_new = ensure_lua_require(&main_text);
    let module_backup = backup(&module)?;
    let main_backup = backup(&main)?;
    std::fs::write(&module, &lua)?;
    std::fs::write(&main, &main_new)?;
    if let Err(error) = validate_hyprland() {
        let _ = restore(&module, &module_backup);
        let _ = restore(&main, &main_backup);
        let _ = validate_hyprland();
        return Err(error);
    }
    let lines: Vec<String> = lua
        .lines()
        .filter(|line| line.starts_with("o.bind("))
        .map(str::to_string)
        .collect();
    Ok(HotkeyInstallReport {
        config_path: module,
        main_config: main,
        bindings: lines,
        warnings: Vec::new(),
    })
}

pub fn uninstall_omarchy_hotkeys() -> Result<()> {
    let dir = hypr_dir().ok_or_else(|| Error::Unsupported("HOME is not set".into()))?;
    let main = dir.join("hyprland.lua");
    let module = dir.join("rtop.lua");
    if main.is_file() {
        let text = std::fs::read_to_string(&main)?;
        let updated = strip_lua_require(&text);
        std::fs::write(&main, updated)?;
    }
    if module.exists() {
        std::fs::remove_file(&module)?;
    }
    let _ = validate_hyprland();
    Ok(())
}

/// Detect hotkey collisions against Omarchy's printed bindings or Hyprland config.
pub fn check_hotkey_conflicts(config: &Config, lang: Lang) -> Result<Vec<String>> {
    let mut existing = Vec::new();
    let omarchy = Command::new("omarchy")
        .args(["menu", "keybindings", "--print"])
        .output()
        .ok()
        .filter(|output| output.status.success());
    if let Some(output) = omarchy {
        existing.extend(parse_omarchy_keybindings(&String::from_utf8_lossy(
            &output.stdout,
        )));
    } else if let Some(dir) = hypr_dir() {
        for file in ["bindings.lua", "hyprland.conf"] {
            if let Ok(text) = std::fs::read_to_string(dir.join(file)) {
                existing.extend(parse_generic_bindings(&text));
            }
        }
    }
    let mut conflicts = Vec::new();
    for binding in hotkey_bindings(config, lang)? {
        if existing
            .iter()
            .any(|label| label == &binding.hotkey.label())
        {
            conflicts.push(binding.hotkey.label());
        }
    }
    Ok(conflicts)
}

/// Parse lines like "SUPER + ALT + R → action".
pub fn parse_omarchy_keybindings(text: &str) -> Vec<String> {
    let mut labels = Vec::new();
    for line in text.lines() {
        let Some((left, right)) = line.split_once('→') else {
            continue;
        };
        // The generated rtop bindings themselves are not conflicts.
        if right.to_lowercase().contains("rtop") {
            continue;
        }
        let label = left.trim();
        if label.is_empty() {
            continue;
        }
        if let Ok(hotkey) = parse_hotkey(label) {
            labels.push(hotkey.label());
        }
    }
    labels
}

fn parse_generic_bindings(text: &str) -> Vec<String> {
    let mut labels = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.to_lowercase().contains("rtop") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("bind = ") {
            let parts: Vec<&str> = rest.splitn(3, ',').collect();
            if parts.len() >= 2 {
                let modifiers = parts[0].split_whitespace().collect::<Vec<_>>().join(" + ");
                let key = parts[1].trim();
                if let Ok(hotkey) = parse_hotkey(&format!("{modifiers} + {key}")) {
                    labels.push(hotkey.label());
                }
            }
        } else if let Some(start) = line.find("o.bind(\"") {
            let rest = &line[start + 8..];
            if let Some(end) = rest.find('"')
                && let Ok(hotkey) = parse_hotkey(&rest[..end])
            {
                labels.push(hotkey.label());
            }
        }
    }
    labels
}

/// Quote one shell argument safely.
pub fn shell_quote(value: &str) -> String {
    if value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || "-_./:@".contains(ch))
    {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub fn is_root() -> bool {
    #[cfg(unix)]
    unsafe {
        libc::geteuid() == 0
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Open a terminal that will run a privileged rtop disk command with sudo and
/// stay open for the password prompt and the result.
pub fn spawn_root_command(
    config: &Config,
    lang: Lang,
    argv: &[String],
    title: &str,
) -> Result<u32> {
    let prefix = if is_root() { "" } else { "sudo " };
    let command = format!(
        "{prefix}{}",
        argv.iter()
            .map(|arg| shell_quote(arg))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let script = format!(
        "{command}; status=$?; echo; printf '%s\\n' \"{} $status\"; read -r _",
        tr(lang, "退出码", "exit code")
    );
    let argv = vec!["sh".to_string(), "-lc".to_string(), script];
    terminal_plan(config, "rtop-task", title, &argv)?.spawn_detached()
}

pub fn spawn_root_rtop_command(config: &Config, lang: Lang, args: &[String]) -> Result<u32> {
    let executable = shell_quote(&rtop_executable()?.display().to_string());
    let prefix = if is_root() { "" } else { "sudo " };
    let command = format!(
        "{prefix}{executable} {}",
        args.iter()
            .map(|arg| shell_quote(arg))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let script = format!(
        "{command}; status=$?; echo; printf '%s\\n' \"{} $status\"; read -r _",
        tr(lang, "退出码", "exit code")
    );
    let argv = vec!["sh".to_string(), "-lc".to_string(), script];
    terminal_plan(config, "rtop-task", "rtop", &argv)?.spawn_detached()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn hotkeys_parse_and_normalize() {
        let hotkey = parse_hotkey("super+alt+r").unwrap();
        assert_eq!(hotkey.modifiers, vec!["SUPER", "ALT"]);
        assert_eq!(hotkey.key, "R");
        assert_eq!(hotkey.label(), "SUPER + ALT + R");
        assert!(parse_hotkey("SUPER + ALT").is_err());
        assert!(parse_hotkey("HYPER + R").is_err());
        assert_eq!(parse_hotkey("SUPER ALT, 1").unwrap().key, "1");
    }

    #[test]
    fn terminal_plans_have_app_ids() {
        let mut config = Config::default();
        config.desktop.terminal = Some("foot".into());
        let plan = terminal_plan(
            &config,
            POPUP_APP_ID,
            "rtop",
            &["rtop".into(), "popup".into()],
        )
        .unwrap();
        assert!(plan.args.iter().any(|arg| arg == "--app-id=rtop-popup"));
        assert!(plan.args.iter().any(|arg| arg == "-e"));
        let kitty = Terminal::Kitty.args(WATCH_APP_ID, "watch", &["rtop".into()]);
        assert!(kitty.iter().any(|arg| arg == "--class"));
        config.desktop.terminal = Some("bogus".into());
        assert!(terminal_plan(&config, POPUP_APP_ID, "rtop", &[]).is_err());
    }

    #[test]
    fn hyprland_clients_are_parsed() {
        let json = r#"[
          {"address":"0xabc","class":"rtop-popup","initialClass":"rtop-popup","title":"rtop · 概览","mapped":true},
          {"address":"0xdef","class":"kitty","initialClass":"kitty","title":"shell","mapped":true}
        ]"#;
        let clients = parse_hyprland_clients(json).unwrap();
        assert_eq!(clients.len(), 2);
        assert_eq!(clients[0].class, POPUP_APP_ID);
        assert!(clients[0].mapped);
        assert!(parse_hyprland_clients("nope").is_err());
    }

    #[test]
    fn lua_generation_contains_binds_and_window_rules() {
        let config = Config::default();
        let lua = generate_omarchy_lua(&config, Lang::Zh).unwrap();
        assert!(lua.contains("o.window(\"^(rtop-popup)$\""));
        assert!(lua.contains("o.window(\"^(rtop-watch)$\""));
        assert!(lua.contains("o.bind(\"SUPER + ALT + R\""));
        assert!(lua.contains("popup --toggle-focus"));
        assert!(!lua.contains("--section processes"));
        assert_eq!(lua.matches("o.bind(").count(), 1);
        assert!(lua.contains(&format!(
            "size = {{ {}, {} }}",
            config.desktop.popup_width, config.desktop.popup_height
        )));
        let sway = generate_sway(&config, Lang::En).unwrap();
        assert!(sway.contains("for_window [app_id=\"rtop-popup\"]"));
        assert!(sway.contains("bindsym Super+Alt+R"));
        let runtime = window_rules_lua(&config);
        assert!(runtime.contains("hl.window_rule"));
        assert!(runtime.contains("^(rtop-popup)$"));
        assert!(runtime.contains(&config.desktop.popup_width.to_string()));
    }

    #[test]
    fn locked_popup_plan_captures_focus_without_toggling() {
        let mut config = Config::default();
        config.desktop.terminal = Some("foot".into());
        let focus = FocusInfo {
            pid: Some(42),
            app: "firefox".into(),
            title: "Mozilla Firefox".into(),
            class: "firefox".into(),
            source: "hyprland".into(),
        };
        let plan = popup_locked_plan(&config, None, Lang::Zh, &focus).unwrap();
        for expected in [
            "--locked-pid",
            "42",
            "--locked-title",
            "Mozilla Firefox",
            "--locked-app",
            "firefox",
        ] {
            assert!(
                plan.args.iter().any(|arg| arg == expected),
                "missing {expected:?} in {:?}",
                plan.args
            );
        }
        assert!(
            plan.args
                .iter()
                .any(|arg| arg == "--title=rtop · Mozilla Firefox [42]")
        );
        assert!(!plan.args.iter().any(|arg| arg == "--toggle"));
        let no_pid = FocusInfo { pid: None, ..focus };
        assert!(popup_locked_plan(&config, None, Lang::Zh, &no_pid).is_err());
    }

    #[test]
    fn require_line_is_idempotent_and_removable() {
        let base = "require(\"hypr.bindings\")\n";
        let once = ensure_lua_require(base);
        let twice = ensure_lua_require(&once);
        assert_eq!(once, twice);
        assert_eq!(once.matches("require(\"hypr.rtop\")").count(), 1);
        assert_eq!(strip_lua_require(&once), base);
        assert!(!strip_lua_require(&once).contains("hypr.rtop"));
    }

    #[test]
    fn omarchy_conflicts_are_detected() {
        let text =
            "SUPER + ALT + R         → rtop · panel\nSUPER + 1               → workspace 1\n";
        let labels = parse_omarchy_keybindings(text);
        assert_eq!(labels, vec!["SUPER + 1"]);
        let generic = "bind = SUPER ALT, R, exec, /usr/bin/rtop popup --toggle\nbind = SUPER, 1, exec, other\n";
        assert_eq!(parse_generic_bindings(generic), vec!["SUPER + 1"]);
    }

    #[test]
    fn privileged_script_reports_success_and_retries_syntax() {
        let script = privileged_script(Lang::Zh, &["/bin/true".to_string()]);
        assert!(script.contains("权限获取成功"));
        assert!(script.contains("密码错误或授权取消"));
        assert!(script.contains("按 Enter 重试"));
        let status = std::process::Command::new("sh")
            .args(["-n", "-c", &script])
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn privileged_script_retries_then_reports_success() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rtop-sudo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("sudo");
        std::fs::write(
            &fake,
            r##"#!/bin/sh
mark="$0.mark"
if [ "$1" = "-v" ]; then
  if [ -f "$mark" ]; then exit 0; fi
  : > "$mark"
  exit 1
fi
if [ "$1" = "-n" ]; then shift; exec "$@"; fi
exit 1
"##,
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = privileged_script(Lang::Zh, &["/bin/true".to_string()]);
        let mut child = std::process::Command::new("sh")
            .args(["-lc", &script])
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    dir.display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.as_mut().unwrap().write_all(b"\n\n").unwrap();
        let output = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains("密码错误或授权取消"), "{text}");
        assert!(text.contains("权限获取成功"), "{text}");
        assert!(text.contains("退出码 0"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shell_quote_handles_spaces_and_quotes() {
        assert_eq!(shell_quote("/usr/bin/rtop"), "/usr/bin/rtop");
        assert_eq!(shell_quote("/tmp/a b"), "'/tmp/a b'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }
}
