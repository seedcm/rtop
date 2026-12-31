//! Data model shared by collectors, TUI, CLI and HTTP API.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::i18n::Lang;
use crate::{timefmt, util};

/// Bumped when the JSON layout changes incompatibly.
pub const SCHEMA_VERSION: u32 = 1;

/// TUI sections, also used by \`--section\` and the command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Overview,
    Processes,
    Disks,
    Network,
    Sensors,
    Services,
    Hardware,
}

impl Section {
    pub const ALL: [Section; 7] = [
        Section::Overview,
        Section::Processes,
        Section::Disks,
        Section::Network,
        Section::Sensors,
        Section::Services,
        Section::Hardware,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Section::Overview => "overview",
            Section::Processes => "processes",
            Section::Disks => "disks",
            Section::Network => "network",
            Section::Sensors => "sensors",
            Section::Services => "services",
            Section::Hardware => "hardware",
        }
    }

    pub fn title(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Section::Overview, Lang::Zh) => "概览",
            (Section::Overview, Lang::En) => "Overview",
            (Section::Processes, Lang::Zh) => "进程",
            (Section::Processes, Lang::En) => "Processes",
            (Section::Disks, Lang::Zh) => "磁盘",
            (Section::Disks, Lang::En) => "Disks",
            (Section::Network, Lang::Zh) => "网络",
            (Section::Network, Lang::En) => "Network",
            (Section::Sensors, Lang::Zh) => "传感器",
            (Section::Sensors, Lang::En) => "Sensors",
            (Section::Services, Lang::Zh) => "服务",
            (Section::Services, Lang::En) => "Services",
            (Section::Hardware, Lang::Zh) => "硬件",
            (Section::Hardware, Lang::En) => "Hardware",
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim().to_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|section| {
                section.as_str() == input
                    || section.title(Lang::Zh).to_lowercase() == input
                    || section.title(Lang::En).to_lowercase() == input
            })
            .or_else(|| {
                input
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(Self::from_index)
            })
    }

    pub fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len()).unwrap_or(Self::Overview)
    }

    pub fn previous(self) -> Self {
        Self::from_index((self.index() + Self::ALL.len() - 1) % Self::ALL.len())
            .unwrap_or(Self::Overview)
    }
}

/// A complete point-in-time view of the machine.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub schema_version: u32,
    /// Unix seconds when collection finished.
    pub generated_at: i64,
    /// \`linux\`, \`macos\` or \`windows\`.
    pub platform: String,
    pub uptime_secs: u64,
    pub host: HostInfo,
    pub cpu: CpuInfo,
    pub memory: MemoryInfo,
    pub load: LoadInfo,
    pub disks: Vec<DiskInfo>,
    pub networks: Vec<NetInfo>,
    #[serde(default)]
    pub network_usage: Vec<NetworkUsage>,
    pub sensors: Vec<Sensor>,
    pub processes: Vec<ProcessInfo>,
    pub services: Vec<ServiceInfo>,
    pub hardware: HardwareInfo,
    pub focus: Option<FocusInfo>,
    /// Best-effort PID -> visible application/window mapping.
    #[serde(default)]
    pub windows: HashMap<u32, WindowInfo>,
    pub capabilities: Capabilities,
    pub warnings: Vec<String>,
}

impl Snapshot {
    pub fn new() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            generated_at: timefmt::now(),
            platform: std::env::consts::OS.to_string(),
            capabilities: Capabilities::detect(),
            ..Default::default()
        }
    }

    pub fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

    pub fn total_memory(&self) -> u64 {
        self.memory.total_bytes
    }

    pub fn effective_boot_time(&self) -> i64 {
        if self.host.boot_time > 0 {
            self.host.boot_time
        } else {
            (self.generated_at - self.uptime_secs as i64).max(0)
        }
    }

    pub fn top_processes(&self, limit: usize) -> Vec<&ProcessInfo> {
        // Kernel threads have no RSS and usually idle at 0% CPU; they are
        // available in the process list but add noise to the overview.
        let mut list: Vec<&ProcessInfo> = self
            .processes
            .iter()
            .filter(|process| process.memory_bytes > 0 || process.cpu_percent > 0.0)
            .collect();
        list.sort_by(|a, b| {
            b.cpu_percent
                .partial_cmp(&a.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.memory_bytes.cmp(&a.memory_bytes))
        });
        list.truncate(limit);
        list
    }

    pub fn process(&self, pid: u32) -> Option<&ProcessInfo> {
        self.processes.iter().find(|p| p.pid == pid)
    }

    pub fn thread_count(&self) -> usize {
        self.processes.iter().filter_map(|p| p.threads).sum()
    }

    pub fn process_cpu_total(&self) -> f32 {
        self.processes.iter().map(|p| p.cpu_percent).sum()
    }

    /// Focused window followed through the snapshot, if detection worked.
    pub fn focused_process(&self) -> Option<&ProcessInfo> {
        self.focus
            .as_ref()
            .and_then(|focus| focus.pid)
            .and_then(|pid| self.process(pid))
    }
}

/// Static facts about the host.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HostInfo {
    pub hostname: String,
    pub os_name: String,
    pub os_version: String,
    pub kernel: String,
    pub arch: String,
    pub user: String,
    pub shell: String,
    pub desktop: String,
    pub distribution: String,
    pub timezone: String,
    pub boot_time: i64,
}

/// CPU topology and utilisation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CpuInfo {
    pub model: String,
    pub vendor: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub usage_percent: f32,
    pub frequency_mhz: u64,
    pub min_frequency_mhz: Option<u64>,
    pub max_frequency_mhz: Option<u64>,
    pub governor: Option<String>,
    pub temperature_c: Option<f32>,
    pub per_core: Vec<CoreInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreInfo {
    pub id: usize,
    pub usage_percent: f32,
    pub frequency_mhz: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryInfo {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub free_bytes: u64,
    pub cached_bytes: Option<u64>,
    pub buffers_bytes: Option<u64>,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub swap_free_bytes: u64,
}

impl MemoryInfo {
    pub fn used_percent(&self) -> f32 {
        util::percent_of(self.used_bytes, self.total_bytes)
    }

    pub fn available_percent(&self) -> f32 {
        util::percent_of(self.available_bytes, self.total_bytes)
    }

    pub fn swap_used_percent(&self) -> f32 {
        util::percent_of(self.swap_used_bytes, self.swap_total_bytes)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoadInfo {
    pub one: f64,
    pub five: f64,
    pub fifteen: f64,
    pub runnable: usize,
    pub total_threads: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskInfo {
    pub name: String,
    pub mount_point: String,
    pub fs: String,
    pub kind: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub removable: bool,
    pub read_only: bool,
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
    pub read_ops_per_sec: f64,
    pub write_ops_per_sec: f64,
    pub temperature_c: Option<f64>,
}

impl DiskInfo {
    pub fn used_percent(&self) -> f32 {
        util::percent_of(self.used_bytes, self.total_bytes)
    }
}

/// One socket owned by a locked process, decoded from /proc/PID/net.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessConnection {
    pub protocol: String,
    pub local: String,
    pub remote: String,
    pub state: String,
    pub inode: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkUsage {
    pub pid: u32,
    pub process: String,
    pub protocol: String,
    pub local: String,
    pub local_port: u16,
    pub remote: String,
    pub remote_ip: String,
    pub remote_port: u16,
    pub state: String,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub send_rate: f64,
    pub recv_rate: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NetInfo {
    pub name: String,
    pub mac: String,
    pub addresses: Vec<String>,
    pub received_bytes: u64,
    pub transmitted_bytes: u64,
    pub received_per_sec: f64,
    pub transmitted_per_sec: f64,
    pub packets_received: u64,
    pub packets_transmitted: u64,
    pub errors_received: u64,
    pub errors_transmitted: u64,
    pub mtu: u64,
    pub speed_mbps: Option<u64>,
    pub state: String,
}

impl NetInfo {
    pub fn total_bytes(&self) -> u64 {
        self.received_bytes.saturating_add(self.transmitted_bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum SensorKind {
    Temperature,
    Fan,
    Voltage,
    Power,
    Current,
    Battery,
    #[default]
    Other,
}

impl SensorKind {
    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (SensorKind::Temperature, Lang::Zh) => "温度",
            (SensorKind::Temperature, Lang::En) => "Temperature",
            (SensorKind::Fan, Lang::Zh) => "风扇",
            (SensorKind::Fan, Lang::En) => "Fan",
            (SensorKind::Voltage, Lang::Zh) => "电压",
            (SensorKind::Voltage, Lang::En) => "Voltage",
            (SensorKind::Power, Lang::Zh) => "功率",
            (SensorKind::Power, Lang::En) => "Power",
            (SensorKind::Current, Lang::Zh) => "电流",
            (SensorKind::Current, Lang::En) => "Current",
            (SensorKind::Battery, Lang::Zh) => "电池",
            (SensorKind::Battery, Lang::En) => "Battery",
            (SensorKind::Other, Lang::Zh) => "其他",
            (SensorKind::Other, Lang::En) => "Other",
        }
    }

    pub fn default_unit(self) -> &'static str {
        match self {
            SensorKind::Temperature => "°C",
            SensorKind::Fan => "RPM",
            SensorKind::Voltage => "V",
            SensorKind::Power => "W",
            SensorKind::Current => "A",
            SensorKind::Battery => "%",
            SensorKind::Other => "",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sensor {
    pub id: String,
    pub label: String,
    pub kind: SensorKind,
    pub value: f64,
    pub unit: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub critical: Option<f64>,
    pub source: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    pub exe: Option<String>,
    pub cmd: String,
    pub user: Option<String>,
    pub status: String,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub virtual_memory_bytes: u64,
    pub start_time: i64,
    pub run_time_secs: u64,
    pub nice: Option<i32>,
    pub threads: Option<usize>,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
    pub cwd: Option<String>,
}

impl ProcessInfo {
    pub fn command_line(&self) -> &str {
        if !self.cmd.is_empty() {
            &self.cmd
        } else if let Some(exe) = &self.exe {
            exe
        } else {
            &self.name
        }
    }

    pub fn mem_percent(&self, total: u64) -> f32 {
        util::percent_of(self.memory_bytes, total)
    }

    pub fn matches(&self, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        let needle = needle.to_lowercase();
        self.name.to_lowercase().contains(&needle)
            || self.pid.to_string().contains(&needle)
            || self
                .user
                .as_deref()
                .is_some_and(|user| user.to_lowercase().contains(&needle))
            || self.command_line().to_lowercase().contains(&needle)
    }

    /// Single-letter status used by the process table.
    pub fn status_letter(&self) -> &'static str {
        match self.status.as_str() {
            "run" | "runnable" => "R",
            "sleep" | "sleeping" => "S",
            "stop" | "stopped" => "T",
            "zombie" => "Z",
            "idle" => "I",
            "dead" => "X",
            "tracing" => "t",
            "paging" => "W",
            _ => "?",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum ServiceScope {
    #[default]
    System,
    User,
}

impl ServiceScope {
    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (ServiceScope::System, Lang::Zh) => "系统",
            (ServiceScope::System, Lang::En) => "system",
            (ServiceScope::User, Lang::Zh) => "用户",
            (ServiceScope::User, Lang::En) => "user",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ServiceScope::System => "system",
            ServiceScope::User => "user",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceInfo {
    pub name: String,
    pub description: String,
    pub load_state: String,
    pub active_state: String,
    pub sub_state: String,
    pub unit_file_state: Option<String>,
    pub scope: ServiceScope,
}

impl ServiceInfo {
    pub fn is_active(&self) -> bool {
        self.active_state == "active"
    }

    pub fn is_failed(&self) -> bool {
        self.active_state == "failed"
    }

    pub fn is_enabled(&self) -> bool {
        matches!(
            self.unit_file_state.as_deref(),
            Some("enabled" | "enabled-runtime" | "static" | "alias")
        )
    }

    pub fn enabled_label(&self) -> &str {
        self.unit_file_state.as_deref().unwrap_or("-")
    }

    pub fn matches(&self, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        let needle = needle.to_lowercase();
        self.name.to_lowercase().contains(&needle)
            || self.description.to_lowercase().contains(&needle)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HardwareInfo {
    pub product: Option<String>,
    pub vendor: Option<String>,
    pub board: Option<String>,
    pub board_vendor: Option<String>,
    pub bios_vendor: Option<String>,
    pub bios_version: Option<String>,
    pub bios_date: Option<String>,
    pub chassis: Option<String>,
    pub gpus: Vec<GpuInfo>,
    pub batteries: Vec<BatteryInfo>,
    pub block_devices: Vec<BlockDevice>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GpuInfo {
    pub name: String,
    pub vendor_id: Option<String>,
    pub device_id: Option<String>,
    pub driver: Option<String>,
    pub pci_address: Option<String>,
    /// Live metrics (Linux: NVML or sysfs; missing when unavailable).
    pub utilization_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<f32>,
    pub power_w: Option<f32>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BatteryInfo {
    pub name: String,
    pub status: String,
    pub capacity_percent: Option<u8>,
    pub power_now_w: Option<f64>,
    pub energy_now_wh: Option<f64>,
    pub energy_full_wh: Option<f64>,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub cycle_count: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockDevice {
    pub name: String,
    /// Device node path, e.g. /dev/nvme0n1p2.
    pub path: String,
    /// Whole-disk name for partitions.
    pub parent: Option<String>,
    pub size_bytes: u64,
    pub model: Option<String>,
    pub rotational: Option<bool>,
    pub removable: bool,
    /// NVMe, Disk, Partition, RAID, ...
    pub kind: String,
    pub mountpoints: Vec<String>,
    pub fstype: Option<String>,
    /// Backs a critical mount or contains a partition that does.
    pub is_system: bool,
    /// A partition on this whole disk is currently mounted.
    pub children_mounted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WindowInfo {
    pub app: String,
    pub class: String,
    pub title: String,
}

impl WindowInfo {
    pub fn label(&self) -> String {
        let app = if !self.app.is_empty() {
            &self.app
        } else {
            &self.class
        };
        if self.title.is_empty() {
            app.clone()
        } else if app.is_empty() {
            self.title.clone()
        } else {
            format!("{app} · {}", self.title)
        }
    }

    pub fn matches(&self, needle: &str) -> bool {
        needle.is_empty()
            || self.app.to_lowercase().contains(needle)
            || self.class.to_lowercase().contains(needle)
            || self.title.to_lowercase().contains(needle)
    }
}

/// Best-effort description of the focused GUI window.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusInfo {
    pub pid: Option<u32>,
    pub app: String,
    pub title: String,
    pub class: String,
    /// \`hyprland\`, \`x11\` or \`env\`.
    pub source: String,
}

impl FocusInfo {
    pub fn label(&self) -> String {
        let app = if !self.app.is_empty() {
            self.app.clone()
        } else if !self.class.is_empty() {
            self.class.clone()
        } else {
            self.source.clone()
        };
        if self.title.is_empty() {
            app
        } else {
            format!("{app} — {}", self.title)
        }
    }

    pub fn locked(&self) -> Option<LockedFocus> {
        Some(LockedFocus {
            pid: self.pid?,
            app: self.app.clone(),
            title: self.title.clone(),
            class: self.class.clone(),
        })
    }
}

/// The window/process a floating panel is pinned to. Captured before the
/// popup opens, because opening the terminal changes the compositor focus.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LockedFocus {
    pub pid: u32,
    pub app: String,
    pub title: String,
    pub class: String,
}

impl LockedFocus {
    pub fn label(&self) -> String {
        let app = if !self.app.is_empty() {
            self.app.as_str()
        } else if !self.class.is_empty() {
            self.class.as_str()
        } else {
            "process"
        };
        if self.title.is_empty() {
            format!("{app} · PID {}", self.pid)
        } else {
            format!("{app} — {} · PID {}", self.title, self.pid)
        }
    }

    pub fn short_title(&self) -> String {
        if self.title.is_empty() {
            format!("{} [{}]", self.app, self.pid)
        } else {
            format!("{} [{}]", self.title, self.pid)
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub process_signals: bool,
    pub process_nice: bool,
    pub process_affinity: bool,
    pub services: bool,
    pub sensors: bool,
    pub tunables: bool,
    pub focus_detection: bool,
}

impl Capabilities {
    pub fn detect() -> Self {
        Self {
            process_signals: true,
            process_nice: cfg!(unix),
            process_affinity: cfg!(target_os = "linux"),
            services: cfg!(target_os = "linux"),
            sensors: cfg!(target_os = "linux"),
            tunables: cfg!(target_os = "linux"),
            focus_detection: cfg!(target_os = "linux"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_process(pid: u32, name: &str, cpu: f32, mem: u64) -> ProcessInfo {
        ProcessInfo {
            pid,
            name: name.into(),
            cpu_percent: cpu,
            memory_bytes: mem,
            ..Default::default()
        }
    }

    #[test]
    fn sections_parse_in_both_languages() {
        assert_eq!(Section::parse("进程"), Some(Section::Processes));
        assert_eq!(Section::parse("PROCESSES"), Some(Section::Processes));
        assert_eq!(Section::parse("3"), Some(Section::Disks));
        assert_eq!(Section::parse("0"), None);
        assert_eq!(Section::parse("nope"), None);
        assert_eq!(Section::Overview.next(), Section::Processes);
        assert_eq!(Section::Overview.previous(), Section::Hardware);
        assert_eq!(Section::Services.title(Lang::En), "Services");
    }

    #[test]
    fn top_processes_sorts_by_cpu_then_memory_and_hides_kernel_threads() {
        let mut snapshot = Snapshot::new();
        snapshot.processes = vec![
            sample_process(1, "a", 5.0, 10),
            sample_process(2, "b", 50.0, 10),
            sample_process(3, "c", 5.0, 99),
            sample_process(4, "kworker/0:1", 0.0, 0),
        ];
        let top = snapshot.top_processes(3);
        assert_eq!(top.len(), 3);
        assert_eq!(top[0].pid, 2);
        assert_eq!(top[1].pid, 3);
        assert_eq!(top[2].pid, 1);
        assert!(!top.iter().any(|process| process.pid == 4));
    }

    #[test]
    fn process_matching_and_status_labels() {
        let mut process = ProcessInfo {
            pid: 4242,
            name: "Firefox".into(),
            user: Some("Alice".into()),
            cmd: "/usr/bin/firefox --private-window".into(),
            status: "sleep".into(),
            ..Default::default()
        };
        assert!(process.matches(""));
        assert!(process.matches("fire"));
        assert!(process.matches("4242"));
        assert!(process.matches("alice"));
        assert!(process.matches("PRIVATE"));
        assert!(!process.matches("chrome"));
        assert_eq!(process.status_letter(), "S");
        process.status = "run".into();
        assert_eq!(process.status_letter(), "R");
        process.status = "zombie".into();
        assert_eq!(process.status_letter(), "Z");
    }

    #[test]
    fn percentages_survive_zero_totals() {
        let memory = MemoryInfo::default();
        assert_eq!(memory.used_percent(), 0.0);
        let disk = DiskInfo::default();
        assert_eq!(disk.used_percent(), 0.0);
        let memory = MemoryInfo {
            total_bytes: 200,
            used_bytes: 50,
            ..Default::default()
        };
        assert!((memory.used_percent() - 25.0).abs() < f32::EPSILON);
    }

    #[test]
    fn boot_time_falls_back_to_generated_at_minus_uptime() {
        let snapshot = Snapshot {
            generated_at: 1_000,
            uptime_secs: 100,
            ..Default::default()
        };
        assert_eq!(snapshot.effective_boot_time(), 900);
        let snapshot = Snapshot {
            generated_at: 1_000,
            uptime_secs: 100,
            host: HostInfo {
                boot_time: 500,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(snapshot.effective_boot_time(), 500);
    }

    #[test]
    fn service_helpers_are_localised() {
        let service = ServiceInfo {
            name: "sshd".into(),
            description: "OpenSSH Daemon".into(),
            active_state: "active".into(),
            unit_file_state: Some("enabled".into()),
            ..Default::default()
        };
        assert!(service.is_active());
        assert!(service.is_enabled());
        assert!(!service.is_failed());
        assert!(service.matches("openSSH"));
        assert!(!service.matches("nginx"));
        assert_eq!(ServiceScope::User.label(Lang::En), "user");
        assert_eq!(ServiceScope::User.label(Lang::Zh), "用户");
    }

    #[test]
    fn sensor_labels_are_localised() {
        assert_eq!(SensorKind::default(), SensorKind::Other);
        assert_eq!(SensorKind::Temperature.default_unit(), "°C");
        assert_eq!(SensorKind::Temperature.label(Lang::Zh), "温度");
        assert_eq!(SensorKind::Temperature.label(Lang::En), "Temperature");
    }

    #[test]
    fn focus_info_has_a_readable_label() {
        let focus = FocusInfo {
            app: "firefox".into(),
            title: "Mozilla Firefox".into(),
            ..Default::default()
        };
        assert_eq!(focus.label(), "firefox — Mozilla Firefox");
        let focus = FocusInfo {
            class: "kitty".into(),
            ..Default::default()
        };
        assert_eq!(focus.label(), "kitty");
    }

    #[test]
    fn snapshot_roundtrips_json_and_dedupes_warnings() {
        let mut snapshot = Snapshot::new();
        snapshot.warn("test warning");
        snapshot.warn("test warning");
        assert_eq!(snapshot.warnings.len(), 1);
        let json = serde_json::to_string(&snapshot).unwrap();
        let back: Snapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back.schema_version, SCHEMA_VERSION);
        assert_eq!(back.platform, std::env::consts::OS);
    }

    #[test]
    fn focused_process_resolves() {
        let mut snapshot = Snapshot::new();
        snapshot.processes.push(sample_process(7, "app", 1.0, 2));
        snapshot.focus = Some(FocusInfo {
            pid: Some(7),
            app: "app".into(),
            ..Default::default()
        });
        assert_eq!(snapshot.focused_process().map(|p| p.pid), Some(7));
        snapshot.focus = Some(FocusInfo::default());
        assert!(snapshot.focused_process().is_none());
    }
}
