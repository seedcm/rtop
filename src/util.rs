//! Formatting, sorting and text helpers shared by every front-end.

use serde::{Deserialize, Serialize};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::i18n::Lang;
use crate::model::{ProcessInfo, ServiceInfo};

/// Percentage of \`part\` in \`total\`, clamped to \`0..=100\`, never NaN.
pub fn percent_of(part: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    let value = part as f64 / total as f64 * 100.0;
    (value as f32).clamp(0.0, 100.0)
}

/// Clamp a percentage-like float.
pub fn clamp_percent(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Make a float safe for JSON (serde_json rejects NaN/infinity).
pub fn finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

/// Human readable binary size: \`512 B\`, \`1.50 KiB\`, \`15.6 GiB\`.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

/// Human readable transfer rate: \`1.50 MiB/s\`.
pub fn human_rate(bytes_per_second: f64) -> String {
    if !bytes_per_second.is_finite() || bytes_per_second <= 0.0 {
        return "0 B/s".to_string();
    }
    format!("{}/s", human_bytes(bytes_per_second.round() as u64))
}

/// Compact duration in the requested language: \`2天3小时\` / \`2d 3h\`.
pub fn human_duration(seconds: u64, lang: Lang) -> String {
    if seconds == 0 {
        return match lang {
            Lang::Zh => "0秒".to_string(),
            Lang::En => "0s".to_string(),
        };
    }
    let days = seconds / 86_400;
    let hours = seconds % 86_400 / 3_600;
    let minutes = seconds % 3_600 / 60;
    let secs = seconds % 60;
    let mut parts: Vec<String> = Vec::new();
    match lang {
        Lang::Zh => {
            if days > 0 {
                parts.push(format!("{days}天"));
            }
            if hours > 0 {
                parts.push(format!("{hours}小时"));
            }
            if minutes > 0 {
                parts.push(format!("{minutes}分"));
            }
            if secs > 0 || parts.is_empty() {
                parts.push(format!("{secs}秒"));
            }
            parts.truncate(2);
            parts.join("")
        }
        Lang::En => {
            if days > 0 {
                parts.push(format!("{days}d"));
            }
            if hours > 0 {
                parts.push(format!("{hours}h"));
            }
            if minutes > 0 {
                parts.push(format!("{minutes}m"));
            }
            if secs > 0 || parts.is_empty() {
                parts.push(format!("{secs}s"));
            }
            parts.truncate(2);
            parts.join(" ")
        }
    }
}

/// \`top\`-style CPU time: \`12:34\` below one hour, \`1:02:03\` above.
pub fn process_time(seconds: u64) -> String {
    if seconds >= 3_600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3_600,
            seconds % 3_600 / 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

/// Percentage with one decimal, e.g. \`42.0%\`.
pub fn format_percent(value: f32) -> String {
    format!("{:.1}%", clamp_percent(value))
}

/// Short block bar used in plain-text output and simple gauges.
pub fn block_bar(percent: f32, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let percent = clamp_percent(percent) / 100.0;
    let filled = ((percent * width as f32).round() as usize).min(width);
    let mut out = String::with_capacity(width * 3);
    for _ in 0..filled {
        out.push('█');
    }
    for _ in filled..width {
        out.push('░');
    }
    out
}

/// Truncate to a terminal display width, appending \`…\` when shortened.
pub fn truncate_width(text: impl AsRef<str>, max_width: usize) -> String {
    let text = text.as_ref();
    if max_width == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(text) <= max_width {
        return text.to_string();
    }
    let budget = max_width.saturating_sub(1);
    let mut out = String::new();
    let mut width = 0usize;
    for ch in text.chars() {
        let char_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + char_width > budget {
            break;
        }
        out.push(ch);
        width += char_width;
    }
    out.push('…');
    out
}

/// Pad with spaces (or truncate) to exactly \`width\` display columns.
pub fn fit_width(text: &str, width: usize) -> String {
    let truncated = truncate_width(text, width);
    let used = UnicodeWidthStr::width(truncated.as_str());
    let mut out = truncated;
    if used < width {
        out.push_str(&" ".repeat(width - used));
    }
    out
}

fn is_sensitive_arg(key: &str) -> bool {
    let key = key.trim_start_matches('-').to_ascii_lowercase();
    [
        "token",
        "password",
        "passwd",
        "secret",
        "credential",
        "api_key",
        "apikey",
    ]
    .iter()
    .any(|needle| key.contains(needle))
}

fn redact_url_credentials(value: &str) -> String {
    let Some(scheme) = value.find("://") else {
        return value.to_string();
    };
    let after = &value[scheme + 3..];
    let Some(at) = after.find('@') else {
        return value.to_string();
    };
    let authority = &after[..at];
    if !authority.contains(':') {
        return value.to_string();
    }
    let Some(colon) = authority.rfind(':') else {
        return value.to_string();
    };
    format!(
        "{}{}:***{}",
        &value[..scheme + 3],
        &authority[..colon],
        &after[at..]
    )
}

/// Redact secrets embedded in a flat command line, including shell wrappers.
pub fn redact_command_line(line: &str) -> String {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if !tokens.iter().any(|token| {
        token.starts_with('-') && is_sensitive_arg(token)
            || token
                .split_once('=')
                .is_some_and(|(key, _)| is_sensitive_arg(key))
            || redact_url_credentials(token) != *token
    }) {
        return line.to_string();
    }
    let mut out = Vec::with_capacity(tokens.len());
    let mut redact_next = false;
    for token in tokens {
        if redact_next {
            out.push("***".to_string());
            redact_next = false;
            continue;
        }
        if let Some((key, _)) = token.split_once('=')
            && is_sensitive_arg(key)
        {
            out.push(format!("{key}=***"));
            continue;
        }
        if token.starts_with('-') && is_sensitive_arg(token) {
            out.push(token.to_string());
            redact_next = true;
            continue;
        }
        out.push(redact_url_credentials(token));
    }
    out.join(" ")
}

/// Redact obvious credentials from a process command line before it is shown,
/// exported, stored in snapshots or served by the API.
pub fn redact_command_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut redact_next = false;
    for arg in args {
        if redact_next {
            out.push("***".to_string());
            redact_next = false;
            continue;
        }
        if let Some((key, _)) = arg.split_once('=')
            && is_sensitive_arg(key)
        {
            out.push(format!("{key}=***"));
            continue;
        }
        if arg.starts_with('-') && is_sensitive_arg(arg) {
            out.push(arg.clone());
            redact_next = true;
            continue;
        }
        out.push(redact_url_credentials(arg));
    }
    out
}

/// Quote a CSV field only when needed (RFC 4180).
pub fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// Escape a Markdown table cell.
pub fn md_cell(text: &str) -> String {
    text.replace('|', "\\|").replace(['\n', '\r'], " ")
}

/// Process fields available for sorting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum ProcessSort {
    #[default]
    Cpu,
    Mem,
    Pid,
    Name,
    User,
    Start,
}

impl ProcessSort {
    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (ProcessSort::Cpu, _) => "CPU",
            (ProcessSort::Mem, Lang::Zh) => "内存",
            (ProcessSort::Mem, Lang::En) => "Memory",
            (ProcessSort::Pid, _) => "PID",
            (ProcessSort::Name, Lang::Zh) => "名称",
            (ProcessSort::Name, Lang::En) => "Name",
            (ProcessSort::User, Lang::Zh) => "用户",
            (ProcessSort::User, Lang::En) => "User",
            (ProcessSort::Start, Lang::Zh) => "启动时间",
            (ProcessSort::Start, Lang::En) => "Start",
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_lowercase().as_str() {
            "cpu" | "c" => Some(Self::Cpu),
            "mem" | "memory" | "m" | "rss" => Some(Self::Mem),
            "pid" | "p" => Some(Self::Pid),
            "name" | "n" | "command" | "cmd" => Some(Self::Name),
            "user" | "u" | "owner" => Some(Self::User),
            "start" | "time" | "start_time" => Some(Self::Start),
            _ => None,
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Cpu => Self::Mem,
            Self::Mem => Self::Pid,
            Self::Pid => Self::Name,
            Self::Name => Self::User,
            Self::User => Self::Start,
            Self::Start => Self::Cpu,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Mem => "mem",
            Self::Pid => "pid",
            Self::Name => "name",
            Self::User => "user",
            Self::Start => "start",
        }
    }
}

/// Sort processes in place. Ties fall back to pid for a stable order.
pub fn sort_processes(processes: &mut [ProcessInfo], key: ProcessSort, descending: bool) {
    processes.sort_by(|a, b| {
        let ordering = match key {
            ProcessSort::Cpu => finite(a.cpu_percent)
                .partial_cmp(&finite(b.cpu_percent))
                .unwrap_or(std::cmp::Ordering::Equal),
            ProcessSort::Mem => a.memory_bytes.cmp(&b.memory_bytes),
            ProcessSort::Pid => a.pid.cmp(&b.pid),
            ProcessSort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            ProcessSort::User => a
                .user
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b.user.as_deref().unwrap_or("").to_lowercase()),
            ProcessSort::Start => a.start_time.cmp(&b.start_time),
        };
        ordering.then_with(|| a.pid.cmp(&b.pid))
    });
    if descending {
        processes.reverse();
    }
}

/// Sort services by severity, then name.
pub fn sort_services(services: &mut [ServiceInfo]) {
    services.sort_by(|a, b| {
        let rank = |service: &ServiceInfo| match service.active_state.as_str() {
            "failed" => 0,
            "active" => 1,
            "activating" | "reloading" => 2,
            _ => 3,
        };
        rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(&b.name))
    });
}

/// Collapse whitespace and shorten a command line for table cells.
pub fn command_summary(cmd: &str, width: usize) -> String {
    truncate_width(
        cmd.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str(),
        width,
    )
}

/// Fixed-width numeric helper used by the TUI.
pub fn signed(value: i32) -> String {
    if value > 0 {
        format!("+{value}")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProcessInfo;

    #[test]
    fn human_bytes_boundaries() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1024), "1.00 KiB");
        assert_eq!(human_bytes(1536), "1.50 KiB");
        assert_eq!(human_bytes(1024 * 1024), "1.00 MiB");
        assert_eq!(
            human_bytes(15 * 1024 * 1024 * 1024 + 400 * 1024 * 1024),
            "15.4 GiB"
        );
        assert!(human_bytes(u64::MAX).ends_with("PiB"));
    }

    #[test]
    fn rates_and_percentages() {
        assert_eq!(human_rate(0.0), "0 B/s");
        assert_eq!(human_rate(-5.0), "0 B/s");
        assert_eq!(human_rate(f64::NAN), "0 B/s");
        assert_eq!(human_rate(2048.0), "2.00 KiB/s");
        assert_eq!(format_percent(12.345), "12.3%");
        assert_eq!(format_percent(-1.0), "0.0%");
        assert_eq!(format_percent(f32::NAN), "0.0%");
        assert_eq!(percent_of(1, 0), 0.0);
    }

    #[test]
    fn durations_are_compact_in_both_languages() {
        assert_eq!(human_duration(0, Lang::Zh), "0秒");
        assert_eq!(human_duration(42, Lang::Zh), "42秒");
        assert_eq!(human_duration(62, Lang::Zh), "1分2秒");
        assert_eq!(human_duration(3661, Lang::Zh), "1小时1分");
        assert_eq!(human_duration(90_061, Lang::Zh), "1天1小时");
        assert_eq!(human_duration(0, Lang::En), "0s");
        assert_eq!(human_duration(62, Lang::En), "1m 2s");
        assert_eq!(human_duration(3661, Lang::En), "1h 1m");
        assert_eq!(human_duration(90_061, Lang::En), "1d 1h");
        assert_eq!(process_time(59), "0:59");
        assert_eq!(process_time(3_661), "1:01:01");
        assert_eq!(signed(5), "+5");
        assert_eq!(signed(0), "0");
    }

    #[test]
    fn block_bars_are_exact_width() {
        assert_eq!(block_bar(0.0, 5), "░░░░░");
        assert_eq!(block_bar(100.0, 5), "█████");
        assert_eq!(block_bar(50.0, 10), "█████░░░░░");
        assert_eq!(UnicodeWidthStr::width(block_bar(33.0, 7).as_str()), 7);
    }

    #[test]
    fn width_helpers_respect_cjk() {
        assert_eq!(truncate_width("hello", 10), "hello");
        assert_eq!(truncate_width("hello world", 8), "hello w…");
        assert_eq!(truncate_width("你好世界", 5), "你好…");
        assert_eq!(fit_width("你好", 5), "你好 ");
        assert_eq!(UnicodeWidthStr::width(fit_width("hello", 3).as_str()), 3);
        assert_eq!(truncate_width("anything", 0), "");
        assert_eq!(truncate_width("abc", 1), "…");
    }

    #[test]
    fn sensitive_command_arguments_are_redacted() {
        let args = vec![
            "rtop".to_string(),
            "daemon".to_string(),
            "--token".to_string(),
            "secret".to_string(),
            "--api-token=abc".to_string(),
            "PASSWORD=hunter2".to_string(),
            "https://user:pass@example.com/x".to_string(),
        ];
        let redacted = redact_command_args(&args).join(" ");
        assert!(redacted.contains("--token ***"));
        assert!(redacted.contains("--api-token=***"));
        assert!(redacted.contains("PASSWORD=***"));
        assert!(redacted.contains("https://user:***@example.com/x"));
        assert!(!redacted.contains("secret"));
        assert!(!redacted.contains("hunter2"));
        assert!(!redacted.contains("pass@"));
        let line = redact_command_line("bash -c python3 app --token embedded & P=$!");
        assert!(line.contains("--token ***"));
        assert!(!line.contains("embedded"));
        assert!(redact_command_line("bash -c echo ok") == "bash -c echo ok");
    }

    #[test]
    fn csv_and_markdown_escaping() {
        assert_eq!(csv_escape("simple"), "simple");
        assert_eq!(csv_escape("a,b"), "\"a,b\"");
        assert_eq!(csv_escape("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_escape("line\nbreak"), "\"line\nbreak\"");
        assert_eq!(md_cell("a|b"), "a\\|b");
    }

    #[test]
    fn process_sorting_is_stable_and_reversible() {
        let make = |pid, name: &str, cpu, mem| ProcessInfo {
            pid,
            name: name.into(),
            cpu_percent: cpu,
            memory_bytes: mem,
            user: Some("root".into()),
            ..Default::default()
        };
        let mut list = vec![
            make(1, "b", 5.0, 10),
            make(2, "a", 50.0, 5),
            make(3, "c", f32::NAN, 50),
        ];
        sort_processes(&mut list, ProcessSort::Cpu, true);
        assert_eq!(
            list.iter().map(|p| p.pid).collect::<Vec<_>>(),
            vec![2, 1, 3]
        );
        sort_processes(&mut list, ProcessSort::Mem, true);
        assert_eq!(
            list.iter().map(|p| p.pid).collect::<Vec<_>>(),
            vec![3, 1, 2]
        );
        sort_processes(&mut list, ProcessSort::Name, false);
        assert_eq!(
            list.iter().map(|p| p.pid).collect::<Vec<_>>(),
            vec![2, 1, 3]
        );
    }

    #[test]
    fn sort_keys_parse_and_cycle() {
        assert_eq!(ProcessSort::parse("CPU"), Some(ProcessSort::Cpu));
        assert_eq!(ProcessSort::parse("rss"), Some(ProcessSort::Mem));
        assert_eq!(ProcessSort::parse("bogus"), None);
        assert_eq!(ProcessSort::Cpu.cycle(), ProcessSort::Mem);
        assert_eq!(ProcessSort::Start.cycle(), ProcessSort::Cpu);
        assert_eq!(ProcessSort::Mem.label(Lang::En), "Memory");
    }

    #[test]
    fn command_summary_collapses_whitespace() {
        assert_eq!(command_summary("  a   b  ", 20), "a b");
        assert_eq!(command_summary("abcdef", 4), "abc…");
    }
}
