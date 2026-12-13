//! User configuration (\`~/.config/rtop/rtop.toml\`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::i18n::Lang;

pub const MIN_REFRESH_MS: u64 = 200;
pub const MAX_REFRESH_MS: u64 = 60_000;
pub const DEFAULT_REFRESH_MS: u64 = 1_500;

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
