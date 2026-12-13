//! Background sampler + HTTP API daemon.
//!
//! A sampler thread refreshes the shared snapshot; every API connection reads
//! the latest copy. Actions ask the sampler for an immediate refresh.

use std::net::{SocketAddr, TcpListener};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::api::{self, ApiState};
use crate::collect::{CollectOptions, Collector};
use crate::config::Config;
use crate::error::{Error, Result};
use crate::i18n::tr;

/// Run the daemon until the process is stopped.
pub fn run(config: Config, bind: Option<String>, token: Option<String>, open: bool) -> Result<()> {
    let bind = bind.unwrap_or_else(|| config.api_bind.clone());
    let listener = TcpListener::bind(&bind)
        .map_err(|error| Error::Command(format!("cannot bind {bind}: {error}")))?;
    let address = listener.local_addr()?;

    let mut token = token.or_else(|| config.api_token.clone());
    let generated = token.is_none() && !address.ip().is_loopback();
    if generated {
        token = Some(api::generate_token());
    }

    let mut collector = Collector::new()?;
    collector.warm_up();
    let options = CollectOptions::from_config(&config);
    let snapshot = collector.collect(&options);
    let shared = Arc::new(RwLock::new(Arc::new(snapshot)));
    let refresh = Arc::new(AtomicBool::new(false));
    let shutdown = Arc::new(AtomicBool::new(false));

    let state = Arc::new(ApiState::with_shared(
        shared.clone(),
        token.clone(),
        config.lang(),
        refresh.clone(),
        address.to_string(),
    ));

    let sampler_shared = shared.clone();
    let sampler_refresh = refresh.clone();
    let sampler_shutdown = shutdown.clone();
    let sampler_options = options.clone();
    let interval = Duration::from_millis(config.refresh_ms);
    thread::spawn(move || {
        let mut collector = collector;
        let mut last = Instant::now();
        while !sampler_shutdown.load(Ordering::Relaxed) {
            let forced = sampler_refresh.swap(false, Ordering::Relaxed);
            if forced || last.elapsed() >= interval {
                let snapshot = collector.collect(&sampler_options);
                if let Ok(mut guard) = sampler_shared.write() {
                    *guard = Arc::new(snapshot);
                }
                last = Instant::now();
            }
            thread::sleep(Duration::from_millis(100));
        }
    });

    let url = dashboard_url(address);
    eprintln!(
        "{} {}",
        tr(
            config.lang(),
            "rtop 守护进程已启动:",
            "rtop daemon listening on:"
        ),
        url
    );
    eprintln!(
        "{} {}",
        tr(config.lang(), "API:", "API:"),
        format!("{url}api/v1/snapshot")
    );
    if let Some(token) = &token {
        if generated {
            eprintln!(
                "{} {token}",
                tr(
                    config.lang(),
                    "已为远程访问生成令牌，请在网页面板中填入:",
                    "Generated a token for remote access (enter it in the dashboard):"
                )
            );
        } else {
            eprintln!(
                "{}",
                tr(
                    config.lang(),
                    "已启用 Bearer 令牌认证（见配置文件）",
                    "Bearer token authentication is enabled (see the config file)"
                )
            );
        }
    } else {
        eprintln!(
            "{}",
            tr(
                config.lang(),
                "未启用令牌；仅监听回环地址时建议保持此状态",
                "No token configured; keep this only when bound to loopback"
            )
        );
    }
    eprintln!(
        "{}",
        tr(config.lang(), "按 Ctrl+C 停止", "Press Ctrl+C to stop")
    );

    if open {
        open_browser(&url);
    }

    api::serve(listener, state, shutdown);
    Ok(())
}

/// Public URL for the dashboard, replacing wildcard binds with loopback.
pub fn dashboard_url(address: SocketAddr) -> String {
    if address.ip().is_unspecified() {
        format!("http://127.0.0.1:{}/", address.port())
    } else {
        format!("http://{address}/")
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };

    match command.spawn() {
        Ok(_) => eprintln!("Opening {url}"),
        Err(error) => eprintln!("Could not open a browser: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_url_uses_loopback_for_wildcards() {
        assert_eq!(
            dashboard_url("0.0.0.0:8642".parse().unwrap()),
            "http://127.0.0.1:8642/"
        );
        assert_eq!(
            dashboard_url("127.0.0.1:8642".parse().unwrap()),
            "http://127.0.0.1:8642/"
        );
        assert_eq!(
            dashboard_url("[::]:8642".parse().unwrap()),
            "http://127.0.0.1:8642/"
        );
    }
}
