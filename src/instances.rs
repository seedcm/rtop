//! Cross-instance registry for every interactive rtop process.
//!
//! Each TUI, popup and watch window writes a small JSON record under the
//! per-user runtime directory. Any instance can list, pause, minimize or close
//! another instance without a daemon. Window hiding/restoration is compositor
//! specific; Hyprland is supported here.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::desktop;
use crate::error::{Error, Result};
use crate::focus;
use crate::i18n::Lang;
use crate::model::Section;

pub const HIDDEN_WORKSPACE: &str = "special:rtop-minimized";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum InstanceKind {
    #[default]
    Tui,
    Popup,
    Watch,
}

impl InstanceKind {
    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Tui, Lang::Zh) => "主界面",
            (Self::Popup, Lang::Zh) => "弹窗",
            (Self::Watch, Lang::Zh) => "监视窗",
            (Self::Tui, Lang::En) => "TUI",
            (Self::Popup, Lang::En) => "popup",
            (Self::Watch, Lang::En) => "watch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstanceState {
    Running,
    Paused,
    Minimized,
}

impl InstanceState {
    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Running, Lang::Zh) => "运行中",
            (Self::Paused, Lang::Zh) => "已暂停",
            (Self::Minimized, Lang::Zh) => "已最小化",
            (Self::Running, Lang::En) => "running",
            (Self::Paused, Lang::En) => "paused",
            (Self::Minimized, Lang::En) => "minimized",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceRecord {
    pub pid: u32,
    pub kind: InstanceKind,
    pub target_pid: Option<u32>,
    pub target_name: String,
    pub target_title: String,
    pub title: String,
    pub terminal_pid: Option<u32>,
    pub state: InstanceState,
    pub paused: bool,
    pub minimized: bool,
    pub workspace: Option<String>,
    pub window_address: Option<String>,
    pub started_at: u64,
}

impl InstanceRecord {
    pub fn state(&self) -> InstanceState {
        if self.minimized {
            InstanceState::Minimized
        } else if self.paused {
            InstanceState::Paused
        } else {
            InstanceState::Running
        }
    }

    pub fn target_label(&self) -> String {
        if let Some(pid) = self.target_pid {
            if self.target_name.is_empty() {
                format!("PID {pid}")
            } else {
                format!("{pid} · {}", self.target_name)
            }
        } else if self.target_title.is_empty() {
            "—".to_string()
        } else {
            self.target_title.clone()
        }
    }

    pub fn uptime_secs(&self) -> u64 {
        now_secs().saturating_sub(self.started_at)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceCommand {
    Pause,
    Resume,
    Close,
}

pub struct InstanceGuard {
    pub record: InstanceRecord,
    path: PathBuf,
}

impl InstanceGuard {
    pub fn register(
        kind: InstanceKind,
        target_pid: Option<u32>,
        target_name: String,
        target_title: String,
        title: String,
    ) -> Option<Self> {
        ensure_dirs().ok()?;
        let record = InstanceRecord {
            pid: std::process::id(),
            kind,
            target_pid,
            target_name,
            target_title,
            title,
            terminal_pid: focus::terminal_ancestor(),
            state: InstanceState::Running,
            paused: false,
            minimized: false,
            workspace: None,
            window_address: None,
            started_at: now_secs(),
        };
        let path = record_path(record.pid);
        write_record(&path, &record).ok()?;
        Some(Self { record, path })
    }

    pub fn pid(&self) -> u32 {
        self.record.pid
    }

    /// Read and consume a command sent by another rtop instance.
    pub fn take_command(&self) -> Option<InstanceCommand> {
        let path = command_path(self.record.pid);
        let text = fs::read_to_string(&path).ok()?;
        let _ = fs::remove_file(&path);
        match text.trim() {
            "pause" => Some(InstanceCommand::Pause),
            "resume" => Some(InstanceCommand::Resume),
            "close" => Some(InstanceCommand::Close),
            _ => None,
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.record.paused = paused;
        self.record.state = self.record.state();
        self.persist();
    }

    pub fn set_minimized(&mut self, minimized: bool) {
        self.record.minimized = minimized;
        self.record.state = self.record.state();
        self.persist();
    }

    pub fn set_target(&mut self, pid: Option<u32>, name: String, title: String) {
        self.record.target_pid = pid;
        self.record.target_name = name;
        self.record.target_title = title;
        self.persist();
    }

    fn persist(&self) {
        // Merge into the latest on-disk record so an external minimize/restore
        // update is not overwritten by a stale local copy.
        let mut latest = read_record(&self.path).unwrap_or_else(|| self.record.clone());
        // Minimize/restore and the window address are owned by the manager/
        // hotkey path. Only merge the state the running process owns.
        latest.paused = self.record.paused;
        latest.state = latest.state();
        latest.target_pid = self.record.target_pid;
        latest.target_name = self.record.target_name.clone();
        latest.target_title = self.record.target_title.clone();
        latest.title = self.record.title.clone();
        let _ = write_record(&self.path, &latest);
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(command_path(self.record.pid));
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

pub fn runtime_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("RTOP_RUNTIME_DIR") {
        return PathBuf::from(path);
    }
    if let Some(path) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(path).join("rtop");
    }
    #[cfg(unix)]
    {
        let uid = unsafe { libc::geteuid() };
        std::env::temp_dir().join(format!("rtop-{uid}"))
    }
    #[cfg(not(unix))]
    {
        std::env::temp_dir().join("rtop")
    }
}

fn instances_dir() -> PathBuf {
    runtime_dir().join("instances")
}

fn commands_dir() -> PathBuf {
    runtime_dir().join("commands")
}

fn ensure_dirs() -> Result<()> {
    for dir in [runtime_dir(), instances_dir(), commands_dir()] {
        fs::create_dir_all(&dir)
            .map_err(|error| Error::Command(format!("create {}: {error}", dir.display())))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
    }
    Ok(())
}

fn record_path(pid: u32) -> PathBuf {
    instances_dir().join(format!("{pid}.json"))
}

fn command_path(pid: u32) -> PathBuf {
    commands_dir().join(format!("{pid}.cmd"))
}

fn write_record(path: &Path, record: &InstanceRecord) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("tmp");
    let data = serde_json::to_vec(record)?;
    {
        let mut file = fs::File::create(&temp)?;
        file.write_all(&data)?;
        file.sync_all().ok();
    }
    fs::rename(temp, path)
}

fn read_record(path: &Path) -> Option<InstanceRecord> {
    let data = fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

pub fn scan() -> Vec<InstanceRecord> {
    ensure_dirs().ok();
    let mut records = Vec::new();
    let Ok(entries) = fs::read_dir(instances_dir()) else {
        return records;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(record) = read_record(&path) else {
            continue;
        };
        if alive(record.pid) {
            records.push(record);
        } else {
            let _ = fs::remove_file(path);
        }
    }
    records.sort_by(|a, b| {
        a.started_at
            .cmp(&b.started_at)
            .then_with(|| a.pid.cmp(&b.pid))
    });
    records
}

pub fn alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        Path::new("/proc").join(pid.to_string()).exists()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        return unsafe { libc::kill(pid as i32, 0) == 0 };
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn update_record<F>(pid: u32, f: F) -> Option<InstanceRecord>
where
    F: FnOnce(&mut InstanceRecord),
{
    let path = record_path(pid);
    let mut record = read_record(&path)?;
    f(&mut record);
    record.state = record.state();
    write_record(&path, &record).ok()?;
    Some(record)
}

pub fn set_minimized(
    pid: u32,
    minimized: bool,
    workspace: Option<String>,
) -> Option<InstanceRecord> {
    update_record(pid, |record| {
        record.minimized = minimized;
        if minimized {
            if workspace.is_some() {
                record.workspace = workspace;
            }
        } else {
            record.workspace = None;
        }
    })
}

pub fn set_window(pid: u32, address: Option<String>) {
    let _ = update_record(pid, |record| record.window_address = address);
}

fn send_command(pid: u32, command: &str) -> Result<()> {
    ensure_dirs()?;
    let path = command_path(pid);
    let temp = path.with_extension("tmp");
    let mut file = fs::File::create(&temp)
        .map_err(|error| Error::Command(format!("create {}: {error}", temp.display())))?;
    file.write_all(command.as_bytes())
        .map_err(|error| Error::Command(format!("write {}: {error}", path.display())))?;
    fs::rename(&temp, &path)
        .map_err(|error| Error::Command(format!("rename {}: {error}", path.display())))?;
    Ok(())
}

pub fn pause(pid: u32) -> Result<()> {
    send_command(pid, "pause")
}

pub fn resume(pid: u32) -> Result<()> {
    send_command(pid, "resume")
}

/// Ask the instance to exit, then terminate it if it does not disappear.
pub fn close(pid: u32) -> Result<()> {
    if pid == std::process::id() {
        return Err(Error::invalid(
            "cannot close the current instance from its own manager",
        ));
    }
    let _ = send_command(pid, "close");
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if !alive(pid) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if alive(pid) {
            #[cfg(unix)]
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
            #[cfg(windows)]
            {
                let _ = Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .status();
            }
        }
    });
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Window {
    pub address: String,
    pub title: String,
    pub class: String,
    pub pid: u32,
    pub workspace_id: i64,
    pub workspace_name: String,
}

pub fn clients() -> Vec<Window> {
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
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&json) else {
        return Vec::new();
    };
    let Some(clients) = value.as_array() else {
        return Vec::new();
    };
    clients
        .iter()
        .filter_map(|client| {
            let address = client.get("address")?.as_str()?.to_string();
            let workspace = client.get("workspace");
            Some(Window {
                address,
                title: client
                    .get("title")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_string(),
                class: client
                    .get("class")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_string(),
                pid: client
                    .get("pid")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0) as u32,
                workspace_id: workspace
                    .and_then(|value| value.get("id"))
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0),
                workspace_name: workspace
                    .and_then(|value| value.get("name"))
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

pub fn active_window() -> Option<Window> {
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
    let value: serde_json::Value = serde_json::from_str(&json).ok()?;
    let address = value.get("address")?.as_str()?.to_string();
    let workspace = value.get("workspace");
    Some(Window {
        address,
        title: value
            .get("title")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string(),
        class: value
            .get("class")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string(),
        pid: value
            .get("pid")
            .and_then(|value| value.as_u64())
            .unwrap_or(0) as u32,
        workspace_id: workspace
            .and_then(|value| value.get("id"))
            .and_then(|value| value.as_i64())
            .unwrap_or(0),
        workspace_name: workspace
            .and_then(|value| value.get("name"))
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string(),
    })
}

fn title_target_pid(title: &str) -> Option<u32> {
    let (_, tail) = title.rsplit_once('[')?;
    let (number, _) = tail.split_once(']')?;
    number.trim().parse().ok()
}

pub fn record_for_window(record: &InstanceRecord, window: &Window) -> bool {
    if let Some(address) = &record.window_address
        && address == &window.address
    {
        return true;
    }
    if record.kind == InstanceKind::Popup {
        if window.class == desktop::POPUP_APP_ID {
            if let Some(target) = record.target_pid
                && title_target_pid(&window.title) == Some(target)
            {
                return true;
            }
            if record.target_pid.is_none() && record.terminal_pid == Some(window.pid) {
                return true;
            }
        }
        return false;
    }
    record.terminal_pid == Some(window.pid)
}

pub fn window_for(record: &InstanceRecord) -> Option<Window> {
    let windows = clients();
    if let Some(address) = &record.window_address
        && let Some(window) = windows.iter().find(|window| &window.address == address)
    {
        return Some(window.clone());
    }
    windows.into_iter().find(|window| {
        if record.kind == InstanceKind::Popup {
            if window.class != desktop::POPUP_APP_ID {
                return false;
            }
            if let Some(target) = record.target_pid {
                return title_target_pid(&window.title) == Some(target);
            }
            return record.terminal_pid == Some(window.pid);
        }
        record.terminal_pid == Some(window.pid)
    })
}

pub fn record_for_active() -> Option<InstanceRecord> {
    let active = active_window()?;
    scan()
        .into_iter()
        .find(|record| record_for_window(record, &active))
}

fn dispatch(expression: &str) -> Result<()> {
    let output = Command::new("hyprctl")
        .args(["dispatch", expression])
        .output()
        .map_err(|error| Error::Command(format!("cannot run hyprctl: {error}")))?;
    if !output.status.success() {
        return Err(Error::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

fn workspace_target(window: &Window) -> String {
    if !window.workspace_name.is_empty() {
        window.workspace_name.clone()
    } else {
        window.workspace_id.to_string()
    }
}

pub fn minimize(record: &InstanceRecord) -> Result<InstanceRecord> {
    let window = window_for(record)
        .ok_or_else(|| Error::NotFound("cannot find the instance window".into()))?;
    let workspace = workspace_target(&window);
    let expression = format!(
        "hl.dsp.window.move({{ workspace = '{}', window = 'address:{}' }})",
        HIDDEN_WORKSPACE, window.address
    );
    dispatch(&expression)?;
    let updated = set_minimized(record.pid, true, Some(workspace))
        .ok_or_else(|| Error::NotFound("instance record disappeared".into()))?;
    set_window(record.pid, Some(window.address));
    Ok(updated)
}

pub fn restore(record: &InstanceRecord) -> Result<InstanceRecord> {
    let window = window_for(record)
        .ok_or_else(|| Error::NotFound("cannot find the minimized instance window".into()))?;
    let workspace = record
        .workspace
        .clone()
        .filter(|workspace| !workspace.is_empty())
        .unwrap_or_else(|| workspace_target(&window));
    let move_expression = format!(
        "hl.dsp.window.move({{ workspace = '{}', window = 'address:{}' }})",
        workspace.replace('\'', ""),
        window.address
    );
    dispatch(&move_expression)?;
    let focus_expression = format!("hl.dsp.focus({{ window = 'address:{}' }})", window.address);
    let _ = dispatch(&focus_expression);
    let updated = set_minimized(record.pid, false, None)
        .ok_or_else(|| Error::NotFound("instance record disappeared".into()))?;
    set_window(record.pid, Some(window.address));
    Ok(updated)
}

pub fn focus(record: &InstanceRecord) -> Result<InstanceRecord> {
    let window = window_for(record)
        .ok_or_else(|| Error::NotFound("cannot find the instance window".into()))?;
    let expression = format!("hl.dsp.focus({{ window = 'address:{}' }})", window.address);
    dispatch(&expression)?;
    set_window(record.pid, Some(window.address));
    Ok(record.clone())
}

pub fn toggle_minimized(record: &InstanceRecord) -> Result<InstanceRecord> {
    if record.minimized {
        restore(record)
    } else {
        minimize(record)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleOutcome {
    Minimized,
    Restored,
    Spawned,
    NoFocus,
}

struct ToggleLock {
    path: PathBuf,
}

impl ToggleLock {
    fn acquire() -> Result<Self> {
        ensure_dirs()?;
        let path = runtime_dir().join("toggle.lock");
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(metadata) = fs::metadata(&path)
                        && metadata
                            .modified()
                            .ok()
                            .and_then(|time| time.elapsed().ok())
                            .is_some_and(|elapsed| elapsed > Duration::from_secs(5))
                    {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(Error::Command(
                            "another rtop toggle is still in progress".into(),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => {
                    return Err(Error::Command(format!(
                        "create {}: {error}",
                        path.display()
                    )));
                }
            }
        }
    }
}

impl Drop for ToggleLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn toggle_record(record: &InstanceRecord) -> Result<ToggleOutcome> {
    if record.minimized {
        restore(record)?;
        Ok(ToggleOutcome::Restored)
    } else {
        minimize(record)?;
        Ok(ToggleOutcome::Minimized)
    }
}

fn most_recent_minimized(records: &[InstanceRecord]) -> Option<InstanceRecord> {
    records
        .iter()
        .filter(|record| record.kind == InstanceKind::Popup && record.minimized)
        .max_by_key(|record| record.started_at)
        .or_else(|| {
            records
                .iter()
                .filter(|record| record.minimized)
                .max_by_key(|record| record.started_at)
        })
        .cloned()
}

fn wait_for_popup(target_pid: u32) -> Option<InstanceRecord> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(record) = scan().into_iter().find(|record| {
            record.kind == InstanceKind::Popup && record.target_pid == Some(target_pid)
        }) {
            return Some(record);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The SUPER+ALT+R action: toggle the existing popup for the focused process,
/// restore the most recently minimized popup, or create a new one.
pub fn toggle_focus(
    config: &Config,
    section: Option<Section>,
    lang: Lang,
) -> Result<ToggleOutcome> {
    let _lock = ToggleLock::acquire()?;
    let records = scan();

    if let Some(record) = record_for_active() {
        return toggle_record(&record);
    }

    let focus = focus::detect();
    let target_pid = focus.as_ref().and_then(|focus| focus.pid);
    if let Some(pid) = target_pid
        && let Some(record) = records
            .iter()
            .find(|record| record.kind == InstanceKind::Popup && record.target_pid == Some(pid))
    {
        return toggle_record(record);
    }
    if let Some(record) = most_recent_minimized(&records) {
        restore(&record)?;
        return Ok(ToggleOutcome::Restored);
    }
    let Some(mut focus) = focus else {
        return Ok(ToggleOutcome::NoFocus);
    };
    let pid = focus
        .pid
        .ok_or_else(|| Error::invalid("the focused window has no pid / 焦点窗口没有可用 PID"))?;
    if focus.app.is_empty() {
        focus.app = focus::process_name(pid).unwrap_or_default();
    }
    if focus.class.is_empty() {
        focus.class = focus.app.clone();
    }
    desktop::spawn_popup_locked(config, section, lang, &focus)?;
    let _ = wait_for_popup(pid);
    Ok(ToggleOutcome::Spawned)
}

/// Resolve a record by PID for manager actions.
pub fn record(pid: u32) -> Option<InstanceRecord> {
    scan().into_iter().find(|record| record.pid == pid)
}

/// Group records by PID for callers that need a map.
pub fn by_pid() -> BTreeMap<u32, InstanceRecord> {
    scan()
        .into_iter()
        .map(|record| (record.pid, record))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_titles_expose_the_target_pid() {
        assert_eq!(title_target_pid("rtop · Firefox [1234]"), Some(1234));
        assert_eq!(title_target_pid("rtop · no pid"), None);
        assert_eq!(title_target_pid("rtop · [bad]"), None);
    }

    #[test]
    fn state_prefers_minimized_then_paused() {
        let mut record = InstanceRecord {
            pid: 1,
            kind: InstanceKind::Popup,
            target_pid: Some(2),
            target_name: "app".into(),
            target_title: String::new(),
            title: String::new(),
            terminal_pid: None,
            state: InstanceState::Running,
            paused: false,
            minimized: false,
            workspace: None,
            window_address: None,
            started_at: 0,
        };
        assert_eq!(record.state(), InstanceState::Running);
        record.paused = true;
        assert_eq!(record.state(), InstanceState::Paused);
        record.minimized = true;
        assert_eq!(record.state(), InstanceState::Minimized);
    }
}
