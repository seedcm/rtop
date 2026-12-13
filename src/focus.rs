//! Best-effort detection of the focused GUI window.
//!
//! * \`RTOP_FOCUS_PID\` always wins (useful for tests and scripts).
//! * Hyprland via \`hyprctl activewindow -j\` (native Wayland, no injection).
//! * X11 via \`xdotool getactivewindow getwindowpid\` when available.
//!
//! Detection is intentionally read-only and never fails the sampler.

#[cfg(target_os = "linux")]
use std::process::Command;

use crate::model::FocusInfo;

/// The terminal emulator process hosting this rtop instance. The compositor
/// reports it as the focused window while the user is inside the TUI, which
/// must not replace an explicitly selected watch target.
#[cfg(target_os = "linux")]
pub fn terminal_ancestor() -> Option<u32> {
    if let Some(pid) = tmux_client_terminal() {
        return Some(pid);
    }
    terminal_from(std::process::id())
}

#[cfg(target_os = "linux")]
fn tmux_client_terminal() -> Option<u32> {
    std::env::var_os("TMUX")?;
    let output = Command::new("tmux")
        .args(["display-message", "-p", "#{client_pid}"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let client = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u32>()
        .ok()?;
    terminal_from(client)
}

#[cfg(target_os = "linux")]
fn terminal_from(start: u32) -> Option<u32> {
    const TERMINALS: &[&str] = &[
        "foot",
        "kitty",
        "alacritty",
        "ghostty",
        "wezterm",
        "xterm",
        "konsole",
        "gnome-terminal",
        "terminal",
        "tilix",
        "terminator",
        "urxvt",
        "st",
        "tabby",
        "code",
    ];
    let mut pid = start;
    for _ in 0..10 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let after = stat.rsplit_once(')')?.1;
        let mut fields = after.split_whitespace();
        let _state = fields.next()?;
        let ppid = fields.next()?.parse::<u32>().ok()?;
        if ppid <= 1 {
            break;
        }
        let comm = std::fs::read_to_string(format!("/proc/{ppid}/comm"))
            .ok()?
            .trim()
            .to_lowercase();
        if TERMINALS.iter().any(|terminal| comm.contains(terminal)) {
            return Some(ppid);
        }
        pid = ppid;
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn terminal_ancestor() -> Option<u32> {
    None
}

/// Detect the focused window, if the environment supports it.
pub fn detect() -> Option<FocusInfo> {
    if let Ok(value) = std::env::var("RTOP_FOCUS_PID")
        && let Ok(pid) = value.trim().parse::<u32>()
    {
        return Some(FocusInfo {
            pid: Some(pid),
            app: process_name(pid).unwrap_or_default(),
            title: String::new(),
            class: String::new(),
            source: "env".to_string(),
        });
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(focus) = hyprland() {
            return Some(focus);
        }
        if let Some(focus) = x11() {
            return Some(focus);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn hyprland() -> Option<FocusInfo> {
    let json = crate::hypr::activewindow_json().or_else(|| {
        let output = Command::new("hyprctl")
            .args(["activewindow", "-j"])
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    })?;
    parse_hyprland(&json)
}

/// Parse \`hyprctl activewindow -j\` output. Kept public for tests.
pub fn parse_hyprland(json: &str) -> Option<FocusInfo> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value.get("mapped").and_then(|v| v.as_bool()) == Some(false) {
        return None;
    }
    let class = value
        .get("class")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let title = value
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let pid = value
        .get("pid")
        .and_then(|v| v.as_u64())
        .filter(|pid| *pid > 0 && *pid <= u32::MAX as u64)
        .map(|pid| pid as u32);
    if class.is_empty() && title.is_empty() && pid.is_none() {
        return None;
    }
    // Never follow rtop's own floating windows, otherwise opening the panel or
    // watch window would make focus following track itself.
    if class == "rtop-watch"
        || class == "rtop-popup"
        || title.starts_with("rtop watch")
        || title.starts_with("rtop ·")
    {
        return None;
    }
    Some(FocusInfo {
        pid,
        app: class.clone(),
        title,
        class,
        source: "hyprland".to_string(),
    })
}

#[cfg(target_os = "linux")]
fn x11() -> Option<FocusInfo> {
    std::env::var_os("DISPLAY")?;
    let output = Command::new("xdotool")
        .args(["getactivewindow", "getwindowpid"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let pid = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .ok()?;
    Some(FocusInfo {
        pid: Some(pid),
        app: process_name(pid).unwrap_or_default(),
        title: String::new(),
        class: String::new(),
        source: "x11".to_string(),
    })
}

/// Read \`comm\` for a pid (Linux) to give the focused window a friendly name.
pub fn process_name(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyprland_json_is_parsed() {
        let json = r#"{"address":"0x1","mapped":true,"hidden":false,"class":"kitty","title":"~/src — zsh","pid":4242,"xwayland":false}"#;
        let focus = parse_hyprland(json).unwrap();
        assert_eq!(focus.pid, Some(4242));
        assert_eq!(focus.app, "kitty");
        assert_eq!(focus.title, "~/src — zsh");
        assert_eq!(focus.source, "hyprland");
    }

    #[test]
    fn empty_or_unmapped_windows_are_ignored() {
        assert!(parse_hyprland("{}").is_none());
        assert!(parse_hyprland("{\"mapped\":false,\"class\":\"kitty\"}").is_none());
        assert!(parse_hyprland("not json").is_none());
        let focus = parse_hyprland("{\"class\":\"\",\"title\":\"only title\"}").unwrap();
        assert_eq!(focus.title, "only title");
        assert_eq!(focus.pid, None);
        assert!(parse_hyprland("{\"class\":\"rtop-watch\",\"title\":\"rtop watch\"}").is_none());
        assert!(parse_hyprland("{\"class\":\"foot\",\"title\":\"rtop · 进程\"}").is_none());
    }

    #[test]
    fn process_name_works_for_self() {
        let name = process_name(std::process::id());
        assert!(name.is_some());
    }
}
