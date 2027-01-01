//! User configuration (\`~/.config/rtop/rtop.toml\`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::i18n::Lang;

pub const MIN_REFRESH_MS: u64 = 200;
pub const MAX_REFRESH_MS: u64 = 60_000;
pub const DEFAULT_REFRESH_MS: u64 = 1_500;

/// The single desktop shortcut that opens a new locked panel. It is installed
/// into the desktop's keybinding file by `rtop hotkey install`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub enabled: bool,
    /// Open a new locked panel for the focused window.
    pub popup: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            popup: "SUPER + ALT + R".to_string(),
        }
    }
}

impl HotkeyConfig {
    pub fn sanitized(mut self) -> Self {
        let defaults = HotkeyConfig::default();
        let value = self.popup.trim().to_string();
        if value.is_empty() {
            self.popup = defaults.popup;
        } else {
            self.popup = value;
        }
        self
    }
}

/// Floating focus-watch window configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchConfig {
    /// Field keys shown in `rtop watch`, e.g. `process.cpu` or `gpu`.
    pub fields: Vec<String>,
    pub interval_ms: u64,
    /// Open/close the floating watch window together with focus following.
    pub auto_window: bool,
}

impl Default for WatchConfig {
    fn default() -> Self {
        Self {
            fields: default_watch_fields(),
            interval_ms: 1_000,
            auto_window: true,
        }
    }
}

pub fn default_watch_fields() -> Vec<String> {
    [
        "focus.title",
        "process.name",
        "process.cpu",
        "process.mem",
        "process.rss",
        "process.threads",
        "process.io",
        "process.path",
        "process.network",
        "system.cpu",
        "system.mem",
        "system.load",
        "system.temp",
        "gpu",
        "battery",
    ]
    .iter()
    .map(|field| (*field).to_string())
    .collect()
}

/// Desktop/window integration settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopConfig {
    /// Terminal executable (`foot`, `kitty`, `alacritty`, `ghostty`, `wezterm` or `xterm`).
    /// Empty/None auto-detects.
    pub terminal: Option<String>,
    pub popup_width: u16,
    pub popup_height: u16,
    pub watch_width: u16,
    pub watch_height: u16,
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            terminal: None,
            popup_width: 1_100,
            popup_height: 760,
            watch_width: 760,
            watch_height: 620,
        }
    }
}

/// TUI information panel height settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// Rows reserved for the watched-process context strip.
    pub context_rows: u16,
    /// Rows reserved for the global realtime file-change strip.
    pub file_changes_rows: u16,
    /// Width in columns of the side detail pane.
    pub detail_width: u16,
    /// Rows reserved for the network module's application activity layer.
    pub network_rows: u16,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            context_rows: 10,
            file_changes_rows: 12,
            detail_width: 52,
            network_rows: 12,
        }
    }
}

/// Persistent settings. Unknown keys are ignored.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub refresh_ms: u64,
    /// \`dark\`, \`light\` or \`auto\` (auto follows \`COLORFGBG\`).
    pub theme: String,
    /// \`auto\`, \`zh\` or \`en\`.
    pub language: String,
    pub api_bind: String,
    /// Bearer token. Empty disables authentication (loopback only).
    pub api_token: Option<String>,
    pub confirm_actions: bool,
    pub show_kernel_threads: bool,
    pub history_points: usize,
    pub process_limit: usize,
    pub export_dir: Option<String>,
    pub watch_pid: Option<u32>,
    /// Follow the focused window automatically.
    pub follow_focus: bool,
    pub hotkeys: HotkeyConfig,
    pub watch: WatchConfig,
    pub desktop: DesktopConfig,
    pub ui: UiConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            refresh_ms: DEFAULT_REFRESH_MS,
            theme: "auto".to_string(),
            language: "auto".to_string(),
            api_bind: "127.0.0.1:8642".to_string(),
            api_token: None,
            confirm_actions: true,
            show_kernel_threads: true,
            history_points: 60,
            process_limit: 2_000,
            export_dir: None,
            watch_pid: None,
            follow_focus: false,
            hotkeys: HotkeyConfig::default(),
            watch: WatchConfig::default(),
            desktop: DesktopConfig::default(),
            ui: UiConfig::default(),
        }
    }
}

impl Config {
    pub fn sanitized(mut self) -> Self {
        self.refresh_ms = self.refresh_ms.clamp(MIN_REFRESH_MS, MAX_REFRESH_MS);
        self.history_points = self.history_points.clamp(10, 600);
        self.process_limit = self.process_limit.clamp(50, 20_000);
        self.theme = match self.theme.to_lowercase().as_str() {
            "dark" => "dark",
            "light" => "light",
            _ => "auto",
        }
        .to_string();
        self.language = match self.language.to_lowercase().as_str() {
            "zh" | "cn" | "chinese" => "zh",
            "en" | "english" => "en",
            _ => "auto",
        }
        .to_string();
        if self.api_bind.trim().is_empty() {
            self.api_bind = "127.0.0.1:8642".to_string();
        }
        self.api_token = self
            .api_token
            .map(|token| token.trim().to_string())
            .filter(|token| !token.is_empty());
        self.hotkeys = self.hotkeys.sanitized();
        self.watch.interval_ms = self.watch.interval_ms.clamp(300, 10_000);
        self.watch.fields = self
            .watch
            .fields
            .iter()
            .map(|field| field.trim().to_string())
            .filter(|field| !field.is_empty())
            .take(64)
            .collect();
        if self.watch.fields.is_empty() {
            self.watch.fields = default_watch_fields();
        }
        for key in ["process.path", "process.network"] {
            if !self.watch.fields.iter().any(|field| field == key) {
                if self.watch.fields.len() >= 64 {
                    break;
                }
                self.watch.fields.push(key.to_string());
            }
        }
        self.desktop.terminal = self
            .desktop
            .terminal
            .map(|terminal| terminal.trim().to_string())
            .filter(|terminal| !terminal.is_empty());
        self.desktop.popup_width = self.desktop.popup_width.clamp(480, 4_000);
        self.desktop.popup_height = self.desktop.popup_height.clamp(320, 3_000);
        self.desktop.watch_width = self.desktop.watch_width.clamp(360, 4_000);
        self.desktop.watch_height = self.desktop.watch_height.clamp(300, 3_000);
        self.ui.context_rows = self.ui.context_rows.clamp(4, 30);
        self.ui.file_changes_rows = self.ui.file_changes_rows.clamp(4, 30);
        self.ui.detail_width = self.ui.detail_width.clamp(30, 90);
        self.ui.network_rows = self.ui.network_rows.clamp(4, 30);
        self
    }

    /// Language selected by config + environment.
    pub fn lang(&self) -> Lang {
        Lang::resolve(&self.language)
    }

    /// \`$RTOP_CONFIG\`, else XDG/APPDATA config directory.
    pub fn path() -> PathBuf {
        if let Some(path) = std::env::var_os("RTOP_CONFIG").filter(|value| !value.is_empty()) {
            return PathBuf::from(path);
        }
        if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
            return PathBuf::from(dir).join("rtop").join("rtop.toml");
        }
        #[cfg(windows)]
        {
            if let Some(dir) = std::env::var_os("APPDATA").filter(|value| !value.is_empty()) {
                return PathBuf::from(dir).join("rtop").join("rtop.toml");
            }
        }
        if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
            return PathBuf::from(home)
                .join(".config")
                .join("rtop")
                .join("rtop.toml");
        }
        PathBuf::from("rtop.toml")
    }

    /// Load the default path. A missing file is not an error.
    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => {
                return Err(Error::config(format!(
                    "cannot read {}: {error}",
                    path.display()
                )));
            }
        };
        Self::from_toml(&text)
            .map_err(|error| Error::config(format!("invalid config {}: {error}", path.display())))
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        toml::from_str::<Self>(text)
            .map(Self::sanitized)
            .map_err(|error| Error::config(error.to_string()))
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|error| Error::config(error.to_string()))
    }

    pub fn save(&self) -> Result<PathBuf> {
        let path = Self::path();
        self.save_to(&path)?;
        Ok(path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_toml()?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(metadata) = std::fs::metadata(path) {
                let mut permissions = metadata.permissions();
                permissions.set_mode(0o600);
                let _ = std::fs::set_permissions(path, permissions);
            }
        }
        Ok(())
    }

    /// Effective export directory (supports a leading `~/`).
    pub fn export_dir(&self) -> PathBuf {
        if let Some(dir) = &self.export_dir {
            if let Some(rest) = dir.strip_prefix("~/")
                && let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty())
            {
                return PathBuf::from(home).join(rest);
            }
            return PathBuf::from(dir);
        }
        if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
            return PathBuf::from(home).join("rtop-exports");
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    /// Resolve \`auto\` theme from \`COLORFGBG\` (\`15;0\` means dark).
    pub fn dark_mode(&self) -> bool {
        match self.theme.as_str() {
            "light" => false,
            "dark" => true,
            _ => std::env::var("COLORFGBG")
                .ok()
                .and_then(|value| {
                    value
                        .split(';')
                        .next_back()
                        .and_then(|bg| bg.parse::<u8>().ok())
                })
                .map(|bg| bg < 8)
                .unwrap_or(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("rtop-test-{}-{name}", std::process::id()));
        path
    }

    #[test]
    fn defaults_are_sane() {
        let config = Config::default();
        assert_eq!(config.refresh_ms, DEFAULT_REFRESH_MS);
        assert_eq!(config.theme, "auto");
        assert_eq!(config.language, "auto");
        assert!(config.confirm_actions);
        assert!(Config::from_toml("").is_ok());
    }

    #[test]
    fn partial_config_keeps_defaults_and_clamps() {
        let config = Config::from_toml(
            r#"
refresh_ms = 5
theme = "LIGHT"
language = "ENGLISH"
history_points = 1
process_limit = 99999
api_token = "  secret  "
"#,
        )
        .unwrap();
        assert_eq!(config.refresh_ms, MIN_REFRESH_MS);
        assert_eq!(config.theme, "light");
        assert_eq!(config.language, "en");
        assert_eq!(config.lang(), Lang::En);
        assert_eq!(config.history_points, 10);
        assert_eq!(config.process_limit, 20_000);
        assert_eq!(config.api_token.as_deref(), Some("secret"));
        assert_eq!(config.api_bind, "127.0.0.1:8642");
    }

    #[test]
    fn invalid_values_fall_back() {
        let config = Config::from_toml("theme = \"neon\"\nlanguage = \"klingon\"").unwrap();
        assert_eq!(config.theme, "auto");
        assert_eq!(config.language, "auto");
    }

    #[test]
    fn detail_width_is_clamped() {
        let config = Config::from_toml(
            "[ui]
detail_width = 200
",
        )
        .unwrap();
        assert_eq!(config.ui.detail_width, 90);
        let config = Config::from_toml(
            "[ui]
detail_width = 1
",
        )
        .unwrap();
        assert_eq!(config.ui.detail_width, 30);
    }

    #[test]
    fn ui_panel_rows_are_clamped() {
        let config = Config::from_toml(
            "[ui]
context_rows = 99
file_changes_rows = 1
detail_width = 200
",
        )
        .unwrap();
        assert_eq!(config.ui.context_rows, 30);
        assert_eq!(config.ui.file_changes_rows, 4);
        assert_eq!(config.ui.detail_width, 90);
        let config = Config::from_toml(
            "[ui]
network_rows = 200
",
        )
        .unwrap();
        assert_eq!(config.ui.network_rows, 30);
    }

    #[test]
    fn roundtrip_and_missing_file() {
        let path = temp_path("config.toml");
        let _ = std::fs::remove_file(&path);
        assert_eq!(Config::load_from(&path).unwrap().refresh_ms, 1_500);
        let config = Config {
            refresh_ms: 2_000,
            theme: "light".into(),
            language: "en".into(),
            ..Default::default()
        };
        config.save_to(&path).unwrap();
        let loaded = Config::load_from(&path).unwrap();
        assert_eq!(loaded.refresh_ms, 2_000);
        assert_eq!(loaded.theme, "light");
        assert_eq!(loaded.language, "en");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn nested_hotkey_watch_and_desktop_settings() {
        let config = Config::from_toml(
            r#"
[hotkeys]
popup = "CTRL + ALT + P"
processes = ""
[watch]
fields = ["process.cpu", "gpu", ""]
interval_ms = 100
auto_window = false
[desktop]
terminal = " foot "
popup_width = 100
"#,
        )
        .unwrap();
        assert_eq!(config.hotkeys.popup, "CTRL + ALT + P");
        assert_eq!(
            config.watch.fields,
            vec!["process.cpu", "gpu", "process.path", "process.network"]
        );
        assert_eq!(config.watch.interval_ms, 300);
        assert!(!config.watch.auto_window);
        assert_eq!(config.desktop.terminal.as_deref(), Some("foot"));
        assert_eq!(config.desktop.popup_width, 480);
        assert!(config.watch.fields.iter().all(|field| !field.is_empty()));
    }

    #[test]
    fn default_watch_fields_are_populated() {
        let config = Config::default();
        assert!(config.hotkeys.enabled);
        assert!(config.watch.auto_window);
        assert!(config.watch.fields.iter().any(|field| field == "gpu"));
        assert!(
            config
                .watch
                .fields
                .iter()
                .any(|field| field == "process.path")
        );
        assert!(
            config
                .watch
                .fields
                .iter()
                .any(|field| field == "process.network")
        );
        assert!(
            Config::from_toml("[watch]\nfields = [\"process.cpu\"]\n")
                .unwrap()
                .watch
                .fields
                .iter()
                .any(|field| field == "process.network")
        );
        let roundtrip = Config::from_toml(&config.to_toml().unwrap()).unwrap();
        assert_eq!(roundtrip.hotkeys.popup, config.hotkeys.popup);
        assert_eq!(roundtrip.watch.fields, config.watch.fields);
    }

    #[cfg(unix)]
    #[test]
    fn saved_config_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let path = temp_path("private.toml");
        Config::default().save_to(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config may contain an API token");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn malformed_config_is_an_error() {
        let error = Config::from_toml("refresh_ms = \"nope\"").unwrap_err();
        assert!(matches!(error, Error::Config(_)));
    }

    #[test]
    fn config_path_ends_with_expected_file() {
        let path = Config::path();
        assert_eq!(path.file_name().unwrap(), "rtop.toml");
        assert!(path.to_string_lossy().contains("rtop"));
    }

    #[test]
    fn theme_resolution() {
        let dark = Config {
            theme: "dark".into(),
            ..Default::default()
        };
        assert!(dark.dark_mode());
        let light = Config {
            theme: "light".into(),
            ..Default::default()
        };
        assert!(!light.dark_mode());
    }
}
