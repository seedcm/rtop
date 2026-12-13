//! Linux-only eBPF event helper wrapper.

#[cfg(target_os = "linux")]
mod imp {
    include!("../ebpf_helper_linux.rs");
}

#[cfg(target_os = "linux")]
fn main() {
    imp::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("rtop-ebpf-helper is only available on Linux");
    std::process::exit(1);
}
