//! Linux-only helper wrapper. The implementation is kept in a small module so
//! non-Linux builds still produce a binary (which reports unsupported).

#[cfg(target_os = "linux")]
mod imp {
    include!("../mem_helper_linux.rs");
}

#[cfg(target_os = "linux")]
fn main() {
    imp::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("rtop-mem-helper is only available on Linux");
    std::process::exit(1);
}
