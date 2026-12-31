//! rtop — a human-friendly system information viewer, monitor and modifier.
//!
//! Layers:
//! * [`model`] — plain data shared by the TUI, CLI and HTTP API.
//! * [`collect`] — platform collectors producing a [`model::Snapshot`].
//! * [`focus`] — best-effort focused-window detection (Hyprland/X11).
//! * [`actions`] — explicit, auditable mutations.
//! * [`app`]/[`ui`] — the ratatui TUI and its guided command interface.
//! * [`api`] — dependency-free HTTP/JSON server and bilingual web dashboard.
//! * [`export`]/[`report`] — snapshots as JSON/CSV/Markdown/text.

pub mod actions;
pub mod activity;
pub mod api;
pub mod app;
pub mod apps;
pub mod cli;
pub mod collect;
pub mod commands;
pub mod config;
pub mod daemon;
pub mod desktop;
pub mod diskops;
pub mod error;
pub mod export;
pub mod filemon;
pub mod fileops;
pub mod files;
pub mod focus;
pub mod hypr;
pub mod i18n;
pub mod instances;
pub mod memory;
pub mod memory_view;
pub mod model;
pub mod netactivity;
pub mod netdiag;
pub mod netops;
#[cfg(target_os = "linux")]
pub mod nm_dbus;
pub mod nvml;
pub mod partops;
pub mod privilege;
pub mod records;
pub mod report;
pub mod service;
pub mod systemd;
pub mod timefmt;
pub mod tui;
pub mod ui;
pub mod util;
pub mod watch;

/// Crate version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Program name.
pub const APP_NAME: &str = "rtop";
