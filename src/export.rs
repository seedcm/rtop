//! Export a snapshot as JSON, CSV, Markdown or plain text.

use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::i18n::{Lang, tr};
use crate::model::Snapshot;
use crate::report::{self, ReportOptions};
use crate::timefmt;
use crate::util;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Json,
    Csv,
    Markdown,
    Text,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 4] = [
        ExportFormat::Json,
        ExportFormat::Markdown,
        ExportFormat::Text,
        ExportFormat::Csv,
    ];

    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_lowercase().as_str() {
            "json" | "js" => Some(ExportFormat::Json),
            "csv" => Some(ExportFormat::Csv),
            "md" | "markdown" => Some(ExportFormat::Markdown),
            "text" | "txt" | "report" => Some(ExportFormat::Text),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Json => "json",
            ExportFormat::Csv => "csv",
            ExportFormat::Markdown => "md",
            ExportFormat::Text => "txt",
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (ExportFormat::Json, _) => "JSON",
            (ExportFormat::Csv, Lang::Zh) => "CSV（进程表）",
            (ExportFormat::Csv, Lang::En) => "CSV (process table)",
            (ExportFormat::Markdown, Lang::Zh) => "Markdown 报告",
            (ExportFormat::Markdown, Lang::En) => "Markdown report",
            (ExportFormat::Text, Lang::Zh) => "纯文本报告",
            (ExportFormat::Text, Lang::En) => "Text report",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            ExportFormat::Json => "application/json; charset=utf-8",
            ExportFormat::Csv => "text/csv; charset=utf-8",
            ExportFormat::Markdown => "text/markdown; charset=utf-8",
            ExportFormat::Text => "text/plain; charset=utf-8",
        }
    }
}

/// Render a snapshot into the requested format.
pub fn render(snapshot: &Snapshot, format: ExportFormat, lang: Lang) -> Result<String> {
    let options = ReportOptions {
        lang,
        ..Default::default()
    };
    Ok(match format {
        ExportFormat::Json => serde_json::to_string_pretty(snapshot)?,
        ExportFormat::Csv => render_csv(snapshot),
        ExportFormat::Markdown => report::render_markdown(snapshot, &options),
        ExportFormat::Text => report::render_text(snapshot, &options),
    })
}

/// Process table as RFC 4180 CSV (English headers stay machine friendly).
pub fn render_csv(snapshot: &Snapshot) -> String {
    let mut out = String::from(
        "pid,ppid,name,user,status,cpu_percent,memory_bytes,virtual_memory_bytes,start_time,run_time_secs,nice,threads,disk_read_bytes,disk_write_bytes,cmd\n",
    );
    for process in &snapshot.processes {
        let fields = [
            process.pid.to_string(),
            process
                .parent_pid
                .map(|pid| pid.to_string())
                .unwrap_or_default(),
            process.name.clone(),
            process.user.clone().unwrap_or_default(),
            process.status.clone(),
            format!("{:.1}", util::finite(process.cpu_percent)),
            process.memory_bytes.to_string(),
            process.virtual_memory_bytes.to_string(),
            process.start_time.to_string(),
            process.run_time_secs.to_string(),
            process
                .nice
                .map(|nice| nice.to_string())
                .unwrap_or_default(),
            process
                .threads
                .map(|threads| threads.to_string())
                .unwrap_or_default(),
            process.disk_read_bytes.to_string(),
            process.disk_write_bytes.to_string(),
            process.command_line().to_string(),
        ];
        out.push_str(
            &fields
                .iter()
                .map(|field| util::csv_escape(field))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out
}

/// Default export name with a local timestamp.
pub fn default_filename(format: ExportFormat) -> String {
    let stamp = timefmt::format_ts(timefmt::now()).replace([' ', ':'], "-");
    format!("rtop-{stamp}.{}", format.extension())
}

/// Write an export. Directories get a generated file name; parents are created.
pub fn export_to(
    snapshot: &Snapshot,
    format: ExportFormat,
    path: &Path,
    lang: Lang,
) -> Result<PathBuf> {
    let target = if path.is_dir() {
        path.join(default_filename(format))
    } else if path.as_os_str().is_empty() {
        PathBuf::from(default_filename(format))
    } else {
        path.to_path_buf()
    };
    if let Some(parent) = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let contents = render(snapshot, format, lang)?;
    std::fs::write(&target, contents)?;
    Ok(target)
}

/// Export into a directory with a generated name.
pub fn export_named(
    snapshot: &Snapshot,
    format: ExportFormat,
    directory: &Path,
    lang: Lang,
) -> Result<PathBuf> {
    export_to(
        snapshot,
        format,
        &directory.join(default_filename(format)),
        lang,
    )
}

/// Human message describing a successful export.
pub fn export_message(path: &Path, lang: Lang) -> String {
    format!("{}: {}", tr(lang, "已导出", "Exported"), path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProcessInfo, Snapshot};

    fn fixture() -> Snapshot {
        let mut snapshot = Snapshot::new();
        snapshot.host.hostname = "testhost".into();
        snapshot.host.os_name = "Linux".into();
        snapshot.cpu.model = "Test CPU".into();
        snapshot.cpu.logical_cores = 4;
        snapshot.memory.total_bytes = 16 * 1024 * 1024 * 1024;
        snapshot.memory.used_bytes = 4 * 1024 * 1024 * 1024;
        snapshot.processes.push(ProcessInfo {
            pid: 42,
            name: "weird,name".into(),
            user: Some("alice".into()),
            cmd: "weird,\"name\" --flag".into(),
            cpu_percent: 1.5,
            memory_bytes: 1234,
            ..Default::default()
        });
        snapshot
    }

    #[test]
    fn formats_parse() {
        assert_eq!(ExportFormat::parse("JSON"), Some(ExportFormat::Json));
        assert_eq!(ExportFormat::parse("md"), Some(ExportFormat::Markdown));
        assert_eq!(ExportFormat::parse("txt"), Some(ExportFormat::Text));
        assert_eq!(ExportFormat::parse("pdf"), None);
        assert_eq!(ExportFormat::Csv.label(Lang::En), "CSV (process table)");
    }

    #[test]
    fn json_export_roundtrips() {
        let json = render(&fixture(), ExportFormat::Json, Lang::Zh).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["host"]["hostname"], "testhost");
        assert_eq!(parsed["processes"][0]["pid"], 42);
    }

    #[test]
    fn csv_is_escaped_and_complete() {
        let csv = render_csv(&fixture());
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("pid,ppid,name"));
        assert!(lines[1].contains("\"weird,name\""));
        assert!(lines[1].contains("\"weird,\"\"name\"\" --flag\""));
    }

    #[test]
    fn filename_and_file_export() {
        let name = default_filename(ExportFormat::Json);
        assert!(name.starts_with("rtop-"));
        assert!(name.ends_with(".json"));
        let dir = std::env::temp_dir().join(format!("rtop-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target = export_to(&fixture(), ExportFormat::Markdown, &dir, Lang::En).unwrap();
        assert!(target.exists());
        let text = std::fs::read_to_string(&target).unwrap();
        assert!(text.contains("rtop"));
        assert!(text.contains("testhost"));
        assert!(text.contains("system snapshot"));
        let again = export_to(&fixture(), ExportFormat::Json, &target, Lang::Zh).unwrap();
        assert_eq!(again, target);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
