//! Linux-only root network metadata capture helper.

#[cfg(target_os = "linux")]
mod imp {
    include!("../netcap_helper_linux.rs");
}

#[cfg(target_os = "linux")]
fn main() {
    imp::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("rtop-netcap-helper is only available on Linux");
    std::process::exit(1);
}
