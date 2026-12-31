//! Linux collectors: /proc, /sys, DMI, hwmon, systemd and sysctl.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use sysinfo::Components;

use super::{DiskIo, ServiceCache};
use crate::error::{Error, Result};
use crate::model::{
    BatteryInfo, BlockDevice, CpuInfo, GpuInfo, HardwareInfo, HostInfo, MemoryInfo, NetworkUsage,
    Sensor, SensorKind, ServiceInfo, ServiceScope,
};
use crate::util;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct OsRelease {
    pub id: Option<String>,
    pub pretty_name: Option<String>,
}

pub fn parse_os_release(text: &str) -> OsRelease {
    let mut release = OsRelease::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_string();
        match key.trim() {
            "ID" => release.id = Some(value),
            "PRETTY_NAME" => release.pretty_name = Some(value),
            _ => {}
        }
    }
    release
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct MemDetails {
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub buffers_bytes: Option<u64>,
    pub cached_bytes: Option<u64>,
}

fn kb_to_bytes(kb: u64) -> u64 {
    kb.saturating_mul(1024)
}

pub fn parse_meminfo(text: &str) -> MemDetails {
    let mut values: HashMap<&str, u64> = HashMap::new();
    for line in text.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(value) = rest.split_whitespace().next() else {
            continue;
        };
        if let Ok(value) = value.parse::<u64>() {
            values.insert(key.trim(), value);
        }
    }
    let cached = values
        .get("Cached")
        .copied()
        .unwrap_or(0)
        .saturating_add(values.get("SReclaimable").copied().unwrap_or(0));
    MemDetails {
        total_bytes: values.get("MemTotal").map(|value| kb_to_bytes(*value)),
        free_bytes: values.get("MemFree").map(|value| kb_to_bytes(*value)),
        available_bytes: values.get("MemAvailable").map(|value| kb_to_bytes(*value)),
        buffers_bytes: values.get("Buffers").map(|value| kb_to_bytes(*value)),
        cached_bytes: Some(kb_to_bytes(cached)),
    }
}

pub fn parse_loadavg(text: &str) -> Option<(usize, usize)> {
    let mut fields = text.split_whitespace();
    fields.next()?;
    fields.next()?;
    fields.next()?;
    let counts = fields.next()?;
    let (runnable, total) = counts.split_once('/')?;
    Some((runnable.parse().ok()?, total.parse().ok()?))
}

pub fn parse_stat_nice(text: &str) -> Option<i32> {
    let rest = &text[text.rfind(')')? + 1..];
    rest.split_whitespace().nth(16)?.parse().ok()
}

pub fn parse_status_threads(text: &str) -> Option<usize> {
    text.lines()
        .find_map(|line| line.strip_prefix("Threads:"))
        .and_then(|value| value.trim().parse().ok())
}

fn read_trim(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn read_u64(path: impl AsRef<Path>) -> Option<u64> {
    read_trim(path)?.parse().ok()
}

fn read_f64(path: impl AsRef<Path>) -> Option<f64> {
    read_trim(path)?.parse().ok()
}

pub fn apply_host(host: &mut HostInfo) {
    host.os_name = "Linux".to_string();
    if let Ok(text) = fs::read_to_string("/etc/os-release") {
        let release = parse_os_release(&text);
        if let Some(pretty) = release.pretty_name {
            host.os_version = pretty;
        }
        if let Some(id) = release.id {
            host.distribution = id;
        }
    }
}

pub fn parse_cpuinfo_model(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "model name")
            .then(|| value.trim().to_string())
            .filter(|value| !value.is_empty())
    })
}

fn cpu_model() -> Option<String> {
    fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| parse_cpuinfo_model(&text))
}

fn frequency_limits() -> Option<(u64, u64)> {
    let base = "/sys/devices/system/cpu/cpu0/cpufreq";
    let min = read_u64(format!("{base}/cpuinfo_min_freq"))? / 1000;
    let max = read_u64(format!("{base}/cpuinfo_max_freq"))? / 1000;
    Some((min, max))
}

pub fn apply_cpu(cpu: &mut CpuInfo) {
    if cpu.model.is_empty()
        && let Some(model) = cpu_model()
    {
        cpu.model = model;
    }
    if let Some((min, max)) = frequency_limits() {
        cpu.min_frequency_mhz = Some(min);
        cpu.max_frequency_mhz = Some(max);
    }
    cpu.governor = read_trim("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor");
}

pub fn apply_memory(memory: &mut MemoryInfo) {
    let Ok(text) = fs::read_to_string("/proc/meminfo") else {
        return;
    };
    let details = parse_meminfo(&text);
    if memory.total_bytes == 0
        && let Some(total) = details.total_bytes
    {
        memory.total_bytes = total;
    }
    memory.cached_bytes = details.cached_bytes;
    memory.buffers_bytes = details.buffers_bytes;
    if let Some(available) = details.available_bytes {
        memory.available_bytes = available;
        if memory.total_bytes > 0 {
            memory.used_bytes = memory.total_bytes.saturating_sub(available);
        }
    }
    if let Some(free) = details.free_bytes {
        memory.free_bytes = free;
    }
}

pub fn load_counters() -> (usize, usize) {
    fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|text| parse_loadavg(&text))
        .unwrap_or((0, 0))
}

pub fn proc_details(pid: u32) -> (Option<i32>, Option<usize>) {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok();
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok();
    (
        stat.as_deref().and_then(parse_stat_nice),
        status.as_deref().and_then(parse_status_threads),
    )
}

fn split_numbered<'a>(name: &'a str, prefix: &str) -> Option<(u32, &'a str)> {
    let rest = name.strip_prefix(prefix)?;
    let end = rest.find(|c: char| !c.is_ascii_digit())?;
    if end == 0 {
        return None;
    }
    let index = rest[..end].parse().ok()?;
    Some((index, &rest[end..]))
}

fn sensor_value(kind: SensorKind, raw: f64) -> Option<f64> {
    let value = match kind {
        SensorKind::Temperature => raw / 1000.0,
        SensorKind::Fan => raw,
        SensorKind::Voltage => raw / 1000.0,
        SensorKind::Power => raw / 1_000_000.0,
        SensorKind::Current => raw / 1000.0,
        _ => return None,
    };
    let ok = match kind {
        SensorKind::Temperature => (-40.0..=250.0).contains(&value),
        SensorKind::Fan => (0.0..=50_000.0).contains(&value) && value > 0.0,
        SensorKind::Voltage => (0.0..=30.0).contains(&value),
        SensorKind::Power => (0.0..=5_000.0).contains(&value),
        SensorKind::Current => (0.0..=1_000.0).contains(&value),
        _ => false,
    };
    ok.then_some(value)
}

fn scaled_limit(kind: SensorKind, path: impl AsRef<Path>) -> Option<f64> {
    let raw = read_f64(path)?;
    match kind {
        SensorKind::Temperature => Some(raw / 1000.0),
        SensorKind::Fan => Some(raw),
        SensorKind::Voltage => Some(raw / 1000.0),
        SensorKind::Power => Some(raw / 1_000_000.0),
        SensorKind::Current => Some(raw / 1000.0),
        _ => None,
    }
}

pub fn parse_hwmon_dir(dir: &Path) -> Vec<Sensor> {
    let source = read_trim(dir.join("name")).unwrap_or_else(|| {
        dir.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "hwmon".to_string())
    });
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    let mut sensors = Vec::new();
    const KINDS: [(SensorKind, &str); 5] = [
        (SensorKind::Temperature, "temp"),
        (SensorKind::Fan, "fan"),
        (SensorKind::Voltage, "in"),
        (SensorKind::Power, "power"),
        (SensorKind::Current, "curr"),
    ];
    for name in &names {
        for (kind, prefix) in KINDS {
            let Some((index, suffix)) = split_numbered(name, prefix) else {
                continue;
            };
            if suffix != "_input" {
                continue;
            }
            let Some(raw) = read_f64(dir.join(name)) else {
                continue;
            };
            let Some(value) = sensor_value(kind, raw) else {
                continue;
            };
            let label = read_trim(dir.join(format!("{prefix}{index}_label")))
                .or_else(|| read_trim(dir.join(format!("{prefix}{index}_name"))))
                .unwrap_or_else(|| format!("{source} {prefix}{index}"));
            sensors.push(Sensor {
                id: format!("{source}:{prefix}{index}"),
                label,
                kind,
                value,
                unit: kind.default_unit().to_string(),
                min: scaled_limit(kind, dir.join(format!("{prefix}{index}_min"))),
                max: scaled_limit(kind, dir.join(format!("{prefix}{index}_max"))),
                critical: scaled_limit(kind, dir.join(format!("{prefix}{index}_crit"))),
                source: format!("hwmon:{source}"),
            });
        }
    }
    sensors
}

fn sensor_rank(kind: SensorKind) -> u8 {
    match kind {
        SensorKind::Temperature => 0,
        SensorKind::Fan => 1,
        SensorKind::Power => 2,
        SensorKind::Voltage => 3,
        SensorKind::Current => 4,
        _ => 5,
    }
}

fn collect_hwmon_sensors() -> Vec<Sensor> {
    let mut sensors = Vec::new();
    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        for entry in entries.flatten() {
            // /sys/class/hwmon/* are symlinks, so file_type().is_dir() is false.
            // parse_hwmon_dir returns an empty vec for non-directories.
            sensors.extend(parse_hwmon_dir(&entry.path()));
        }
    }
    sensors.sort_by(|a, b| {
        sensor_rank(a.kind)
            .cmp(&sensor_rank(b.kind))
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.label.cmp(&b.label))
    });
    sensors
}

pub fn cpu_temperature(sensors: &[Sensor]) -> Option<f32> {
    let is_cpu = |sensor: &Sensor| {
        let label = sensor.label.to_lowercase();
        label.contains("package")
            || label.contains("tctl")
            || label.contains("tdie")
            || label.contains("cpu")
            || sensor.source.contains("coretemp")
            || sensor.source.contains("k10temp")
            || sensor.source.contains("zenpower")
            || sensor.source.contains("cpu")
    };
    sensors
        .iter()
        .filter(|sensor| sensor.kind == SensorKind::Temperature && is_cpu(sensor))
        .map(|sensor| sensor.value as f32)
        .fold(None, |acc: Option<f32>, value| {
            Some(acc.map_or(value, |current| current.max(value)))
        })
}

fn chassis_label(raw: &str) -> Option<String> {
    let code: u32 = raw.parse().ok()?;
    let label = match code {
        1 => "Other",
        2 => "Unknown",
        3 => "Desktop",
        4 => "Low profile desktop",
        5 => "Pizza box",
        6 => "Mini tower",
        7 => "Tower",
        8 => "Portable",
        9 => "Laptop",
        10 => "Notebook",
        11 => "Hand held",
        12 => "Docking station",
        13 => "All in one",
        14 => "Sub notebook",
        15 => "Space-saving",
        16 => "Lunch box",
        17 => "Main server chassis",
        23 => "Rack mount",
        24 => "Sealed",
        30 => "Tablet",
        31 => "Convertible",
        32 => "Detachable",
        35 => "Mini PC",
        _ => "Unknown chassis",
    };
    Some(format!("{label} ({code})"))
}

fn dmi(field: &str) -> Option<String> {
    read_trim(format!("/sys/class/dmi/id/{field}"))
}

fn is_pseudo_block(name: &str) -> bool {
    ["loop", "ram", "zram", "dm-", "nbd"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn block_kind(name: &str) -> &'static str {
    if name.starts_with("nvme") {
        "NVMe"
    } else if name.starts_with("mmcblk") {
        "eMMC"
    } else if name.starts_with("sr") {
        "Optical"
    } else if name.starts_with("md") {
        "RAID"
    } else if name.starts_with("vd") {
        "virtio"
    } else if name.starts_with("xvd") {
        "Xen"
    } else {
        "Disk"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountEntry {
    pub source: String,
    pub mountpoint: String,
    pub fstype: String,
}

fn unescape_mount(value: &str) -> String {
    value
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// Parse /proc/mounts style lines.
pub fn parse_mounts(text: &str) -> Vec<MountEntry> {
    let mut mounts = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let (Some(source), Some(mountpoint), Some(fstype)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        mounts.push(MountEntry {
            source: unescape_mount(source),
            mountpoint: unescape_mount(mountpoint),
            fstype: unescape_mount(fstype),
        });
    }
    mounts
}

fn is_system_mount(mountpoint: &str) -> bool {
    const CRITICAL: [&str; 10] = [
        "/", "/boot", "/home", "/usr", "/etc", "/var", "/opt", "/srv", "/root", "/nix",
    ];
    CRITICAL
        .iter()
        .any(|critical| mountpoint == *critical || mountpoint.starts_with(&format!("{critical}/")))
        || mountpoint == "/DATA"
}

fn mountpoint_dup(mounts: &[String], mountpoint: &str) -> bool {
    mounts.iter().any(|existing| existing == mountpoint)
}

#[allow(clippy::too_many_arguments)]
fn push_block_device(
    devices: &mut Vec<BlockDevice>,
    mounts: &[MountEntry],
    name: &str,
    path: String,
    parent: Option<String>,
    sectors: u64,
    model: Option<String>,
    rotational: Option<bool>,
    removable: bool,
    kind: &str,
) {
    if sectors == 0 {
        return;
    }
    let mut mountpoints = Vec::new();
    let mut fstype = None;
    for mount in mounts {
        if mount.source == path {
            if !mountpoint_dup(&mountpoints, &mount.mountpoint) {
                mountpoints.push(mount.mountpoint.clone());
            }
            if fstype.is_none() {
                fstype = Some(mount.fstype.clone());
            }
        }
    }
    let is_system = mountpoints
        .iter()
        .any(|mountpoint| is_system_mount(mountpoint));
    devices.push(BlockDevice {
        name: name.to_string(),
        path,
        parent,
        size_bytes: sectors.saturating_mul(512),
        model,
        rotational,
        removable,
        kind: kind.to_string(),
        mountpoints,
        fstype,
        is_system,
        children_mounted: false,
    });
}

/// Enumerate physical devices and partitions below root (usually /sys/block).
/// mounts comes from /proc/mounts and adds mountpoint/fstype/is_system data.
pub fn collect_block_devices_with_mounts(root: &Path, mounts: &[MountEntry]) -> Vec<BlockDevice> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        // /sys/block/* entries are symlinks; follow them before checking.
        if !dir.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_pseudo_block(&name) {
            continue;
        }
        let sectors = read_u64(dir.join("size")).unwrap_or(0);
        if sectors == 0 {
            continue;
        }
        let model =
            read_trim(dir.join("device/model")).or_else(|| read_trim(dir.join("device/name")));
        let rotational = read_trim(dir.join("queue/rotational")).map(|value| value == "1");
        let removable = read_trim(dir.join("removable"))
            .map(|value| value == "1")
            .unwrap_or(false);
        push_block_device(
            &mut devices,
            mounts,
            &name,
            format!("/dev/{name}"),
            None,
            sectors,
            model.clone(),
            rotational,
            removable,
            block_kind(&name),
        );
        if let Ok(children) = fs::read_dir(&dir) {
            let mut partitions = Vec::new();
            for child in children.flatten() {
                let child_path = child.path();
                if !child_path.is_dir() || !child_path.join("partition").is_file() {
                    continue;
                }
                let part_name = child.file_name().to_string_lossy().into_owned();
                let part_sectors = read_u64(child_path.join("size")).unwrap_or(0);
                if part_sectors == 0 {
                    continue;
                }
                push_block_device(
                    &mut partitions,
                    mounts,
                    &part_name,
                    format!("/dev/{part_name}"),
                    Some(name.clone()),
                    part_sectors,
                    model.clone(),
                    rotational,
                    removable,
                    "Partition",
                );
            }
            devices.extend(partitions);
        }
    }
    let system_disks: Vec<String> = devices
        .iter()
        .filter(|device| device.is_system)
        .filter_map(|device| device.parent.clone())
        .collect();
    let mounted_parents: Vec<String> = devices
        .iter()
        .filter(|device| !device.mountpoints.is_empty())
        .filter_map(|device| device.parent.clone())
        .collect();
    for device in &mut devices {
        // Protect the whole system disk and every partition on it. This is
        // deliberately conservative: a LUKS/LVM root may not show up as a
        // mounted partition, so the disk-level /boot mount must protect it.
        if device.parent.is_none() && system_disks.contains(&device.name) {
            device.is_system = true;
        }
        if let Some(parent) = &device.parent
            && system_disks.contains(parent)
        {
            device.is_system = true;
        }
        if device.parent.is_none() && mounted_parents.contains(&device.name) {
            device.children_mounted = true;
        }
    }
    devices.sort_by(|a, b| a.path.cmp(&b.path));
    devices
}

pub fn collect_block_devices(root: &Path) -> Vec<BlockDevice> {
    let mounts = fs::read_to_string("/proc/mounts")
        .ok()
        .map(|text| parse_mounts(&text))
        .unwrap_or_default();
    collect_block_devices_with_mounts(root, &mounts)
}

fn battery_energy_wh(dir: &Path) -> Option<f64> {
    if let Some(now) = read_u64(dir.join("energy_now")) {
        return Some(now as f64 / 1_000_000.0);
    }
    let charge = read_u64(dir.join("charge_now"))? as f64;
    let voltage = read_u64(dir.join("voltage_now"))? as f64;
    Some(charge * voltage / 1e12)
}

fn battery_full_wh(dir: &Path) -> Option<f64> {
    if let Some(full) = read_u64(dir.join("energy_full")) {
        return Some(full as f64 / 1_000_000.0);
    }
    let charge = read_u64(dir.join("charge_full"))? as f64;
    let voltage = read_u64(dir.join("voltage_now"))? as f64;
    Some(charge * voltage / 1e12)
}

fn battery_power_w(dir: &Path) -> Option<f64> {
    if let Some(power) = read_u64(dir.join("power_now")) {
        return Some(power as f64 / 1_000_000.0);
    }
    let current = read_u64(dir.join("current_now"))? as f64;
    let voltage = read_u64(dir.join("voltage_now"))? as f64;
    Some(current * voltage / 1e12)
}

pub fn collect_batteries(root: &Path) -> Vec<BatteryInfo> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut batteries = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if read_trim(dir.join("type")).as_deref() != Some("Battery") {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let energy_now = battery_energy_wh(&dir);
        let energy_full = battery_full_wh(&dir);
        let capacity = read_u64(dir.join("capacity"))
            .map(|value| value.min(100) as u8)
            .or_else(|| match (energy_now, energy_full) {
                (Some(now), Some(full)) if full > 0.0 => {
                    Some(((now / full) * 100.0).round().clamp(0.0, 100.0) as u8)
                }
                _ => None,
            });
        batteries.push(BatteryInfo {
            name,
            status: read_trim(dir.join("status")).unwrap_or_else(|| "Unknown".into()),
            capacity_percent: capacity,
            power_now_w: battery_power_w(&dir),
            energy_now_wh: energy_now,
            energy_full_wh: energy_full,
            manufacturer: read_trim(dir.join("manufacturer")),
            model: read_trim(dir.join("model_name")),
            cycle_count: read_u64(dir.join("cycle_count")).map(|value| value as u32),
        });
    }
    batteries.sort_by(|a, b| a.name.cmp(&b.name));
    batteries
}

/// Minimal pci.ids parser used by the sysfs GPU collector.
///
/// Returns (vendor_id, device_id) -> display name. Scoped to the two-level
/// vendor/device tables; subsystem entries are intentionally ignored.
pub fn parse_pci_ids(text: &str) -> HashMap<(String, String), String> {
    let mut map = HashMap::new();
    let mut vendor = String::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            let Some((id, name)) = line.split_once(char::is_whitespace) else {
                continue;
            };
            if id.len() == 4 && id.chars().all(|ch| ch.is_ascii_hexdigit()) {
                vendor = id.to_ascii_lowercase();
                map.entry((vendor.clone(), String::new()))
                    .or_insert_with(|| name.trim().to_string());
            }
            continue;
        }
        if line.starts_with("\t\t") {
            continue;
        }
        let Some(rest) = line.strip_prefix('\t') else {
            continue;
        };
        let Some((id, name)) = rest.split_once(char::is_whitespace) else {
            continue;
        };
        if id.len() == 4 && id.chars().all(|ch| ch.is_ascii_hexdigit()) {
            map.insert(
                (vendor.clone(), id.to_ascii_lowercase()),
                name.trim().to_string(),
            );
        }
    }
    map
}

fn pci_ids_map() -> HashMap<(String, String), String> {
    for path in [
        "/usr/share/hwdata/pci.ids",
        "/usr/share/misc/pci.ids",
        "/usr/share/pci.ids",
    ] {
        if let Ok(text) = fs::read_to_string(path) {
            let map = parse_pci_ids(&text);
            if !map.is_empty() {
                return map;
            }
        }
    }
    HashMap::new()
}

fn pci_display_name(
    map: &HashMap<(String, String), String>,
    vendor: Option<&str>,
    device: Option<&str>,
) -> Option<String> {
    let vendor = vendor?.trim_start_matches("0x").to_ascii_lowercase();
    let device = device?.trim_start_matches("0x").to_ascii_lowercase();
    let vendor_name = map.get(&(vendor.clone(), String::new()))?;
    let device_name = map.get(&(vendor, device));
    Some(match device_name {
        Some(name) if name.starts_with(vendor_name) => name.clone(),
        Some(name) => format!("{vendor_name} {name}"),
        None => vendor_name.clone(),
    })
}
fn collect_gpus() -> Vec<GpuInfo> {
    let pci_ids = pci_ids_map();
    let mut gpus = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return gpus;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(number) = name.strip_prefix("card") else {
            continue;
        };
        if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let device = entry.path().join("device");
        if !device.exists() {
            continue;
        }
        let uevent = fs::read_to_string(device.join("uevent")).unwrap_or_default();
        let mut driver = None;
        for line in uevent.lines() {
            if let Some(value) = line.strip_prefix("DRIVER=") {
                driver = Some(value.to_string());
            }
        }
        let pci_address = fs::canonicalize(&device).ok().and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
        // sysfs canonical paths use "0000:00:02.0".
        let vendor_id = read_trim(device.join("vendor"));
        let device_id = read_trim(device.join("device"));
        let display = pci_display_name(&pci_ids, vendor_id.as_deref(), device_id.as_deref())
            .unwrap_or_else(|| {
                format!(
                    "GPU {}:{}",
                    vendor_id.as_deref().unwrap_or("?"),
                    device_id.as_deref().unwrap_or("?")
                )
            });
        gpus.push(GpuInfo {
            name: display,
            vendor_id,
            device_id,
            driver,
            pci_address,
            ..Default::default()
        });
    }
    gpus.sort_by(|a, b| a.pci_address.cmp(&b.pci_address));
    gpus
}

/// Live GPU readings from one source.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct GpuMetrics {
    pub utilization_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<f32>,
    pub power_w: Option<f32>,
}

impl GpuMetrics {
    pub fn is_empty(&self) -> bool {
        self.utilization_percent.is_none()
            && self.memory_used_bytes.is_none()
            && self.memory_total_bytes.is_none()
            && self.temperature_c.is_none()
            && self.power_w.is_none()
    }
}

fn nvidia_number(value: &str) -> Option<f32> {
    let value = value.trim();
    if value.is_empty() || value.contains('[') {
        return None;
    }
    value
        .parse::<f32>()
        .ok()
        .filter(|number| number.is_finite())
}

/// Parse \`nvidia-smi --query-gpu=name,pci.bus_id,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw
/// --format=csv,noheader,nounits\` into (name, normalized PCI, metrics).
#[allow(dead_code)]
pub fn parse_nvidia_smi(text: &str) -> Vec<(String, String, GpuMetrics)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if fields.len() < 7 || fields[0].is_empty() || fields[1].is_empty() {
            continue;
        }
        let name = fields[0].to_string();
        let pci = normalize_pci(fields[1]);
        let metrics = GpuMetrics {
            utilization_percent: nvidia_number(fields[2]),
            memory_used_bytes: nvidia_number(fields[3])
                .map(|value| value.max(0.0) as u64 * 1024 * 1024),
            memory_total_bytes: nvidia_number(fields[4])
                .map(|value| value.max(0.0) as u64 * 1024 * 1024),
            temperature_c: nvidia_number(fields[5]),
            power_w: nvidia_number(fields[6]),
        };
        out.push((name, pci, metrics));
    }
    out
}

/// Expand a 16-digit PCI domain (\`00000000:01:00.0\`) to the sysfs form.
pub fn normalize_pci(value: &str) -> String {
    let value = value.trim().to_lowercase();
    match value.split_once(':') {
        Some((domain, rest)) if domain.len() > 4 => format!("0000:{rest}"),
        _ => value,
    }
}

fn read_optional_u64(path: impl AsRef<Path>) -> Option<u64> {
    read_u64(path)
}

/// Read AMD/Intel sysfs metrics below one PCI device directory.
pub fn read_sysfs_gpu_metrics(base: &Path) -> GpuMetrics {
    let mut metrics = GpuMetrics {
        utilization_percent: read_f64(base.join("gpu_busy_percent")).map(|value| value as f32),
        memory_used_bytes: read_optional_u64(base.join("mem_info_vram_used")),
        memory_total_bytes: read_optional_u64(base.join("mem_info_vram_total")),
        ..Default::default()
    };
    if metrics.utilization_percent.is_none() {
        metrics.utilization_percent =
            read_f64(base.join("gt_busy_percent")).map(|value| value as f32);
    }
    if let Ok(entries) = fs::read_dir(base.join("hwmon")) {
        for entry in entries.flatten() {
            let dir = entry.path();
            if metrics.temperature_c.is_none() {
                metrics.temperature_c =
                    read_f64(dir.join("temp1_input")).map(|value| (value / 1000.0) as f32);
            }
            if metrics.power_w.is_none() {
                metrics.power_w =
                    read_f64(dir.join("power1_average")).map(|value| (value / 1_000_000.0) as f32);
            }
        }
    }
    metrics
}

fn nvml_metrics(hardware: &HardwareInfo) -> Vec<(String, String, GpuMetrics)> {
    let addresses: Vec<String> = hardware
        .gpus
        .iter()
        .filter_map(|gpu| gpu.pci_address.clone())
        .collect();
    crate::nvml::collect(&addresses)
        .into_iter()
        .map(|gpu| {
            (
                gpu.name,
                gpu.pci,
                GpuMetrics {
                    utilization_percent: gpu.utilization_percent,
                    memory_used_bytes: gpu.memory_used_bytes,
                    memory_total_bytes: gpu.memory_total_bytes,
                    temperature_c: gpu.temperature_c,
                    power_w: gpu.power_w,
                },
            )
        })
        .collect()
}

fn apply_gpu_metrics(gpu: &mut GpuInfo, metrics: GpuMetrics, source: &str) {
    if metrics.is_empty() {
        return;
    }
    gpu.utilization_percent = metrics.utilization_percent;
    gpu.memory_used_bytes = metrics.memory_used_bytes;
    gpu.memory_total_bytes = metrics.memory_total_bytes;
    gpu.temperature_c = metrics.temperature_c;
    gpu.power_w = metrics.power_w;
    gpu.source = Some(source.to_string());
}

/// Refresh live GPU metrics. Inventory came from DRM/sysfs and pci.ids; missing metrics
/// stay \`None\` so every front-end can show what it actually knows.
pub fn refresh_gpus(hardware: &mut HardwareInfo) {
    if hardware.gpus.is_empty() {
        return;
    }
    let nvidia = nvml_metrics(hardware);
    for gpu in &mut hardware.gpus {
        let address = gpu.pci_address.clone();
        let matched = address.as_ref().and_then(|address| {
            nvidia
                .iter()
                .find(|(_, pci, _)| pci == address)
                .map(|(name, _, metrics)| (name.clone(), metrics.clone()))
        });
        if let Some((name, metrics)) = matched {
            if gpu.name.starts_with("GPU ") {
                gpu.name = name;
            }
            apply_gpu_metrics(gpu, metrics, "nvml");
            continue;
        }
        let Some(address) = address else {
            continue;
        };
        let base = Path::new("/sys/bus/pci/devices").join(&address);
        let metrics = read_sysfs_gpu_metrics(&base);
        apply_gpu_metrics(gpu, metrics, "sysfs");
    }
    for (name, pci, metrics) in nvidia {
        if hardware
            .gpus
            .iter()
            .any(|gpu| gpu.pci_address.as_deref() == Some(pci.as_str()))
        {
            continue;
        }
        let mut gpu = GpuInfo {
            name,
            pci_address: Some(pci),
            source: Some("nvml".to_string()),
            ..Default::default()
        };
        apply_gpu_metrics(&mut gpu, metrics, "nvml");
        hardware.gpus.push(gpu);
    }
}

pub fn collect_hardware() -> HardwareInfo {
    let mut hardware = HardwareInfo {
        product: dmi("product_name"),
        vendor: dmi("sys_vendor"),
        board: dmi("board_name"),
        board_vendor: dmi("board_vendor"),
        bios_vendor: dmi("bios_vendor"),
        bios_version: dmi("bios_version"),
        bios_date: dmi("bios_date"),
        chassis: dmi("chassis_type").and_then(|value| chassis_label(&value)),
        ..Default::default()
    };
    hardware.gpus = collect_gpus();
    hardware.block_devices = collect_block_devices(Path::new("/sys/block"));
    hardware.batteries = collect_batteries(Path::new("/sys/class/power_supply"));
    hardware
}

/// GPUs this process actually opened (DRM render/card nodes). Used to hide the
/// GPU section for processes that do not use a GPU.
pub fn process_gpu_pci(pid: u32) -> Vec<String> {
    use std::collections::BTreeSet;

    let mut found = BTreeSet::new();
    if let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) {
        for entry in entries.flatten() {
            let Ok(target) = fs::read_link(entry.path()) else {
                continue;
            };
            let resolved = fs::canonicalize(&target).unwrap_or(target);
            if let Some(pci) = drm_node_pci(&resolved) {
                found.insert(pci);
            }
        }
    }
    found.into_iter().collect()
}

fn drm_node_pci(node: &Path) -> Option<String> {
    let name = node.file_name()?.to_string_lossy();
    if !(name.starts_with("renderD") || name.starts_with("card")) {
        return None;
    }
    let uevent = fs::read_to_string(format!("/sys/class/drm/{name}/device/uevent")).ok()?;
    parse_pci_uevent(&uevent)
}

fn parse_pci_uevent(text: &str) -> Option<String> {
    text.lines()
        .find_map(|line| line.strip_prefix("PCI_SLOT_NAME="))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Best-effort Hyprland window mapping for the process table. Empty when no
/// compositor socket is available; callers simply show no window column value.
pub fn window_map() -> HashMap<u32, crate::model::WindowInfo> {
    let mut map: HashMap<u32, crate::model::WindowInfo> = HashMap::new();
    for window in crate::instances::clients() {
        if window.pid == 0 {
            continue;
        }
        let entry = map.entry(window.pid).or_default();
        if entry.class.is_empty() {
            entry.class = window.class.clone();
            entry.app = window.class;
        }
        if entry.title.is_empty() || window.title.len() > entry.title.len() {
            entry.title = window.title;
        }
    }
    map
}

/// Best-effort list of TCP/UDP sockets owned by a process. Reads the process'
/// fd table for socket inodes, then filters its network namespace's tables.
pub fn process_connections(pid: u32) -> Vec<crate::model::ProcessConnection> {
    use std::collections::HashSet;

    let mut inodes = HashSet::new();
    if let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) {
        for entry in entries.flatten() {
            let Ok(target) = fs::read_link(entry.path()) else {
                continue;
            };
            let text = target.to_string_lossy();
            if let Some(inode) = text
                .strip_prefix("socket:[")
                .and_then(|rest| rest.trim_end_matches(']').parse::<u64>().ok())
            {
                inodes.insert(inode);
            }
        }
    }
    if inodes.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for (protocol, file) in [
        ("tcp", "tcp"),
        ("tcp6", "tcp6"),
        ("udp", "udp"),
        ("udp6", "udp6"),
    ] {
        if let Ok(text) = fs::read_to_string(format!("/proc/{pid}/net/{file}")) {
            out.extend(parse_net_table(&text, protocol, &inodes));
        }
    }
    out.sort_by(|a, b| {
        a.protocol
            .cmp(&b.protocol)
            .then_with(|| a.local.cmp(&b.local))
            .then_with(|| a.remote.cmp(&b.remote))
    });
    out
}

fn parse_net_table(
    text: &str,
    protocol: &str,
    inodes: &std::collections::HashSet<u64>,
) -> Vec<crate::model::ProcessConnection> {
    let v6 = protocol.ends_with('6');
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 10 {
                return None;
            }
            let inode = fields[9].parse::<u64>().ok()?;
            if !inodes.contains(&inode) {
                return None;
            }
            let (local_ip, local_port) = decode_socket_address(fields[1], v6)?;
            let (remote_ip, remote_port) = decode_socket_address(fields[2], v6)?;
            Some(crate::model::ProcessConnection {
                protocol: protocol.to_string(),
                local: format_address(&local_ip, local_port, v6),
                remote: format_address(&remote_ip, remote_port, v6),
                state: tcp_state(fields[3]).to_string(),
                inode,
            })
        })
        .collect()
}

fn decode_socket_address(value: &str, v6: bool) -> Option<(String, u16)> {
    let (address, port) = value.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    if v6 {
        if address.len() != 32 {
            return None;
        }
        let mut bytes = [0u8; 16];
        for word in 0..4 {
            let chunk = &address[word * 8..word * 8 + 8];
            let value = u32::from_str_radix(chunk, 16).ok()?;
            bytes[word * 4..word * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        Some((std::net::Ipv6Addr::from(bytes).to_string(), port))
    } else {
        if address.len() != 8 {
            return None;
        }
        let value = u32::from_str_radix(address, 16).ok()?;
        Some((
            std::net::Ipv4Addr::from(value.to_le_bytes()).to_string(),
            port,
        ))
    }
}

fn format_address(ip: &str, port: u16, v6: bool) -> String {
    if v6 {
        format!("[{ip}]:{port}")
    } else {
        format!("{ip}:{port}")
    }
}

fn tcp_state(value: &str) -> &'static str {
    match value {
        "01" => "ESTABLISHED",
        "02" => "SYN_SENT",
        "03" => "SYN_RECV",
        "04" => "FIN_WAIT1",
        "05" => "FIN_WAIT2",
        "06" => "TIME_WAIT",
        "07" => "CLOSE",
        "08" => "CLOSE_WAIT",
        "09" => "LAST_ACK",
        "0A" => "LISTEN",
        "0B" => "CLOSING",
        "0C" => "NEW_SYN_RECV",
        _ => "UNKNOWN",
    }
}

pub fn refresh_batteries(hardware: &mut HardwareInfo) {
    hardware.batteries = collect_batteries(Path::new("/sys/class/power_supply"));
}

pub fn refresh_block_devices(hardware: &mut HardwareInfo) {
    hardware.block_devices = collect_block_devices(Path::new("/sys/block"));
}

fn systemctl(scope: ServiceScope, args: &[&str]) -> std::result::Result<String, String> {
    let mut command = Command::new("systemctl");
    if scope == ServiceScope::User {
        command.arg("--user");
    }
    let output = command
        .args(args)
        .output()
        .map_err(|error| format!("cannot run systemctl: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("systemctl exited with {}", output.status)
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn parse_systemctl_units(text: &str, scope: ServiceScope) -> Vec<ServiceInfo> {
    let mut services = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line
            .strip_prefix('●')
            .or_else(|| line.strip_prefix('*'))
            .unwrap_or(line)
            .trim();
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split_whitespace();
        let Some(unit) = fields.next() else {
            continue;
        };
        let Some(name) = unit.strip_suffix(".service") else {
            continue;
        };
        let load_state = fields.next().unwrap_or_default().to_string();
        let active_state = fields.next().unwrap_or_default().to_string();
        let sub_state = fields.next().unwrap_or_default().to_string();
        let description = fields.collect::<Vec<_>>().join(" ");
        services.push(ServiceInfo {
            name: name.to_string(),
            description,
            load_state,
            active_state,
            sub_state,
            unit_file_state: None,
            scope,
        });
    }
    services
}

pub fn parse_systemctl_unit_files(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(unit) = fields.next() else {
            continue;
        };
        let Some(state) = fields.next() else {
            continue;
        };
        if let Some(name) = unit.strip_suffix(".service") {
            map.insert(name.to_string(), state.to_string());
        }
    }
    map
}

fn list_scope(scope: ServiceScope) -> std::result::Result<Vec<ServiceInfo>, String> {
    if let Ok(services) = crate::systemd::list_units(scope)
        && !services.is_empty()
    {
        return Ok(services);
    }
    let units = systemctl(
        scope,
        &[
            "list-units",
            "--type=service",
            "--all",
            "--no-pager",
            "--no-legend",
            "--plain",
        ],
    )?;
    let mut services = parse_systemctl_units(&units, scope);
    if let Ok(files) = systemctl(
        scope,
        &[
            "list-unit-files",
            "--type=service",
            "--no-pager",
            "--no-legend",
            "--plain",
        ],
    ) {
        let states = parse_systemctl_unit_files(&files);
        for service in &mut services {
            service.unit_file_state = states.get(&service.name).cloned();
        }
    }
    Ok(services)
}

pub fn collect_services(
    cache: &mut Option<ServiceCache>,
    ttl: Duration,
) -> (Vec<ServiceInfo>, Vec<String>) {
    if let Some(cached) = cache.as_ref()
        && cached.fetched_at.elapsed() < ttl
    {
        return (cached.items.clone(), Vec::new());
    }
    let mut items = Vec::new();
    let mut errors = Vec::new();
    for scope in [ServiceScope::System, ServiceScope::User] {
        match list_scope(scope) {
            Ok(mut services) => items.append(&mut services),
            Err(error) => errors.push(error),
        }
    }
    if items.is_empty() {
        let warning = errors
            .first()
            .cloned()
            .unwrap_or_else(|| "systemctl returned no services".to_string());
        *cache = Some(ServiceCache {
            fetched_at: Instant::now(),
            items: Vec::new(),
        });
        return (Vec::new(), vec![warning]);
    }
    util::sort_services(&mut items);
    *cache = Some(ServiceCache {
        fetched_at: Instant::now(),
        items: items.clone(),
    });
    (items, Vec::new())
}

fn validate_sysctl_key(key: &str) -> Result<()> {
    if key.is_empty()
        || key.starts_with('.')
        || key.ends_with('.')
        || key.contains("..")
        || key.contains('/')
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        return Err(Error::invalid(format!("invalid sysctl key: {key}")));
    }
    Ok(())
}

fn sysctl_path(root: &Path, key: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in key.split('.') {
        path.push(part);
    }
    path
}

pub fn sysctl_read_at(root: &Path, key: &str) -> Result<String> {
    validate_sysctl_key(key)?;
    let path = sysctl_path(root, key);
    fs::read_to_string(&path)
        .map(|value| value.trim_end().to_string())
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => Error::NotFound(format!("sysctl {key}")),
            std::io::ErrorKind::PermissionDenied => {
                Error::Command(format!("reading {key} requires higher privileges"))
            }
            _ => Error::Io(error),
        })
}

pub fn sysctl_write_at(root: &Path, key: &str, value: &str) -> Result<()> {
    validate_sysctl_key(key)?;
    if value.contains(['\n', '\r', '\0']) {
        return Err(Error::invalid(
            "sysctl values cannot contain newlines or NUL",
        ));
    }
    let path = sysctl_path(root, key);
    fs::write(&path, format!("{value}\n")).map_err(|error| {
        if error.kind() == std::io::ErrorKind::PermissionDenied {
            Error::Command(format!("writing {key} requires root"))
        } else {
            Error::Io(error)
        }
    })
}

pub fn sysctl_read(key: &str) -> Result<String> {
    sysctl_read_at(Path::new("/proc/sys"), key)
}

pub fn sysctl_write(key: &str, value: &str) -> Result<()> {
    sysctl_write_at(Path::new("/proc/sys"), key, value)
}

pub fn sysctl_list_at(root: &Path, prefix: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, key_prefix)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let key = if key_prefix.is_empty() {
                name
            } else {
                format!("{key_prefix}.{name}")
            };
            if file_type.is_dir() {
                stack.push((entry.path(), key));
            } else if (prefix.is_empty() || key.starts_with(prefix))
                && let Ok(value) = fs::read_to_string(entry.path())
            {
                out.push((key, value.trim_end().to_string()));
            }
            if out.len() >= 10_000 {
                break;
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn sysctl_list(prefix: &str) -> Vec<(String, String)> {
    sysctl_list_at(Path::new("/proc/sys"), prefix)
}

pub fn collect_sensors(_components: &mut Option<Components>) -> Vec<Sensor> {
    collect_hwmon_sensors()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rtop-linux-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn os_release_parsing() {
        let text = r#"
NAME="Arch Linux"
ID=arch
PRETTY_NAME="Arch Linux"
VERSION_ID=rolling
"#;
        let release = parse_os_release(text);
        assert_eq!(release.id.as_deref(), Some("arch"));
        assert_eq!(release.pretty_name.as_deref(), Some("Arch Linux"));
    }

    #[test]
    fn meminfo_parsing_in_bytes() {
        let text = r#"
MemTotal:       16384000 kB
MemFree:         2048000 kB
MemAvailable:   12288000 kB
Buffers:          512000 kB
Cached:          4096000 kB
SReclaimable:     512000 kB
SwapTotal:       8192000 kB
"#;
        let details = parse_meminfo(text);
        assert_eq!(details.total_bytes, Some(16_384_000 * 1024));
        assert_eq!(details.available_bytes, Some(12_288_000 * 1024));
        assert_eq!(details.buffers_bytes, Some(512_000 * 1024));
        assert_eq!(details.cached_bytes, Some(4_608_000 * 1024));
        assert_eq!(
            parse_meminfo("garbage"),
            MemDetails {
                cached_bytes: Some(0),
                ..Default::default()
            }
        );
    }

    #[test]
    fn loadavg_counters() {
        assert_eq!(parse_loadavg("0.52 0.58 0.59 1/1234 5678"), Some((1, 1234)));
        assert_eq!(parse_loadavg("0.00 0.00 0.00 0/0 1"), Some((0, 0)));
        assert_eq!(parse_loadavg("bad"), None);
    }

    #[test]
    fn process_stat_parsing_handles_parentheses() {
        let stat = "123 (weird ) name) S 1 123 123 0 -1 4194560 100 0 0 0 10 20 0 0 20 5 4 0 1000 12345 678 18446744073709551615";
        assert_eq!(parse_stat_nice(stat), Some(5));
        assert_eq!(parse_stat_nice("nope"), None);
    }

    #[test]
    fn status_threads_parsing() {
        let status = "Name:\tfirefox\nState:\tS (sleeping)\nThreads:\t42\n";
        assert_eq!(parse_status_threads(status), Some(42));
        assert_eq!(parse_status_threads("Threads:\tnope"), None);
    }

    #[test]
    fn cpuinfo_model() {
        let text = "processor\t: 0\nmodel name\t: AMD Ryzen 9 7950X 16-Core Processor\n";
        assert_eq!(
            parse_cpuinfo_model(text).as_deref(),
            Some("AMD Ryzen 9 7950X 16-Core Processor")
        );
        assert_eq!(parse_cpuinfo_model("vendor_id : GenuineIntel"), None);
    }

    #[test]
    fn hwmon_sensors_are_parsed_and_scaled() {
        let root = temp_dir("hwmon");
        let dir = root.join("hwmon0");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("name"), "coretemp\n").unwrap();
        fs::write(dir.join("temp1_label"), "Package id 0\n").unwrap();
        fs::write(dir.join("temp1_input"), "45000\n").unwrap();
        fs::write(dir.join("temp1_max"), "100000\n").unwrap();
        fs::write(dir.join("temp1_crit"), "105000\n").unwrap();
        fs::write(dir.join("fan1_input"), "1200\n").unwrap();
        fs::write(dir.join("in0_input"), "1200\n").unwrap();
        fs::write(dir.join("power1_input"), "15000000\n").unwrap();
        fs::write(dir.join("temp2_input"), "-273000\n").unwrap();
        let sensors = parse_hwmon_dir(&dir);
        assert_eq!(sensors.len(), 4, "{sensors:?}");
        let temp = sensors
            .iter()
            .find(|sensor| sensor.kind == SensorKind::Temperature)
            .unwrap();
        assert_eq!(temp.label, "Package id 0");
        assert!((temp.value - 45.0).abs() < f64::EPSILON);
        assert_eq!(temp.max, Some(100.0));
        assert_eq!(temp.critical, Some(105.0));
        assert_eq!(temp.unit, "°C");
        assert_eq!(
            sensors
                .iter()
                .find(|sensor| sensor.kind == SensorKind::Fan)
                .unwrap()
                .value,
            1200.0
        );
        assert!(
            (sensors
                .iter()
                .find(|sensor| sensor.kind == SensorKind::Voltage)
                .unwrap()
                .value
                - 1.2)
                .abs()
                < 1e-9
        );
        assert_eq!(
            sensors
                .iter()
                .find(|sensor| sensor.kind == SensorKind::Power)
                .unwrap()
                .value,
            15.0
        );
        assert_eq!(cpu_temperature(&sensors), Some(45.0));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn batteries_are_parsed() {
        let root = temp_dir("battery");
        let dir = root.join("BAT0");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("type"), "Battery\n").unwrap();
        fs::write(dir.join("status"), "Discharging\n").unwrap();
        fs::write(dir.join("capacity"), "73\n").unwrap();
        fs::write(dir.join("power_now"), "12500000\n").unwrap();
        fs::write(dir.join("energy_now"), "45000000\n").unwrap();
        fs::write(dir.join("energy_full"), "60000000\n").unwrap();
        fs::write(dir.join("manufacturer"), "LGC\n").unwrap();
        fs::write(dir.join("model_name"), "5B10W\n").unwrap();
        fs::write(dir.join("cycle_count"), "120\n").unwrap();
        let batteries = collect_batteries(&root);
        assert_eq!(batteries.len(), 1);
        let battery = &batteries[0];
        assert_eq!(battery.capacity_percent, Some(73));
        assert_eq!(battery.power_now_w, Some(12.5));
        assert_eq!(battery.energy_now_wh, Some(45.0));
        assert_eq!(battery.cycle_count, Some(120));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn block_devices_skip_pseudo_and_scale() {
        let root = temp_dir("block");
        let nvme = root.join("nvme0n1");
        fs::create_dir_all(nvme.join("queue")).unwrap();
        fs::create_dir_all(nvme.join("device")).unwrap();
        fs::write(nvme.join("size"), "2000000\n").unwrap();
        fs::write(nvme.join("queue/rotational"), "0\n").unwrap();
        fs::write(nvme.join("device/model"), "Samsung SSD 990 PRO\n").unwrap();
        let loop_device = root.join("loop0");
        fs::create_dir_all(&loop_device).unwrap();
        fs::write(loop_device.join("size"), "1000\n").unwrap();
        let devices = collect_block_devices(&root);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "nvme0n1");
        assert_eq!(devices[0].size_bytes, 1_024_000_000);
        assert_eq!(devices[0].rotational, Some(false));
        assert_eq!(devices[0].model.as_deref(), Some("Samsung SSD 990 PRO"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn partitions_mounts_and_busy_disk_flags() {
        let root = temp_dir("partitions");
        let usb = root.join("sdb");
        fs::create_dir_all(usb.join("queue")).unwrap();
        fs::create_dir_all(usb.join("sdb1")).unwrap();
        fs::write(usb.join("size"), "2000\n").unwrap();
        fs::write(usb.join("queue/rotational"), "1\n").unwrap();
        fs::write(usb.join("removable"), "1\n").unwrap();
        fs::write(usb.join("sdb1/partition"), "1\n").unwrap();
        fs::write(usb.join("sdb1/size"), "100\n").unwrap();
        let mounts = parse_mounts(
            "/dev/sdb1 /media/USB\\040disk vfat rw 0 0\n/dev/nvme0n1p1 /boot vfat rw 0 0\n",
        );
        let devices = collect_block_devices_with_mounts(&root, &mounts);
        assert_eq!(devices.len(), 2);
        let disk = devices.iter().find(|d| d.path == "/dev/sdb").unwrap();
        let part = devices.iter().find(|d| d.path == "/dev/sdb1").unwrap();
        assert_eq!(part.parent.as_deref(), Some("sdb"));
        assert_eq!(part.mountpoints, vec!["/media/USB disk"]);
        assert_eq!(part.fstype.as_deref(), Some("vfat"));
        assert!(disk.children_mounted);
        assert!(!part.children_mounted);
        assert!(!disk.is_system);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pci_uevent_and_gpu_fds_are_understood() {
        assert_eq!(
            parse_pci_uevent(
                "DRIVER=i915
PCI_CLASS=30000
PCI_SLOT_NAME=0000:00:02.0
"
            ),
            Some("0000:00:02.0".into())
        );
        assert_eq!(parse_pci_uevent("DRIVER=nvidia\n"), None);
    }

    #[test]
    fn process_socket_tables_are_filtered_and_decoded() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0000000000000000 100 0 0 10 0\n   1: 0100007F:0050 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000        0 99999 1 0000000000000000 100 0 0 10 0\n";
        let inodes = std::collections::HashSet::from([12_345u64]);
        let connections = parse_net_table(table, "tcp", &inodes);
        assert_eq!(connections.len(), 1);
        assert_eq!(connections[0].local, "127.0.0.1:8080");
        assert_eq!(connections[0].remote, "0.0.0.0:0");
        assert_eq!(connections[0].state, "LISTEN");
        assert_eq!(
            decode_socket_address("00000000000000000000000000000000:0050", true)
                .unwrap()
                .0,
            "::"
        );
    }

    #[test]
    fn systemctl_parsing() {
        let text = r#"
  accounts-daemon.service     loaded active running Accounts Service
  alsa-restore.service        loaded active exited  Save/Restore Sound Card State
● auditd.service              loaded failed failed  Audit daemon
  dbus.service                loaded active running D-Bus System Message Bus
"#;
        let services = parse_systemctl_units(text, ServiceScope::System);
        assert_eq!(services.len(), 4);
        assert_eq!(services[0].name, "accounts-daemon");
        assert_eq!(services[0].description, "Accounts Service");
        assert_eq!(services[2].active_state, "failed");
        assert_eq!(services[3].description, "D-Bus System Message Bus");
        let files = parse_systemctl_unit_files(
            "accounts-daemon.service enabled enabled\ndbus.service static -\n",
        );
        assert_eq!(
            files.get("accounts-daemon").map(String::as_str),
            Some("enabled")
        );
        assert_eq!(files.get("dbus").map(String::as_str), Some("static"));
    }

    #[test]
    fn pci_ids_resolves_vendor_and_device() {
        let text = "8086  Intel Corporation\n\t7d55  Meteor Lake-P [Intel Arc Graphics]\n10de  NVIDIA Corporation\n\t2901  GB202 [GeForce RTX 5090]\n";
        let map = parse_pci_ids(text);
        assert_eq!(
            map.get(&("8086".into(), "7d55".into())).map(String::as_str),
            Some("Meteor Lake-P [Intel Arc Graphics]")
        );
        assert_eq!(
            pci_display_name(&map, Some("0x10de"), Some("0x2901")).as_deref(),
            Some("NVIDIA Corporation GB202 [GeForce RTX 5090]")
        );
    }

    #[test]
    fn sysctl_read_write_list_and_validation() {
        let root = temp_dir("sysctl");
        fs::create_dir_all(root.join("kernel")).unwrap();
        fs::create_dir_all(root.join("vm")).unwrap();
        fs::write(root.join("kernel/hostname"), "arch\n").unwrap();
        fs::write(root.join("vm/swappiness"), "60\n").unwrap();
        assert_eq!(sysctl_read_at(&root, "kernel.hostname").unwrap(), "arch");
        sysctl_write_at(&root, "vm.swappiness", "10").unwrap();
        assert_eq!(sysctl_read_at(&root, "vm.swappiness").unwrap(), "10");
        let listed = sysctl_list_at(&root, "vm.");
        assert_eq!(
            listed,
            vec![("vm.swappiness".to_string(), "10".to_string())]
        );
        assert!(sysctl_read_at(&root, "../etc/passwd").is_err());
        assert!(sysctl_read_at(&root, "..").is_err());
        assert!(sysctl_write_at(&root, "vm.swappiness", "10\n20").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn nvidia_smi_parsing_and_pci_normalization() {
        let text = "Example GPU, 00000000:01:00.0, 12, 1234, 8188, 44.95, 20.50\n\
                    NVIDIA GeForce RTX 4090, 00000000:02:00.0, [N/A], [N/A], 24564, [N/A], [N/A]";
        let parsed = parse_nvidia_smi(text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0, "Example GPU");
        assert_eq!(parsed[0].1, "0000:01:00.0");
        assert_eq!(parsed[0].2.utilization_percent, Some(12.0));
        assert_eq!(parsed[0].2.memory_used_bytes, Some(1234 * 1024 * 1024));
        assert_eq!(parsed[0].2.memory_total_bytes, Some(8188 * 1024 * 1024));
        assert_eq!(parsed[0].2.temperature_c, Some(44.95));
        assert_eq!(parsed[0].2.power_w, Some(20.5));
        assert!(parsed[1].2.utilization_percent.is_none());
        assert_eq!(normalize_pci("00000000:01:00.0"), "0000:01:00.0");
        assert_eq!(normalize_pci("0000:01:00.0"), "0000:01:00.0");
    }

    #[test]
    fn sysfs_gpu_metrics() {
        let root = temp_dir("gpu");
        std::fs::write(root.join("gpu_busy_percent"), "42\n").unwrap();
        std::fs::write(root.join("mem_info_vram_used"), "2147483648\n").unwrap();
        std::fs::write(root.join("mem_info_vram_total"), "8589934592\n").unwrap();
        fs::create_dir_all(root.join("hwmon/hwmon0")).unwrap();
        std::fs::write(root.join("hwmon/hwmon0/temp1_input"), "55000\n").unwrap();
        std::fs::write(root.join("hwmon/hwmon0/power1_average"), "20000000\n").unwrap();
        let metrics = read_sysfs_gpu_metrics(&root);
        assert_eq!(metrics.utilization_percent, Some(42.0));
        assert_eq!(metrics.memory_used_bytes, Some(2 * 1024 * 1024 * 1024));
        assert_eq!(metrics.memory_total_bytes, Some(8 * 1024 * 1024 * 1024));
        assert_eq!(metrics.temperature_c, Some(55.0));
        assert_eq!(metrics.power_w, Some(20.0));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn chassis_labels_are_human() {
        assert_eq!(chassis_label("10").as_deref(), Some("Notebook (10)"));
        assert_eq!(chassis_label("oops"), None);
    }
}

/// Parse /proc/diskstats into cumulative per-device counters.
pub fn parse_diskstats(text: &str) -> HashMap<String, DiskIo> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 10 {
            continue;
        }
        let name = fields[2].to_string();
        let read_ops = fields[3].parse::<u64>().unwrap_or(0);
        let read_sectors = fields[5].parse::<u64>().unwrap_or(0);
        let write_ops = fields[7].parse::<u64>().unwrap_or(0);
        let write_sectors = fields[9].parse::<u64>().unwrap_or(0);
        out.insert(
            name,
            DiskIo {
                read_bytes: read_sectors.saturating_mul(512),
                write_bytes: write_sectors.saturating_mul(512),
                read_ops,
                write_ops,
            },
        );
    }
    out
}

pub fn disk_io_stats() -> HashMap<String, DiskIo> {
    fs::read_to_string("/proc/diskstats")
        .map(|text| parse_diskstats(&text))
        .unwrap_or_default()
}

pub fn disk_io_key(device: &str) -> Option<String> {
    let path = Path::new(device);
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    resolved
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
}

fn read_temperature_dir(dir: &Path) -> Option<f64> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("temp") || !name.ends_with("_input") {
            continue;
        }
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        let Ok(value) = text.trim().parse::<f64>() else {
            continue;
        };
        let celsius = value / 1000.0;
        if (-50.0..=200.0).contains(&celsius) {
            return Some(celsius);
        }
    }
    None
}

fn whole_disk_name(name: &str) -> String {
    let base = Path::new("/sys/class/block").join(name);
    if base.join("partition").exists()
        && let Ok(path) = fs::canonicalize(&base)
        && let Some(parent) = path.parent().and_then(Path::file_name)
    {
        return parent.to_string_lossy().into_owned();
    }
    // nvme0n1p2 / mmcblk0p1 / sda2 -> whole device.
    if let Some((prefix, suffix)) = name.rsplit_once('p')
        && !prefix.is_empty()
        && suffix.chars().all(|ch| ch.is_ascii_digit())
        && (name.starts_with("nvme") || name.starts_with("mmcblk"))
    {
        return prefix.to_string();
    }
    let trimmed = name.trim_end_matches(|ch: char| ch.is_ascii_digit());
    if trimmed.len() >= 3
        && (name.starts_with("sd") || name.starts_with("vd") || name.starts_with("hd"))
    {
        return trimmed.to_string();
    }
    name.to_string()
}

fn block_temperature(name: &str, depth: usize) -> Option<f64> {
    if depth > 3 {
        return None;
    }
    let base = Path::new("/sys/class/block").join(name);
    for sub in ["device/hwmon", "hwmon"] {
        if let Ok(entries) = fs::read_dir(base.join(sub)) {
            for entry in entries.flatten() {
                if let Some(temp) = read_temperature_dir(&entry.path()) {
                    return Some(temp);
                }
            }
        }
    }
    // Device-mapper: inspect underlying slaves first.
    if let Ok(entries) = fs::read_dir(base.join("slaves")) {
        for entry in entries.flatten() {
            let slave = entry.file_name().to_string_lossy().into_owned();
            if let Some(temp) = block_temperature(&slave, depth + 1) {
                return Some(temp);
            }
        }
    }
    let whole = whole_disk_name(name);
    if whole != name
        && let Some(temp) = block_temperature(&whole, depth + 1)
    {
        return Some(temp);
    }
    // NVMe controller hwmon (nvme0n1 -> nvme0).
    if let Some(controller) = nvme_controller(&whole)
        && let Ok(entries) = fs::read_dir(Path::new("/sys/class/nvme").join(&controller))
    {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with("hwmon")
                && let Some(temp) = read_temperature_dir(&entry.path())
            {
                return Some(temp);
            }
        }
    }
    // drivetemp and other hwmon devices expose a symlink to the block device.
    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        for entry in entries.flatten() {
            let device = entry.path().join("device");
            let Ok(target) = fs::canonicalize(&device) else {
                continue;
            };
            let target = target.to_string_lossy();
            if (target.contains(&whole) || target.contains(name))
                && let Some(temp) = read_temperature_dir(&entry.path())
            {
                return Some(temp);
            }
        }
    }
    None
}

fn nvme_controller(name: &str) -> Option<String> {
    let rest = name.strip_prefix("nvme")?;
    let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    Some(format!("nvme{digits}"))
}

pub fn disk_temperature(device: &str) -> Option<f64> {
    let name = disk_io_key(device)?;
    block_temperature(&name, 0)
}

pub fn collect_network_usage(prev: &mut HashMap<String, (u64, u64, Instant)>) -> Vec<NetworkUsage> {
    let sudo = Command::new("sudo")
        .args(["-n", "ss", "-H", "-tinup"])
        .output();
    let output = match sudo {
        Ok(output) if output.status.success() && !output.stdout.is_empty() => output,
        _ => match Command::new("ss").args(["-H", "-tinup"]).output() {
            Ok(output) => output,
            Err(_) => {
                prev.clear();
                return Vec::new();
            }
        },
    };
    let mut parsed = parse_ss_usage(&String::from_utf8_lossy(&output.stdout));
    let now = Instant::now();
    let mut next = HashMap::new();
    for usage in &mut parsed {
        let key = format!(
            "{}|{}|{}|{}",
            usage.pid, usage.protocol, usage.local, usage.remote
        );
        if let Some((sent, received, at)) = prev.get(&key) {
            let elapsed = now.duration_since(*at).as_secs_f64().max(0.001);
            usage.send_rate = usage.bytes_sent.saturating_sub(*sent) as f64 / elapsed;
            usage.recv_rate = usage.bytes_received.saturating_sub(*received) as f64 / elapsed;
        }
        next.insert(key, (usage.bytes_sent, usage.bytes_received, now));
    }
    *prev = next;
    parsed.truncate(500);
    parsed
}

pub fn parse_ss_usage(text: &str) -> Vec<NetworkUsage> {
    let mut out = Vec::new();
    let mut pending: Option<NetworkUsage> = None;
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            if let Some(usage) = pending.as_mut() {
                if let Some(value) = parse_ss_counter(line, "bytes_sent:") {
                    usage.bytes_sent = value;
                }
                if let Some(value) = parse_ss_counter(line, "bytes_received:") {
                    usage.bytes_received = value;
                }
            }
            continue;
        }
        if let Some(usage) = pending.take() {
            out.push(usage);
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let (protocol, offset) = if tokens
            .first()
            .is_some_and(|token| matches!(*token, "tcp" | "udp"))
        {
            (tokens[0], 1)
        } else {
            ("tcp", 0)
        };
        if tokens.len() < offset + 5 {
            continue;
        }
        let Some((pid, process)) = parse_ss_process(line) else {
            continue;
        };
        let (local, local_port) = parse_ss_endpoint(tokens[offset + 3]);
        let (remote, remote_port) = parse_ss_endpoint(tokens[offset + 4]);
        let (remote_ip, _) = parse_ss_endpoint(tokens[offset + 4]);
        pending = Some(NetworkUsage {
            pid,
            process,
            protocol: protocol.to_string(),
            local,
            local_port,
            remote,
            remote_ip,
            remote_port,
            state: tokens[offset].to_string(),
            bytes_sent: 0,
            bytes_received: 0,
            send_rate: 0.0,
            recv_rate: 0.0,
        });
    }
    if let Some(usage) = pending {
        out.push(usage);
    }
    out
}

fn parse_ss_process(line: &str) -> Option<(u32, String)> {
    let start = line.find("users:(")?;
    let rest = &line[start + 7..];
    let pid_pos = rest.find("pid=")?;
    let digits: String = rest[pid_pos + 4..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    let pid = digits.parse::<u32>().ok()?;
    let name_start = rest.find("(\"")? + 2;
    let name_end = rest[name_start..].find('"')?;
    let process = rest[name_start..name_start + name_end].to_string();
    Some((pid, process))
}

fn parse_ss_endpoint(value: &str) -> (String, u16) {
    let (address, port) = value.rsplit_once(':').unwrap_or((value, "0"));
    let address = address
        .trim_matches(|ch| ch == '[' || ch == ']')
        .split('%')
        .next()
        .unwrap_or(address);
    let port = port.parse::<u16>().unwrap_or(0);
    (address.to_string(), port)
}

fn parse_ss_counter(line: &str, key: &str) -> Option<u64> {
    let start = line.find(key)? + key.len();
    let digits: String = line[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod disk_io_tests {
    use super::*;

    #[test]
    fn ss_output_parses_process_endpoints_and_counters() {
        let text = r#"tcp ESTAB 0 0 127.0.0.1:54724 127.0.0.1:57343 users:(("app",pid=1071242,fd=135))
	 bbr rtt:1/2 bytes_sent:1294 bytes_received:107669
udp ESTAB 0 0 192.0.2.161%wlan0:68 192.0.2.1:67 users:(("dhcp",pid=42,fd=3))
"#;
        let parsed = parse_ss_usage(text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].pid, 1071242);
        assert_eq!(parsed[0].process, "app");
        assert_eq!(parsed[0].local_port, 54724);
        assert_eq!(parsed[0].remote_port, 57343);
        assert_eq!(parsed[0].bytes_sent, 1294);
        assert_eq!(parsed[0].bytes_received, 107669);
        assert_eq!(parsed[1].protocol, "udp");
        assert_eq!(parsed[1].pid, 42);
        assert_eq!(parsed[1].local_port, 68);
        assert_eq!(parsed[1].remote_port, 67);
    }

    #[test]
    fn diskstats_counters_are_parsed_in_sectors_and_ops() {
        let text = "   8       0 sda 100 0 2000 0 300 0 4000 0 0 0 0\n";
        let stats = parse_diskstats(text);
        let sda = stats.get("sda").unwrap();
        assert_eq!(sda.read_ops, 100);
        assert_eq!(sda.write_ops, 300);
        assert_eq!(sda.read_bytes, 2000 * 512);
        assert_eq!(sda.write_bytes, 4000 * 512);
    }
}
