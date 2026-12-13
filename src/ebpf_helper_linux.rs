// Root-only eBPF syscall event helper.
//
// Loads a precompiled BPF object through libbpf and streams ring-buffer events
// as JSONL. Usage: sudo rtop-ebpf-helper --pid PID --output FILE

use std::ffi::{CStr, c_char, c_int, c_long, c_void};
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{SystemTime, UNIX_EPOCH};

#[repr(C)]
struct BpfObject {
    _private: [u8; 0],
}
#[repr(C)]
struct BpfProgram {
    _private: [u8; 0],
}
#[repr(C)]
struct BpfLink {
    _private: [u8; 0],
}
#[repr(C)]
struct BpfMap {
    _private: [u8; 0],
}
#[repr(C)]
struct RingBuffer {
    _private: [u8; 0],
}

type SampleCallback = extern "C" fn(*mut c_void, *mut c_void, usize) -> c_int;

#[link(name = "bpf")]
unsafe extern "C" {
    fn bpf_object__open_mem(buf: *const c_void, size: usize, opts: *const c_void) -> *mut BpfObject;
    fn bpf_object__load(object: *mut BpfObject) -> c_int;
    fn bpf_object__close(object: *mut BpfObject);
    fn bpf_object__find_program_by_name(
        object: *const BpfObject,
        name: *const c_char,
    ) -> *mut BpfProgram;
    fn bpf_object__find_map_by_name(object: *const BpfObject, name: *const c_char) -> *mut BpfMap;
    fn bpf_map__fd(map: *const BpfMap) -> c_int;
    fn bpf_map__update_elem(
        map: *const BpfMap,
        key: *const c_void,
        key_size: usize,
        value: *const c_void,
        value_size: usize,
        flags: u64,
    ) -> c_int;
    fn bpf_program__attach_tracepoint(
        program: *const BpfProgram,
        category: *const c_char,
        name: *const c_char,
    ) -> *mut BpfLink;
    fn bpf_link__destroy(link: *mut BpfLink) -> c_int;
    fn ring_buffer__new(
        map_fd: c_int,
        callback: SampleCallback,
        ctx: *mut c_void,
        opts: *const c_void,
    ) -> *mut RingBuffer;
    fn ring_buffer__poll(ring: *mut RingBuffer, timeout_ms: c_int) -> c_int;
    fn ring_buffer__free(ring: *mut RingBuffer);
    fn libbpf_get_error(pointer: *const c_void) -> c_long;
}

const OBJECT: &[u8] = include_bytes!("../assets/rtop_trace.bpf.o");

struct Context {
    file: std::fs::File,
}

pub fn main() {
    let mut pid = None;
    let mut output = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pid" => pid = args.next().and_then(|value| value.parse::<u32>().ok()),
            "--output" => output = args.next().map(std::path::PathBuf::from),
            _ => {}
        }
    }
    let (Some(target), Some(output)) = (pid, output) else {
        eprintln!("usage: sudo rtop-ebpf-helper --pid PID --output FILE");
        std::process::exit(2);
    };
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("rtop-ebpf-helper requires root (CAP_BPF/CAP_PERFMON)");
        std::process::exit(1);
    }
    if let Err(error) = run(target, &output) {
        eprintln!("rtop-ebpf-helper: {error}");
        std::process::exit(1);
    }
}

fn run(target: u32, output: &std::path::Path) -> Result<(), String> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o644)
        .open(output)
        .map_err(|error| format!("cannot create output: {error}"))?;
    let mut context = Context { file };
    let object = unsafe {
        bpf_object__open_mem(
            OBJECT.as_ptr() as *const c_void,
            OBJECT.len(),
            std::ptr::null(),
        )
    };
    if object.is_null() || unsafe { libbpf_get_error(object as *const c_void) } != 0 {
        return Err("libbpf could not open the embedded eBPF object".into());
    }
    if unsafe { bpf_object__load(object) } != 0 {
        unsafe { bpf_object__close(object) };
        return Err("kernel rejected the eBPF object (need BTF/CAP_BPF/root?)".into());
    }
    let target_map = unsafe {
        bpf_object__find_map_by_name(object, c"target".as_ptr())
    };
    if target_map.is_null() {
        unsafe { bpf_object__close(object) };
        return Err("target map not found".into());
    }
    let key: u32 = 0;
    if unsafe {
        bpf_map__update_elem(
            target_map,
            &key as *const u32 as *const c_void,
            std::mem::size_of::<u32>(),
            &target as *const u32 as *const c_void,
            std::mem::size_of::<u32>(),
            0,
        )
    } != 0
    {
        unsafe { bpf_object__close(object) };
        return Err("cannot set target PID in BPF map".into());
    }
    let mut links = Vec::new();
    for (program_name, category, tracepoint) in [
        (c"trace_openat", c"syscalls", c"sys_enter_openat"),
        (c"trace_exec", c"syscalls", c"sys_enter_execve"),
        (c"trace_connect", c"syscalls", c"sys_enter_connect"),
    ] {
        let program = unsafe {
            bpf_object__find_program_by_name(object, program_name.as_ptr())
        };
        if program.is_null() {
            continue;
        }
        let link = unsafe {
            bpf_program__attach_tracepoint(program, category.as_ptr(), tracepoint.as_ptr())
        };
        if !link.is_null() && unsafe { libbpf_get_error(link as *const c_void) } == 0 {
            links.push(link);
        }
    }
    if links.is_empty() {
        unsafe { bpf_object__close(object) };
        return Err("no tracepoint could be attached".into());
    }
    let events_map = unsafe {
        bpf_object__find_map_by_name(object, c"events".as_ptr())
    };
    if events_map.is_null() {
        for link in links {
            unsafe { bpf_link__destroy(link) };
        }
        unsafe { bpf_object__close(object) };
        return Err("events ring buffer map not found".into());
    }
    let ring = unsafe {
        ring_buffer__new(
            bpf_map__fd(events_map),
            sample,
            &mut context as *mut Context as *mut c_void,
            std::ptr::null(),
        )
    };
    if ring.is_null() {
        for link in links {
            unsafe { bpf_link__destroy(link) };
        }
        unsafe { bpf_object__close(object) };
        return Err("cannot create BPF ring buffer".into());
    }
    let _ = writeln!(
        context.file,
        "{}",
        serde_json::json!({
            "ts": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default(),
            "kind": "ready",
            "pid": target,
            "path": "",
        })
    );
    let _ = context.file.flush();
    eprintln!("rtop-ebpf-helper: tracepoints ready; audit is running");
    loop {
        let result = unsafe { ring_buffer__poll(ring, 200) };
        if result < 0 {
            break;
        }
    }
    unsafe {
        ring_buffer__free(ring);
        for link in links {
            bpf_link__destroy(link);
        }
        bpf_object__close(object);
    }
    Ok(())
}

extern "C" fn sample(ctx: *mut c_void, data: *mut c_void, size: usize) -> c_int {
    if ctx.is_null() || data.is_null() || size < 272 {
        return 0;
    }
    let context = unsafe { &mut *(ctx as *mut Context) };
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size) };
    let pid = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let kind = u32::from_ne_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let arg = u64::from_ne_bytes(bytes[8..16].try_into().unwrap_or_default());
    let raw = &bytes[16..size.min(16 + 256)];
    let path = CStr::from_bytes_until_nul(raw)
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let kind = match kind {
        1 => "open",
        2 => "exec",
        3 => "connect",
        _ => return 0,
    };
    let line = serde_json::json!({
        "ts": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default(),
        "pid": pid,
        "kind": kind,
        "path": path,
        "arg": arg,
    });
    let _ = writeln!(context.file, "{line}");
    let _ = context.file.flush();
    0
}
