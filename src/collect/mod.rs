//! Collect OS state into a [\`Snapshot\`].
//!
//! Cross-platform facts come from \`sysinfo\`; Linux adds hwmon sensors,
//! DMI/GPU inventory, systemd units and per-process nice values.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use sysinfo::{
    Components, CpuRefreshKind, Disks, MemoryRefreshKind, Networks, ProcessRefreshKind,
    ProcessesToUpdate, RefreshKind, System, UpdateKind, Users,
};

use crate::error::{Error, Result};
use crate::i18n::{Lang, tr};
use crate::model::*;
use crate::timefmt;
use crate::util::{self, ProcessSort};

#[cfg(not(target_os = "linux"))]
mod generic;
#[cfg(target_os = "linux")]
pub(crate) mod linux;

#[cfg(not(target_os = "linux"))]
use generic as platform;
#[cfg(target_os = "linux")]
use linux as platform;

/// Totals captured for the previous network sample.
type NetTotals = HashMap<String, (u64, u64)>;

/// Cumulative block-device counters used to derive per-second rates.
#[derive(Debug, Clone, Copy, Default)]
pub struct DiskIo {
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub read_ops: u64,
    pub write_ops: u64,
}

/// Cached systemd service list; querying costs a fork.
#[derive(Debug, Clone)]
pub struct ServiceCache {
    pub fetched_at: Instant,
    pub items: Vec<ServiceInfo>,
}

/// What to include in a collection round.
#[derive(Debug, Clone)]
pub struct CollectOptions {
    pub processes: bool,
    pub services: bool,
    pub include_kernel_threads: bool,
    pub process_limit: usize,
    /// Language used for warning messages.
    pub lang: Lang,
}

impl Default for CollectOptions {
    fn default() -> Self {
        Self {
            processes: true,
            services: true,
            include_kernel_threads: true,
            process_limit: 2_000,
            lang: Lang::Zh,
        }
    }
}

impl CollectOptions {
    pub fn from_config(config: &crate::config::Config) -> Self {
        Self {
            processes: true,
            services: true,
            include_kernel_threads: config.show_kernel_threads,
            process_limit: config.process_limit,
            lang: config.lang(),
        }
    }
}

/// Stateful sampler. Reuse one collector so rates are meaningful.
pub struct Collector {
    system: System,
    networks: Option<Networks>,
    disks: Option<Disks>,
    users: Option<Users>,
    components: Option<Components>,
    service_cache: Option<ServiceCache>,
    hardware: Option<HardwareInfo>,
    last_net: Option<(Instant, NetTotals)>,
    net_usage_prev: HashMap<String, (u64, u64, Instant)>,
    last_disk: Option<(Instant, HashMap<String, DiskIo>)>,
    focus_cache: Option<(Instant, Option<FocusInfo>)>,
    sensor_cache: Option<(Instant, Vec<Sensor>)>,
    gpu_cache_at: Option<Instant>,
    block_cache_at: Option<Instant>,
}

impl std::fmt::Debug for Collector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Collector")
            .field("processes", &self.system.processes().len())
            .field("services_cached", &self.service_cache.is_some())
            .finish()
    }
}

impl Collector {
    pub fn new() -> Result<Self> {
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything())
                .with_processes(process_refresh_kind()),
        )
        .map_err(|error| Error::Collect(error.to_string()))?;
        let mut collector = Self {
            system,
            networks: Networks::new_with_refreshed_list().ok(),
            disks: Disks::new_with_refreshed_list().ok(),
            users: Users::new_with_refreshed_list().ok(),
            components: Components::new_with_refreshed_list().ok(),
            service_cache: None,
            hardware: None,
            last_net: None,
            net_usage_prev: HashMap::new(),
            last_disk: None,
            focus_cache: None,
            sensor_cache: None,
            gpu_cache_at: None,
            block_cache_at: None,
        };
        collector.system.refresh_all();
        collector.refresh_networks();
        Ok(collector)
    }

    /// Force the next collection to re-query systemd.
    pub fn invalidate_services(&mut self) {
        self.service_cache = None;
    }

    fn refresh_networks(&mut self) {
        if let Some(networks) = self.networks.as_mut() {
            networks.refresh(true);
            let totals = networks
                .iter()
                .map(|(name, data)| {
                    (
                        name.to_string_lossy().into_owned(),
                        (data.total_received(), data.total_transmitted()),
                    )
                })
                .collect();
            self.last_net = Some((Instant::now(), totals));
        }
    }

    fn refresh_processes(&mut self) {
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            process_refresh_kind(),
        );
    }

    /// Sample twice with a short pause so the first snapshot has CPU/network rates.
    pub fn warm_up(&mut self) {
        self.system.refresh_cpu_all();
        self.refresh_processes();
        self.refresh_networks();
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.max(Duration::from_millis(200)));
        self.system.refresh_cpu_all();
        self.refresh_processes();
    }

    /// Collect one snapshot.
    pub fn collect(&mut self, options: &CollectOptions) -> Snapshot {
        self.system.refresh_cpu_all();
        self.system.refresh_memory();
        if options.processes {
            self.refresh_processes();
        }
        if let Some(networks) = self.networks.as_mut() {
            networks.refresh(true);
        }
        if let Some(disks) = self.disks.as_mut() {
            disks.refresh(true);
        }

        let mut snap = Snapshot::new();
        snap.uptime_secs = System::uptime().unwrap_or(0);
        snap.host = self.host_info();
        snap.cpu = self.cpu_info();
        snap.memory = self.memory_info();
        snap.load = self.load_info();
        snap.disks = self.disk_info();
        snap.networks = self.network_info();
        snap.network_usage = platform::collect_network_usage(&mut self.net_usage_prev);
        if options.processes {
            snap.processes = self.process_info(options);
            snap.windows = platform::window_map();
        }
        let sensors_fresh = self
            .sensor_cache
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(3));
        if sensors_fresh {
            snap.sensors = self
                .sensor_cache
                .as_ref()
                .map(|(_, sensors)| sensors.clone())
                .unwrap_or_default();
        } else {
            let sensors = platform::collect_sensors(&mut self.components);
            self.sensor_cache = Some((Instant::now(), sensors.clone()));
            snap.sensors = sensors;
        }

        platform::apply_host(&mut snap.host);
        platform::apply_cpu(&mut snap.cpu);
        platform::apply_memory(&mut snap.memory);
        snap.cpu.temperature_c = platform::cpu_temperature(&snap.sensors);
        snap.focus = self.focus_info();

        if snap.load.runnable == 0 {
            snap.load.runnable = snap
                .processes
                .iter()
                .filter(|process| process.status.starts_with("run"))
                .count();
        }
        if snap.load.total_threads == 0 {
            snap.load.total_threads = snap.thread_count();
        }

        if options.services {
            let (services, warnings) =
                platform::collect_services(&mut self.service_cache, Duration::from_secs(15));
            snap.services = services;
            for warning in warnings {
                snap.warn(format!(
                    "{}: {warning}",
                    tr(
                        options.lang,
                        "systemd 服务不可用",
                        "systemd services unavailable"
                    )
                ));
            }
        }

        if self.hardware.is_none() {
            self.hardware = Some(platform::collect_hardware());
        }
        let refresh_gpus = self
            .gpu_cache_at
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(3));
        let refresh_blocks = self
            .block_cache_at
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(2));
        if let Some(hardware) = self.hardware.as_mut() {
            platform::refresh_batteries(hardware);
            if refresh_gpus {
                platform::refresh_gpus(hardware);
            }
            if refresh_blocks {
                platform::refresh_block_devices(hardware);
            }
            snap.hardware = hardware.clone();
        }
        if refresh_gpus {
            self.gpu_cache_at = Some(Instant::now());
        }
        if refresh_blocks {
            self.block_cache_at = Some(Instant::now());
        }

        if self.networks.is_none() {
            snap.warn(tr(
                options.lang,
                "无法枚举网络接口",
                "Cannot enumerate network interfaces",
            ));
        }
        if self.disks.is_none() {
            snap.warn(tr(options.lang, "无法枚举磁盘", "Cannot enumerate disks"));
        }
        if options.processes && snap.processes.is_empty() {
            snap.warn(tr(
                options.lang,
                "无法读取进程列表（可能需要更高权限）",
                "Cannot read the process list (higher privileges may be required)",
            ));
        }

        snap.generated_at = timefmt::now();
        snap
    }

    fn focus_info(&mut self) -> Option<FocusInfo> {
        let stale = self
            .focus_cache
            .as_ref()
            .map(|(at, _)| at.elapsed() >= Duration::from_secs(2))
            .unwrap_or(true);
        if stale {
            self.focus_cache = Some((Instant::now(), crate::focus::detect()));
        }
        self.focus_cache
            .as_ref()
            .and_then(|(_, focus)| focus.clone())
    }

    fn host_info(&self) -> HostInfo {
        let boot_time = System::boot_time().map(|value| value as i64).unwrap_or(0);
        HostInfo {
            hostname: System::host_name().unwrap_or_else(|_| "unknown".into()),
            os_name: System::name().unwrap_or_else(|_| std::env::consts::OS.into()),
            os_version: System::long_os_version()
                .or_else(|_| System::os_version())
                .unwrap_or_default(),
            kernel: System::kernel_version().unwrap_or_default(),
            arch: System::cpu_arch(),
            user: env_first(&["USER", "LOGNAME", "USERNAME"]).unwrap_or_else(|| "unknown".into()),
            shell: env_first(&["SHELL", "COMSPEC"]).unwrap_or_default(),
            desktop: env_first(&[
                "XDG_CURRENT_DESKTOP",
                "XDG_SESSION_DESKTOP",
                "DESKTOP_SESSION",
                "WAYLAND_DISPLAY",
            ])
            .unwrap_or_default(),
            distribution: System::distribution_id(),
            timezone: timefmt::timezone_label(),
            boot_time,
        }
    }

    fn cpu_info(&self) -> CpuInfo {
        let cpus = self.system.cpus();
        let logical = cpus.len().max(1);
        let frequency = if cpus.is_empty() {
            0
        } else {
            cpus.iter().map(|cpu| cpu.frequency()).sum::<u64>() / logical as u64
        };
        let model = cpus
            .first()
            .map(|cpu| cpu.brand().trim().to_string())
            .filter(|brand| !brand.is_empty())
            .unwrap_or_default();
        let per_core = cpus
            .iter()
            .enumerate()
            .map(|(id, cpu)| CoreInfo {
                id,
                usage_percent: util::finite(cpu.usage()),
                frequency_mhz: cpu.frequency(),
            })
            .collect();
        CpuInfo {
            model,
            vendor: cpus
                .first()
                .map(|cpu| cpu.vendor_id().trim().to_string())
                .unwrap_or_default(),
            physical_cores: System::physical_core_count().unwrap_or(logical),
            logical_cores: logical,
            usage_percent: util::finite(self.system.global_cpu_usage()),
            frequency_mhz: frequency,
            per_core,
            ..Default::default()
        }
    }

    fn memory_info(&self) -> MemoryInfo {
        MemoryInfo {
            total_bytes: self.system.total_memory(),
            used_bytes: self.system.used_memory(),
            available_bytes: self.system.available_memory(),
            free_bytes: self.system.free_memory(),
            swap_total_bytes: self.system.total_swap(),
            swap_used_bytes: self.system.used_swap(),
            swap_free_bytes: self.system.free_swap(),
            ..Default::default()
        }
    }

    fn load_info(&self) -> LoadInfo {
        let load = System::load_average().unwrap_or(sysinfo::LoadAvg {
            one: 0.0,
            five: 0.0,
            fifteen: 0.0,
        });
        let (runnable, total_threads) = platform::load_counters();
        LoadInfo {
            one: load.one,
            five: load.five,
            fifteen: load.fifteen,
            runnable,
            total_threads,
        }
    }

    fn disk_info(&mut self) -> Vec<DiskInfo> {
        let Some(disks) = self.disks.as_ref() else {
            return Vec::new();
        };
        let now = Instant::now();
        let stats = platform::disk_io_stats();
        let (previous_at, previous) = self.last_disk.take().unwrap_or((now, HashMap::new()));
        let elapsed = now.duration_since(previous_at).as_secs_f64();
        let rates = |current: DiskIo, previous: DiskIo| {
            if elapsed <= 0.0 {
                return (0.0, 0.0, 0.0, 0.0);
            }
            let rate =
                |current: u64, previous: u64| current.saturating_sub(previous) as f64 / elapsed;
            (
                rate(current.read_bytes, previous.read_bytes),
                rate(current.write_bytes, previous.write_bytes),
                rate(current.read_ops, previous.read_ops),
                rate(current.write_ops, previous.write_ops),
            )
        };
        let mut out: Vec<DiskInfo> = disks
            .iter()
            .filter(|disk| disk.total_space() > 0)
            .map(|disk| {
                let total = disk.total_space();
                let available = disk.available_space().min(total);
                let name = {
                    let name = disk.name().to_string_lossy().into_owned();
                    if name.is_empty() {
                        disk.mount_point().display().to_string()
                    } else {
                        name
                    }
                };
                let key = platform::disk_io_key(&name);
                let current = key
                    .as_ref()
                    .and_then(|key| stats.get(key))
                    .copied()
                    .unwrap_or_default();
                let previous = key
                    .as_ref()
                    .and_then(|key| previous.get(key))
                    .copied()
                    .unwrap_or_default();
                let (read_rate, write_rate, read_iops, write_iops) = rates(current, previous);
                DiskInfo {
                    name: name.clone(),
                    mount_point: disk.mount_point().display().to_string(),
                    fs: disk.file_system().to_string_lossy().into_owned(),
                    kind: disk.kind().to_string(),
                    total_bytes: total,
                    used_bytes: total.saturating_sub(available),
                    available_bytes: available,
                    removable: disk.is_removable(),
                    read_only: disk.is_read_only(),
                    read_bytes_per_sec: read_rate,
                    write_bytes_per_sec: write_rate,
                    read_ops_per_sec: read_iops,
                    write_ops_per_sec: write_iops,
                    temperature_c: platform::disk_temperature(&name),
                }
            })
            .collect();
        self.last_disk = Some((now, stats));
        out.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
        out
    }

    fn network_info(&mut self) -> Vec<NetInfo> {
        let Some(networks) = self.networks.as_ref() else {
            return Vec::new();
        };
        let now = Instant::now();
        let (previous_at, previous) = self.last_net.take().unwrap_or((now, HashMap::new()));
        let elapsed = now.duration_since(previous_at).as_secs_f64();
        let mut totals = HashMap::with_capacity(networks.len());
        let mut out = Vec::with_capacity(networks.len());

        for (name, data) in networks.iter() {
            let name = name.to_string_lossy().into_owned();
            let rx = data.total_received();
            let tx = data.total_transmitted();
            totals.insert(name.clone(), (rx, tx));
            let (previous_rx, previous_tx) = previous.get(&name).copied().unwrap_or((rx, tx));
            let rate = |current: u64, previous: u64| {
                if elapsed > 0.0 {
                    current.saturating_sub(previous) as f64 / elapsed
                } else {
                    0.0
                }
            };
            out.push(NetInfo {
                name,
                mac: data.mac_address().to_string(),
                addresses: data.ip_networks().iter().map(ToString::to_string).collect(),
                received_bytes: rx,
                transmitted_bytes: tx,
                received_per_sec: rate(rx, previous_rx),
                transmitted_per_sec: rate(tx, previous_tx),
                packets_received: data.total_packets_received(),
                packets_transmitted: data.total_packets_transmitted(),
                errors_received: data.total_errors_on_received(),
                errors_transmitted: data.total_errors_on_transmitted(),
                mtu: data.mtu(),
                speed_mbps: data.receive_link_speed().map(|bps| bps / 1_000_000),
                state: data.operational_state().to_string(),
            });
        }
        self.last_net = Some((now, totals));
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    fn process_info(&self, options: &CollectOptions) -> Vec<ProcessInfo> {
        let users = self.users.as_ref();
        let mut out = Vec::with_capacity(self.system.processes().len());
        for (pid, process) in self.system.processes() {
            let args: Vec<String> = process
                .cmd()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let cmd = util::redact_command_line(&args.join(" "));
            let exe = process.exe().map(|path| path.display().to_string());
            let kernel_thread = cmd.is_empty() && exe.is_none();
            if kernel_thread && !options.include_kernel_threads {
                continue;
            }
            let user = users.and_then(|users| {
                process
                    .user_id()
                    .and_then(|uid| users.get_user_by_id(uid))
                    .map(|user| user.name().to_string())
            });
            let (nice, threads) = platform::proc_details(pid.as_u32());
            let disk = process.disk_usage();
            out.push(ProcessInfo {
                pid: pid.as_u32(),
                parent_pid: process.parent().map(|parent| parent.as_u32()),
                name: process.name().to_string_lossy().into_owned(),
                exe,
                cmd,
                user,
                status: format!("{:?}", process.status()).to_lowercase(),
                cpu_percent: util::finite(process.cpu_usage()),
                memory_bytes: process.memory(),
                virtual_memory_bytes: process.virtual_memory(),
                start_time: process.start_time() as i64,
                run_time_secs: process.run_time(),
                nice,
                threads,
                disk_read_bytes: disk.read_bytes,
                disk_write_bytes: disk.written_bytes,
                cwd: process.cwd().map(|path| path.display().to_string()),
            });
        }
        util::sort_processes(&mut out, ProcessSort::Cpu, true);
        out.truncate(options.process_limit.max(1));
        out
    }
}

fn process_refresh_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing()
        .with_cpu()
        .with_memory()
        .with_disk_usage()
        .with_user(UpdateKind::OnlyIfNotSet)
        .with_exe(UpdateKind::OnlyIfNotSet)
        .with_cmd(UpdateKind::OnlyIfNotSet)
        .with_cwd(UpdateKind::OnlyIfNotSet)
        .without_tasks()
}

fn env_first(keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|key| std::env::var(key).ok())
        .map(|value| value.trim().to_string())
        .find(|value| !value.is_empty())
}

/// Best-effort TCP/UDP sockets owned by one process. Used by locked panels.
pub fn process_connections(pid: u32) -> Vec<ProcessConnection> {
    platform::process_connections(pid)
}

/// PCI addresses of GPUs this process has opened a DRM node for.
pub fn process_gpu_pci(pid: u32) -> Vec<String> {
    platform::process_gpu_pci(pid)
}

/// Create, warm up and sample once (used by the CLI and API).
pub fn snapshot_once(options: &CollectOptions) -> Result<Snapshot> {
    let mut collector = Collector::new()?;
    collector.warm_up();
    Ok(collector.collect(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collector_produces_plausible_snapshot() {
        let mut collector = Collector::new().expect("collector");
        collector.warm_up();
        let options = CollectOptions {
            services: false,
            process_limit: 100,
            ..Default::default()
        };
        let snapshot = collector.collect(&options);
        assert!(snapshot.uptime_secs > 0);
        assert!(!snapshot.host.hostname.is_empty());
        assert!(snapshot.cpu.logical_cores >= 1);
        assert_eq!(snapshot.cpu.per_core.len(), snapshot.cpu.logical_cores);
        assert!(snapshot.memory.total_bytes > 0);
        assert!(snapshot.processes.len() <= 100);
        assert!(
            snapshot
                .processes
                .iter()
                .any(|p| p.pid == std::process::id())
        );
        assert!(
            snapshot.networks.iter().any(|network| network.name == "lo")
                || !snapshot.networks.is_empty()
        );
        for network in &snapshot.networks {
            assert!(network.received_per_sec.is_finite());
        }
        let again = collector.collect(&options);
        assert!(again.generated_at >= snapshot.generated_at);
    }

    #[test]
    fn kernel_thread_filter_and_limit_work() {
        let mut collector = Collector::new().expect("collector");
        let snapshot = collector.collect(&CollectOptions {
            processes: true,
            services: false,
            include_kernel_threads: false,
            process_limit: 5,
            lang: Lang::En,
        });
        assert!(snapshot.processes.len() <= 5);
        assert!(
            snapshot
                .processes
                .iter()
                .all(|process| !(process.cmd.is_empty() && process.exe.is_none()))
        );
    }
}
