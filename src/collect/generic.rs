//! Fallback collectors for macOS and Windows.

use std::time::Duration;

use sysinfo::{Components, Motherboard, Product};

use crate::collect::ServiceCache;
use crate::model::*;

pub fn apply_host(_host: &mut HostInfo) {}
pub fn apply_cpu(_cpu: &mut CpuInfo) {}
pub fn apply_memory(_memory: &mut MemoryInfo) {}

pub fn load_counters() -> (usize, usize) {
    (0, 0)
}

pub fn proc_details(_pid: u32) -> (Option<i32>, Option<usize>) {
    (None, None)
}

pub fn collect_sensors(components: &mut Option<Components>) -> Vec<Sensor> {
    if components.is_none() {
        *components = Components::new_with_refreshed_list().ok();
    }
    let Some(components) = components.as_mut() else {
        return Vec::new();
    };
    components.refresh(false);
    components
        .iter()
        .enumerate()
        .filter_map(|(index, component)| {
            let value = component.temperature()?;
            let label = component.label().trim();
            Some(Sensor {
                id: component
                    .id()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("component{index}")),
                label: if label.is_empty() {
                    format!("Sensor {index}")
                } else {
                    label.to_string()
                },
                kind: SensorKind::Temperature,
                value: value as f64,
                unit: "°C".to_string(),
                min: None,
                max: component.max().map(|value| value as f64),
                critical: component.critical().map(|value| value as f64),
                source: "sysinfo".to_string(),
            })
        })
        .collect()
}

pub fn cpu_temperature(sensors: &[Sensor]) -> Option<f32> {
    sensors
        .iter()
        .filter(|sensor| sensor.kind == SensorKind::Temperature)
        .map(|sensor| sensor.value as f32)
        .fold(None, |acc: Option<f32>, value| {
            Some(acc.map_or(value, |current| current.max(value)))
        })
}

pub fn collect_hardware() -> HardwareInfo {
    let mut hardware = HardwareInfo::default();
    if let Ok(motherboard) = Motherboard::new() {
        hardware.board = motherboard.name();
        hardware.board_vendor = motherboard.vendor_name();
        if hardware.product.is_none() {
            hardware.product = motherboard.version();
        }
    }
    if let Ok(product) = Product::name() {
        hardware.product = Some(product);
    }
    if let Ok(vendor) = Product::vendor_name() {
        hardware.vendor = Some(vendor);
    }
    hardware
}

pub fn refresh_batteries(_hardware: &mut HardwareInfo) {}

pub fn refresh_gpus(_hardware: &mut HardwareInfo) {}

pub fn refresh_block_devices(_hardware: &mut HardwareInfo) {}

pub fn window_map() -> std::collections::HashMap<u32, crate::model::WindowInfo> {
    std::collections::HashMap::new()
}

pub fn process_connections(_pid: u32) -> Vec<crate::model::ProcessConnection> {
    Vec::new()
}

pub fn process_gpu_pci(_pid: u32) -> Vec<String> {
    Vec::new()
}

pub fn collect_services(
    _cache: &mut Option<ServiceCache>,
    _ttl: Duration,
) -> (Vec<ServiceInfo>, Vec<String>) {
    (Vec::new(), Vec::new())
}

pub fn disk_io_stats() -> std::collections::HashMap<String, super::DiskIo> {
    std::collections::HashMap::new()
}

pub fn disk_io_key(device: &str) -> Option<String> {
    std::path::Path::new(device)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
}

pub fn disk_temperature(_device: &str) -> Option<f64> {
    None
}

pub fn collect_network_usage(
    _prev: &mut std::collections::HashMap<String, (u64, u64, std::time::Instant)>,
) -> Vec<crate::model::NetworkUsage> {
    Vec::new()
}
