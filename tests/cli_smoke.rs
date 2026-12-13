//! End-to-end smoke tests for the compiled binary.

use std::process::Command;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_rtop")
}

#[test]
fn info_json_is_valid() {
    let output = Command::new(binary())
        .args(["info", "--format", "json", "--no-services"])
        .env("RTOP_CONFIG", "/nonexistent/rtop.toml")
        .output()
        .expect("run rtop");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("valid JSON");
    assert_eq!(value["schema_version"], 1);
    assert!(value["cpu"]["logical_cores"].as_u64().unwrap_or(0) >= 1);
    assert!(value["memory"]["total_bytes"].as_u64().unwrap_or(0) > 0);
    assert!(
        value["processes"]
            .as_array()
            .is_some_and(|list| !list.is_empty())
    );
}

#[test]
fn help_and_language_switch_are_bilingual() {
    let output = Command::new(binary())
        .arg("--help")
        .output()
        .expect("run help");
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("界面语言") && help.contains("UI language"));
    assert!(help.contains("启动 TUI") && help.contains("start the TUI"));

    let output = Command::new(binary())
        .args(["info", "--lang", "en", "--no-services"])
        .env("RTOP_CONFIG", "/nonexistent/rtop.toml")
        .output()
        .expect("run English report");
    assert!(output.status.success());
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(report.contains("System snapshot"));
    assert!(report.contains("CPU"));
}
