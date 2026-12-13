//! Install and control the rtop daemon as a systemd user unit.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Unit file name used for the daemon.
pub const UNIT_NAME: &str = "rtop-daemon.service";

/// Parameters baked into the generated unit.
#[derive(Debug, Clone)]
pub struct UnitOptions {
    pub executable: PathBuf,
    pub bind: String,
    pub config: Option<PathBuf>,
}

impl UnitOptions {
    pub fn new(executable: PathBuf, bind: impl Into<String>) -> Self {
        Self {
            executable,
            bind: bind.into(),
            config: None,
        }
    }
}

fn systemd_exec_arg(arg: &str) -> String {
    let escaped = arg
        .replace('%', "%%")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    if escaped.chars().any(char::is_whitespace) || escaped.contains('"') {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

/// Build the complete unit file.
pub fn unit_contents(options: &UnitOptions) -> String {
    let executable = systemd_exec_arg(&options.executable.display().to_string());
    let bind = systemd_exec_arg(&options.bind);
    let mut environment = String::new();
    if let Some(config) = &options.config {
        environment = format!(
            "Environment=RTOP_CONFIG={}\n",
            systemd_exec_arg(&config.display().to_string())
        );
    }
    format!(
        r#"[Unit]
Description=rtop system monitor daemon / rtop 系统信息守护进程
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart={executable} daemon --bind {bind}
Restart=on-failure
RestartSec=3
NoNewPrivileges=yes
PrivateTmp=yes
{environment}
[Install]
WantedBy=default.target
"#
    )
}

/// Run system commands, injectable for tests.
pub trait CommandRunner {
    fn run(&self, program: &str, args: &[&str]) -> Result<String>;
}

/// Runner that actually executes commands.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealRunner;

impl CommandRunner for RealRunner {
    fn run(&self, program: &str, args: &[&str]) -> Result<String> {
        let output = std::process::Command::new(program)
            .args(args)
            .output()
            .map_err(|error| Error::Command(format!("cannot run {program}: {error}")))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(Error::Command(if stderr.is_empty() {
                format!("{program} exited with {}", output.status)
            } else {
                format!("{program} failed: {stderr}")
            }))
        }
    }
}

/// \`~/.config/systemd/user/rtop-daemon.service\`.
pub fn user_unit_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(dir).join("systemd/user").join(UNIT_NAME);
    }
    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home)
            .join(".config/systemd/user")
            .join(UNIT_NAME);
    }
    PathBuf::from(UNIT_NAME)
}

fn install_at(
    unit_path: &Path,
    options: &UnitOptions,
    runner: &dyn CommandRunner,
) -> Result<PathBuf> {
    if let Some(parent) = unit_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(unit_path, unit_contents(options))?;
    runner.run("systemctl", &["--user", "daemon-reload"])?;
    runner.run("systemctl", &["--user", "enable", "--now", UNIT_NAME])?;
    Ok(unit_path.to_path_buf())
}

pub fn install_user_unit(options: &UnitOptions) -> Result<PathBuf> {
    install_at(&user_unit_path(), options, &RealRunner)
}

fn uninstall_at(unit_path: &Path, runner: &dyn CommandRunner) -> Result<()> {
    let _ = runner.run("systemctl", &["--user", "disable", "--now", UNIT_NAME]);
    if unit_path.exists() {
        std::fs::remove_file(unit_path)?;
    }
    runner.run("systemctl", &["--user", "daemon-reload"])?;
    Ok(())
}

pub fn uninstall_user_unit() -> Result<()> {
    uninstall_at(&user_unit_path(), &RealRunner)
}

/// Human-readable state of the user unit.
pub fn user_unit_status() -> Result<String> {
    let active = std::process::Command::new("systemctl")
        .args(["--user", "is-active", UNIT_NAME])
        .output()
        .map_err(|error| Error::Command(format!("cannot run systemctl: {error}")))?;
    let active_text = String::from_utf8_lossy(&active.stdout).trim().to_string();
    let enabled = std::process::Command::new("systemctl")
        .args(["--user", "is-enabled", UNIT_NAME])
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_default();
    Ok(format!(
        "{UNIT_NAME}: {} · {}",
        if active_text.is_empty() {
            "inactive"
        } else {
            &active_text
        },
        if enabled.is_empty() {
            "disabled"
        } else {
            &enabled
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct FakeRunner {
        calls: RefCell<Vec<String>>,
        fail: bool,
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, program: &str, args: &[&str]) -> Result<String> {
            self.calls
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            if self.fail {
                Err(Error::Command("boom".into()))
            } else {
                Ok(String::new())
            }
        }
    }

    fn options() -> UnitOptions {
        UnitOptions {
            executable: PathBuf::from("/usr/local/bin/rtop"),
            bind: "127.0.0.1:8642".into(),
            config: Some(PathBuf::from("/home/alice/.config/rtop/rtop.toml")),
        }
    }

    #[test]
    fn unit_file_has_required_directives() {
        let unit = unit_contents(&options());
        assert!(unit.contains("ExecStart=/usr/local/bin/rtop daemon --bind 127.0.0.1:8642"));
        assert!(unit.contains("Environment=RTOP_CONFIG=/home/alice/.config/rtop/rtop.toml"));
        assert!(unit.contains("WantedBy=default.target"));
        assert!(unit.contains("Restart=on-failure"));
        assert!(!unit.contains("{executable}"));
    }

    #[test]
    fn unit_file_quotes_paths_with_spaces_and_percent() {
        let options = UnitOptions {
            executable: PathBuf::from("/opt/my tools/rtop 100%"),
            bind: "0.0.0.0:9000".into(),
            config: None,
        };
        let unit = unit_contents(&options);
        assert!(unit.contains("ExecStart=\"/opt/my tools/rtop 100%%\" daemon --bind 0.0.0.0:9000"));
    }

    #[test]
    fn install_and_uninstall_sequence() {
        let dir = std::env::temp_dir().join(format!("rtop-service-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("rtop-daemon.service");
        let runner = FakeRunner::default();
        install_at(&path, &options(), &runner).unwrap();
        assert!(path.exists());
        let calls = runner.calls.borrow().clone();
        assert_eq!(calls[0], "systemctl --user daemon-reload");
        assert_eq!(
            calls[1],
            "systemctl --user enable --now rtop-daemon.service"
        );

        let runner = FakeRunner::default();
        uninstall_at(&path, &runner).unwrap();
        assert!(!path.exists());
        let calls = runner.calls.borrow().clone();
        assert_eq!(
            calls[0],
            "systemctl --user disable --now rtop-daemon.service"
        );
        assert_eq!(calls.last().unwrap(), "systemctl --user daemon-reload");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_reports_runner_failures() {
        let dir = std::env::temp_dir().join(format!("rtop-service-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("rtop-daemon.service");
        let runner = FakeRunner {
            fail: true,
            ..Default::default()
        };
        assert!(install_at(&path, &options(), &runner).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unit_path_is_under_config_dir() {
        let path = user_unit_path();
        assert!(path.to_string_lossy().contains("systemd"));
        assert_eq!(path.file_name().unwrap(), UNIT_NAME);
    }
}
