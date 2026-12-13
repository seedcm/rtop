// Native Hyprland IPC queries.
//
// The compositor exposes a Unix socket with a hyprctl-compatible command
// protocol. Read-only queries (clients/activewindow) can use it directly,
// avoiding a process spawn and the external hyprctl binary. Mutating
// dispatch calls still use the existing compatibility path.

#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::path::PathBuf;

#[cfg(unix)]
pub fn socket_path() -> Option<PathBuf> {
    let signature = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(
        PathBuf::from(runtime)
            .join("hypr")
            .join(signature)
            .join(".socket.sock"),
    )
}

#[cfg(unix)]
pub fn request(command: &str) -> Option<String> {
    let path = socket_path()?;
    let mut stream = UnixStream::connect(path).ok()?;
    stream.write_all(command.as_bytes()).ok()?;
    stream.shutdown(std::net::Shutdown::Write).ok()?;
    let mut output = String::new();
    stream.read_to_string(&mut output).ok()?;
    Some(output)
}

#[cfg(unix)]
pub fn clients_json() -> Option<String> {
    request("j/clients")
}

#[cfg(unix)]
pub fn activewindow_json() -> Option<String> {
    request("j/activewindow")
}

#[cfg(unix)]
pub fn available() -> bool {
    socket_path().is_some_and(|path| path.exists())
}

#[cfg(not(unix))]
pub fn request(_command: &str) -> Option<String> {
    None
}

#[cfg(not(unix))]
pub fn clients_json() -> Option<String> {
    None
}

#[cfg(not(unix))]
pub fn activewindow_json() -> Option<String> {
    None
}

#[cfg(not(unix))]
pub fn available() -> bool {
    false
}
