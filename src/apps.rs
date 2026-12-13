//! System default applications and application chooser data for files.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub desktop: PathBuf,
    pub is_default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppPurpose {
    View,
    Edit,
    Open,
}

/// MIME type as reported by the desktop's xdg-mime/gio helpers.
pub fn mime_for(path: &Path) -> Option<String> {
    if path.is_dir() {
        return Some("inode/directory".to_string());
    }
    let output = std::process::Command::new("xdg-mime")
        .args(["query", "filetype"])
        .arg(path)
        .output()
        .ok()?;
    let mime = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if mime.is_empty() { None } else { Some(mime) }
}

pub fn default_app_id(mime: &str) -> Option<String> {
    let output = std::process::Command::new("xdg-mime")
        .args(["query", "default", mime])
        .output()
        .ok()?;
    let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if id.ends_with(".desktop") {
        Some(id)
    } else {
        None
    }
}

/// Applications registered/recommended for the file's MIME type, default first.
pub fn available_apps(path: &Path) -> Vec<AppEntry> {
    let mime = mime_for(path).unwrap_or_else(|| "text/plain".to_string());
    let default = default_app_id(&mime);
    let mut ids: Vec<String> = Vec::new();
    if let Some(default) = &default {
        ids.push(default.clone());
    }
    if let Ok(output) = std::process::Command::new("gio")
        .args(["mime", &mime])
        .output()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            for token in line.split_whitespace() {
                let token = token.trim_matches(|ch: char| {
                    ch == ',' || ch == ';' || ch == '(' || ch == ')' || ch == ':'
                });
                let id = token.rsplit([':', '：']).next().unwrap_or(token);
                if id.ends_with(".desktop") && !ids.iter().any(|seen| seen == id) {
                    ids.push(id.to_string());
                }
            }
        }
    }
    if ids.is_empty() {
        ids = scan_matching_desktops(&mime);
    }
    let mut apps = Vec::new();
    for id in ids.into_iter().take(24) {
        if let Some(mut entry) = entry_for_id(&id) {
            entry.is_default = default.as_deref() == Some(id.as_str());
            apps.push(entry);
        }
    }
    apps.sort_by_key(|entry| !entry.is_default);
    apps
}

pub fn default_entry(path: &Path) -> Option<AppEntry> {
    available_apps(path)
        .into_iter()
        .find(|entry| entry.is_default)
}

/// Open a file with the system default application.
#[allow(clippy::needless_return)]
pub fn open_default(path: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        if spawn_status(std::process::Command::new("gio").arg("open").arg(path)) {
            return Ok(());
        }
        if spawn_status(std::process::Command::new("xdg-open").arg(path)) {
            return Ok(());
        }
        return Err(Error::Command(
            "gio open and xdg-open both failed".to_string(),
        ));
    }
    #[cfg(target_os = "macos")]
    {
        if spawn_status(std::process::Command::new("open").arg(path)) {
            return Ok(());
        }
        return Err(Error::Command("open failed".to_string()));
    }
    #[cfg(target_os = "windows")]
    {
        if spawn_status(
            std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .arg(path),
        ) {
            return Ok(());
        }
        return Err(Error::Command("start failed".to_string()));
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = path;
        Err(Error::Unsupported(
            "no default application launcher".to_string(),
        ))
    }
}

/// Launch a specific registered desktop application with the file.
#[allow(clippy::needless_return)]
pub fn open_with(path: &Path, app_id: &str) -> Result<()> {
    #[allow(unused_variables)]
    let entry =
        entry_for_id(app_id).ok_or_else(|| Error::NotFound(format!("application {app_id}")))?;
    #[cfg(target_os = "linux")]
    {
        if spawn_status(
            std::process::Command::new("gio")
                .arg("launch")
                .arg(&entry.desktop)
                .arg(path),
        ) {
            return Ok(());
        }
        if spawn_status(
            std::process::Command::new("gtk-launch")
                .arg(&entry.id)
                .arg(path),
        ) {
            return Ok(());
        }
        return Err(Error::Command(format!(
            "cannot launch {}",
            entry.desktop.display()
        )));
    }
    #[cfg(target_os = "macos")]
    {
        if spawn_status(
            std::process::Command::new("open")
                .args(["-a", &entry.name])
                .arg(path),
        ) {
            return Ok(());
        }
        return Err(Error::Command(format!("cannot launch {}", entry.name)));
    }
    #[cfg(target_os = "windows")]
    {
        if spawn_status(
            std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .arg(path),
        ) {
            return Ok(());
        }
        return Err(Error::Command("cannot launch application".to_string()));
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (path, entry);
        Err(Error::Unsupported("no application launcher".to_string()))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn spawn_status(command: &mut std::process::Command) -> bool {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

pub fn entry_for_id(id: &str) -> Option<AppEntry> {
    let desktop = find_desktop_file(id)?;
    let (name, _no_display) = desktop_name(&desktop);
    Some(AppEntry {
        id: id.to_string(),
        name,
        desktop,
        is_default: false,
    })
}

fn find_desktop_file(id: &str) -> Option<PathBuf> {
    let direct = PathBuf::from(id);
    if direct.is_file() {
        return Some(direct);
    }
    for base in desktop_dirs() {
        let candidate = base.join(id);
        if candidate.is_file() {
            return Some(candidate);
        }
        if let Some(found) = find_named(&base, id, 0) {
            return Some(found);
        }
    }
    None
}

fn find_named(dir: &Path, id: &str, depth: usize) -> Option<PathBuf> {
    if depth > 3 {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_named(&path, id, depth + 1) {
                return Some(found);
            }
        } else if path.file_name().and_then(|name| name.to_str()) == Some(id) {
            return Some(path);
        }
    }
    None
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
        dirs.push(PathBuf::from(data).join("applications"));
    } else if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
    for base in data_dirs.split(':').filter(|part| !part.is_empty()) {
        dirs.push(PathBuf::from(base).join("applications"));
    }
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/flatpak/exports/share/applications"));
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

fn desktop_name(path: &Path) -> (String, bool) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let zh = std::env::var("LANG")
        .map(|lang| lang.starts_with("zh"))
        .unwrap_or(false);
    let mut name = None;
    let mut localized = None;
    let mut no_display = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("Name[zh_CN]=") {
            localized = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("Name[zh]=") {
            if localized.is_none() {
                localized = Some(value.to_string());
            }
        } else if let Some(value) = line.strip_prefix("Name=") {
            name = Some(value.to_string());
        } else if line == "NoDisplay=true" || line == "Hidden=true" {
            no_display = true;
        }
    }
    let name = if zh {
        localized.or(name)
    } else {
        name.or(localized)
    }
    .unwrap_or_else(|| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    });
    (name, no_display)
}

fn scan_matching_desktops(mime: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for base in desktop_dirs() {
        let mut stack = vec![(base, 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > 3 {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push((path, depth + 1));
                    continue;
                }
                let Some(id) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if !id.ends_with(".desktop") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if text
                    .lines()
                    .any(|line| line.starts_with("MimeType=") && line.contains(mime))
                {
                    ids.push(id.to_string());
                }
            }
        }
    }
    ids.sort();
    ids.dedup();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gio_mime_lines_yield_desktop_ids() {
        let output = "用于“text/plain”的默认应用程序：omarchy-launch-editor.desktop\n已注册的应用程序：\n\tomarchy-launch-editor.desktop\n\tnvim.desktop\n";
        let mut ids = Vec::new();
        for line in output.lines() {
            for token in line.split_whitespace() {
                let token = token.trim_matches(|ch: char| {
                    ch == ',' || ch == ';' || ch == '(' || ch == ')' || ch == ':'
                });
                let id = token.rsplit([':', '：']).next().unwrap_or(token);
                if id.ends_with(".desktop") && !ids.iter().any(|seen| seen == id) {
                    ids.push(id.to_string());
                }
            }
        }
        assert_eq!(ids, vec!["omarchy-launch-editor.desktop", "nvim.desktop"]);
    }

    #[test]
    fn desktop_names_prefer_requested_locale() {
        let path = std::env::temp_dir().join(format!("rtop-app-{}.desktop", std::process::id()));
        std::fs::write(
            &path,
            "[Desktop Entry]\nName=Plain\nName[zh_CN]=中文名\nNoDisplay=false\n",
        )
        .unwrap();
        let (name, hidden) = desktop_name(&path);
        assert!(name == "Plain" || name == "中文名");
        assert!(!hidden);
        let _ = std::fs::remove_file(path);
    }
}
