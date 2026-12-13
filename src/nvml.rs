//! Optional NVIDIA NVML metrics loaded dynamically.
//!
//! Avoids spawning nvidia-smi and does not link against the NVIDIA library at
//! build time, so non-NVIDIA systems still build and run. If libnvidia-ml is
//! absent or initialization fails, callers get an empty list and fall back to
//! sysfs data.

#[derive(Debug, Clone, Default)]
pub struct NvmlGpu {
    pub name: String,
    pub pci: String,
    pub utilization_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<f32>,
    pub power_w: Option<f32>,
}

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};

    use super::NvmlGpu;

    type Device = *mut c_void;
    type Init = unsafe extern "C" fn() -> c_int;
    type Shutdown = unsafe extern "C" fn() -> c_int;
    type HandleByPci = unsafe extern "C" fn(*const c_char, *mut Device) -> c_int;
    type GetName = unsafe extern "C" fn(Device, *mut c_char, c_uint) -> c_int;
    type GetUtilization = unsafe extern "C" fn(Device, *mut Utilization) -> c_int;
    type GetMemory = unsafe extern "C" fn(Device, *mut Memory) -> c_int;
    type GetTemperature = unsafe extern "C" fn(Device, c_uint, *mut c_uint) -> c_int;
    type GetPower = unsafe extern "C" fn(Device, *mut c_uint) -> c_int;

    #[repr(C)]
    #[derive(Default)]
    struct Utilization {
        gpu: c_uint,
        memory: c_uint,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Memory {
        total: u64,
        free: u64,
        used: u64,
    }

    pub fn collect(pci_addresses: &[String]) -> Vec<NvmlGpu> {
        if pci_addresses.is_empty() {
            return Vec::new();
        }
        let Ok(library) = CString::new("libnvidia-ml.so.1") else {
            return Vec::new();
        };
        let handle = unsafe { libc::dlopen(library.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if handle.is_null() {
            return Vec::new();
        }
        let load = |name: &CStr| unsafe {
            let symbol = libc::dlsym(handle, name.as_ptr());
            if symbol.is_null() { None } else { Some(symbol) }
        };
        let init: Option<Init> =
            load(c"nvmlInit_v2").map(|symbol| unsafe { std::mem::transmute(symbol) });
        let shutdown: Option<Shutdown> =
            load(c"nvmlShutdown").map(|symbol| unsafe { std::mem::transmute(symbol) });
        let by_pci: Option<HandleByPci> = load(c"nvmlDeviceGetHandleByPciBusId_v2")
            .map(|symbol| unsafe { std::mem::transmute(symbol) });
        let get_name: Option<GetName> =
            load(c"nvmlDeviceGetName").map(|symbol| unsafe { std::mem::transmute(symbol) });
        let get_util: Option<GetUtilization> = load(c"nvmlDeviceGetUtilizationRates")
            .map(|symbol| unsafe { std::mem::transmute(symbol) });
        let get_memory: Option<GetMemory> =
            load(c"nvmlDeviceGetMemoryInfo").map(|symbol| unsafe { std::mem::transmute(symbol) });
        let get_temp: Option<GetTemperature> =
            load(c"nvmlDeviceGetTemperature").map(|symbol| unsafe { std::mem::transmute(symbol) });
        let get_power: Option<GetPower> =
            load(c"nvmlDeviceGetPowerUsage").map(|symbol| unsafe { std::mem::transmute(symbol) });
        let (Some(init), Some(shutdown), Some(by_pci)) = (init, shutdown, by_pci) else {
            unsafe { libc::dlclose(handle) };
            return Vec::new();
        };
        if unsafe { init() } != 0 {
            unsafe { libc::dlclose(handle) };
            return Vec::new();
        }
        let mut output = Vec::new();
        for address in pci_addresses {
            let Ok(candidates) = CString::new(address.as_str()) else {
                continue;
            };
            let mut device: Device = std::ptr::null_mut();
            if unsafe { by_pci(candidates.as_ptr(), &mut device) } != 0 {
                // NVML often expects a 16-digit domain.
                if let Some((domain, rest)) = address.split_once(':')
                    && domain.len() == 4
                {
                    let expanded = CString::new(format!("0000{domain}:{rest}")).unwrap_or_default();
                    let _ = unsafe { by_pci(expanded.as_ptr(), &mut device) };
                }
            }
            if device.is_null() {
                continue;
            }
            let mut gpu = NvmlGpu {
                pci: address.clone(),
                ..Default::default()
            };
            if let Some(name) = get_name {
                let mut buffer = [0 as c_char; 128];
                if unsafe { name(device, buffer.as_mut_ptr(), buffer.len() as c_uint) } == 0 {
                    gpu.name = unsafe { CStr::from_ptr(buffer.as_ptr()) }
                        .to_string_lossy()
                        .into_owned();
                }
            }
            if let Some(get_util) = get_util {
                let mut value = Utilization::default();
                if unsafe { get_util(device, &mut value) } == 0 {
                    gpu.utilization_percent = Some(value.gpu as f32);
                }
            }
            if let Some(get_memory) = get_memory {
                let mut value = Memory::default();
                if unsafe { get_memory(device, &mut value) } == 0 {
                    gpu.memory_used_bytes = Some(value.used);
                    gpu.memory_total_bytes = Some(value.total);
                }
            }
            if let Some(get_temp) = get_temp {
                let mut value: c_uint = 0;
                if unsafe { get_temp(device, 0, &mut value) } == 0 {
                    gpu.temperature_c = Some(value as f32);
                }
            }
            if let Some(get_power) = get_power {
                let mut value: c_uint = 0;
                if unsafe { get_power(device, &mut value) } == 0 {
                    gpu.power_w = Some(value as f32 / 1000.0);
                }
            }
            output.push(gpu);
        }
        let _ = unsafe { shutdown() };
        unsafe { libc::dlclose(handle) };
        output
    }
}

#[cfg(target_os = "linux")]
pub fn collect(pci_addresses: &[String]) -> Vec<NvmlGpu> {
    imp::collect(pci_addresses)
}

#[cfg(not(target_os = "linux"))]
pub fn collect(_pci_addresses: &[String]) -> Vec<NvmlGpu> {
    Vec::new()
}
