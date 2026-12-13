//! Routes, handlers and the accept loop for the dependency-free HTTP server.

use std::io::BufReader;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use crate::VERSION;
use crate::actions::{self, ServiceAction, Signal};
use crate::error::Error;
use crate::model::{ProcessInfo, ServiceInfo, ServiceScope, Snapshot};
use crate::util::{self, ProcessSort};

use super::http::{Method, Request, Response, read_request, write_response};
use super::state::ApiState;

/// Start the blocking accept loop. Returns when \`shutdown\` is set.
pub fn serve(listener: TcpListener, state: Arc<ApiState>, shutdown: Arc<AtomicBool>) {
    let _ = listener.set_nonblocking(true);
    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let state = state.clone();
                thread::spawn(move || handle_connection(stream, peer, state));
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => break,
        }
    }
}

pub fn handle_connection(mut stream: TcpStream, _peer: SocketAddr, state: Arc<ApiState>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let reader_stream = match stream.try_clone() {
        Ok(stream) => stream,
        Err(_) => return,
    };
    let mut reader = BufReader::new(reader_stream);
    let response = match read_request(&mut reader, 1024 * 1024) {
        Ok(request) => handle_request(&request, &state),
        Err(error) => error.response(),
    };
    let _ = write_response(&mut stream, &response);
}

/// Route one request to a response. Pure enough to unit test directly.
pub fn handle_request(request: &Request, state: &ApiState) -> Response {
    let snapshot = state.snapshot();
    let path = request.path.as_str();

    if path == "/" || path == "/index.html" {
        return Response::html(include_str!("../web/index.html"));
    }
    if path == "/favicon.ico" {
        return Response::empty(204);
    }
    if path == "/metrics" {
        if !state.authorized(request) {
            return unauthorized();
        }
        return Response::text(
            200,
            "text/plain; version=0.0.4; charset=utf-8",
            metrics(&snapshot),
        );
    }
    if !path.starts_with("/api/") {
        return not_found("route");
    }
    if !state.authorized(request) {
        return unauthorized();
    }

    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match (request.method, segments.as_slice()) {
        (Method::Get, ["api", "v1", "health"]) => Response::json(
            200,
            &json!({
                "status": "ok",
                "version": VERSION,
                "hostname": snapshot.host.hostname,
                "uptime_secs": snapshot.uptime_secs,
                "generated_at": snapshot.generated_at,
                "requires_token": state.requires_auth(),
            }),
        ),
        (Method::Get, ["api", "v1", "snapshot"]) => Response::json(200, &*snapshot),
        (Method::Get, ["api", "v1", "processes"]) => list_processes(&snapshot, request),
        (Method::Get, ["api", "v1", "process", pid]) => match parse_pid(pid) {
            Some(pid) => match snapshot.process(pid) {
                Some(process) => Response::json(200, process),
                None => not_found("process"),
            },
            None => bad_request("invalid pid"),
        },
        (Method::Post, ["api", "v1", "process", pid, "signal"]) => {
            let Some(pid) = parse_pid(pid) else {
                return bad_request("invalid pid");
            };
            signal_process(pid, request, state)
        }
        (Method::Post, ["api", "v1", "process", pid, "nice"]) => {
            let Some(pid) = parse_pid(pid) else {
                return bad_request("invalid pid");
            };
            nice_process(pid, request, state)
        }
        (Method::Get, ["api", "v1", "services"]) => list_services(&snapshot, request),
        (Method::Post, ["api", "v1", "service", name, action]) => {
            service_action(name, action, request, state)
        }
        (Method::Get, ["api", "v1", "sysctl"]) => {
            let prefix = request.query("prefix").unwrap_or("");
            match actions::sysctl_list(prefix) {
                Ok(entries) => Response::json(
                    200,
                    &json!({
                        "count": entries.len(),
                        "entries": entries.iter().map(|(key, value)| json!({"key": key, "value": value})).collect::<Vec<_>>()
                    }),
                ),
                Err(error) => action_error(error),
            }
        }
        (Method::Post, ["api", "v1", "sysctl"]) => {
            #[derive(Deserialize)]
            struct Body {
                key: String,
                value: String,
            }
            let body: Body = match request.json() {
                Ok(body) => body,
                Err(error) => return bad_request(&error),
            };
            match actions::sysctl_set(&body.key, &body.value) {
                Ok(message) => {
                    state.request_refresh();
                    Response::json(
                        200,
                        &json!({"ok": true, "message": message.en, "message_zh": message.zh}),
                    )
                }
                Err(error) => action_error(error),
            }
        }
        (Method::Get, ["api", "v1", "focus"]) => match snapshot.focus.as_ref() {
            Some(focus) => Response::json(200, focus),
            None => Response::json(200, &json!(null)),
        },
        (Method::Get, ["api", "v1", "version"]) => {
            Response::json(200, &json!({"name": "rtop", "version": VERSION}))
        }
        (Method::Other, _) => method_not_allowed(),
        (Method::Get, _) | (Method::Post, _) => not_found("route"),
    }
}

fn parse_pid(value: &str) -> Option<u32> {
    value.parse::<u32>().ok().filter(|pid| *pid > 0)
}

fn unauthorized() -> Response {
    Response::json(401, &json!({"error": "unauthorized"}))
}

fn not_found(what: &str) -> Response {
    Response::json(404, &json!({"error": format!("{what} not found")}))
}

fn bad_request(message: &str) -> Response {
    Response::json(400, &json!({"error": message}))
}

fn method_not_allowed() -> Response {
    Response::json(405, &json!({"error": "method not allowed"}))
}

fn action_error(error: Error) -> Response {
    let text = error.to_string();
    let status = match &error {
        Error::Invalid(_) | Error::NotFound(_) | Error::Unsupported(_) => 400,
        Error::Command(_) | Error::Io(_) => {
            let lower = text.to_lowercase();
            if lower.contains("permission")
                || lower.contains("privilege")
                || lower.contains("root")
                || lower.contains("denied")
            {
                403
            } else {
                400
            }
        }
        _ => 500,
    };
    Response::json(status, &json!({"error": text, "ok": false}))
}

fn list_processes(snapshot: &Snapshot, request: &Request) -> Response {
    let filter = request.query("filter").unwrap_or("").to_lowercase();
    let mut list: Vec<ProcessInfo> = snapshot
        .processes
        .iter()
        .filter(|process| process.matches(&filter))
        .cloned()
        .collect();
    let sort = request
        .query("sort")
        .and_then(ProcessSort::parse)
        .unwrap_or(ProcessSort::Cpu);
    let descending = request
        .query("order")
        .map(|order| order != "asc")
        .unwrap_or(true);
    util::sort_processes(&mut list, sort, descending);
    let limit = request
        .query("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(100)
        .clamp(1, 5_000);
    list.truncate(limit);
    Response::json(
        200,
        &json!({
            "count": list.len(),
            "total": snapshot.processes.len(),
            "processes": list,
        }),
    )
}

fn list_services(snapshot: &Snapshot, request: &Request) -> Response {
    let filter = request.query("filter").unwrap_or("").to_lowercase();
    let scope = request.query("scope").unwrap_or("all");
    let mut list: Vec<ServiceInfo> = snapshot
        .services
        .iter()
        .filter(|service| {
            (scope == "all" || service.scope.as_str() == scope) && service.matches(&filter)
        })
        .cloned()
        .collect();
    util::sort_services(&mut list);
    Response::json(
        200,
        &json!({
            "count": list.len(),
            "total": snapshot.services.len(),
            "services": list,
        }),
    )
}

fn signal_process(pid: u32, request: &Request, state: &ApiState) -> Response {
    #[derive(Deserialize)]
    struct Body {
        signal: String,
    }
    let body: Body = match request.json() {
        Ok(body) => body,
        Err(error) => return bad_request(&error),
    };
    let signal = match Signal::parse(&body.signal) {
        Ok(signal) => signal,
        Err(error) => return bad_request(&error.to_string()),
    };
    match actions::send_signal(pid, signal) {
        Ok(message) => {
            state.request_refresh();
            Response::json(
                200,
                &json!({"ok": true, "message": message.en, "message_zh": message.zh}),
            )
        }
        Err(error) => action_error(error),
    }
}

fn nice_process(pid: u32, request: &Request, state: &ApiState) -> Response {
    #[derive(Deserialize)]
    struct Body {
        nice: i32,
    }
    let body: Body = match request.json() {
        Ok(body) => body,
        Err(error) => return bad_request(&error),
    };
    match actions::set_nice(pid, body.nice) {
        Ok(message) => {
            state.request_refresh();
            Response::json(
                200,
                &json!({"ok": true, "message": message.en, "message_zh": message.zh}),
            )
        }
        Err(error) => action_error(error),
    }
}

fn service_action(name: &str, action: &str, request: &Request, state: &ApiState) -> Response {
    let action = match ServiceAction::parse(action) {
        Ok(action) => action,
        Err(error) => return bad_request(&error.to_string()),
    };
    let scope = match request.query("scope").unwrap_or("system") {
        "user" => ServiceScope::User,
        "system" => ServiceScope::System,
        other => return bad_request(&format!("invalid scope: {other}")),
    };
    match actions::run_service_action(name, action, scope) {
        Ok(message) => {
            state.request_refresh();
            Response::json(
                200,
                &json!({"ok": true, "message": message.en, "message_zh": message.zh}),
            )
        }
        Err(error) => action_error(error),
    }
}

/// Prometheus exposition for dashboards.
pub fn metrics(snapshot: &Snapshot) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = writeln!(out, "# HELP rtop_cpu_usage_percent Overall CPU usage.");
    let _ = writeln!(out, "# TYPE rtop_cpu_usage_percent gauge");
    let _ = writeln!(
        out,
        "rtop_cpu_usage_percent {:.2}",
        snapshot.cpu.usage_percent
    );
    let _ = writeln!(out, "# HELP rtop_memory_used_bytes Memory used in bytes.");
    let _ = writeln!(out, "# TYPE rtop_memory_used_bytes gauge");
    let _ = writeln!(out, "rtop_memory_used_bytes {}", snapshot.memory.used_bytes);
    let _ = writeln!(
        out,
        "rtop_memory_total_bytes {}",
        snapshot.memory.total_bytes
    );
    let _ = writeln!(
        out,
        "rtop_swap_used_bytes {}",
        snapshot.memory.swap_used_bytes
    );
    let _ = writeln!(
        out,
        "rtop_swap_total_bytes {}",
        snapshot.memory.swap_total_bytes
    );
    let _ = writeln!(out, "rtop_load1 {:.2}", snapshot.load.one);
    let _ = writeln!(out, "rtop_load5 {:.2}", snapshot.load.five);
    let _ = writeln!(out, "rtop_load15 {:.2}", snapshot.load.fifteen);
    let _ = writeln!(out, "rtop_processes {}", snapshot.processes.len());
    let _ = writeln!(out, "rtop_uptime_seconds {}", snapshot.uptime_secs);
    let _ = writeln!(out, "rtop_generated_at_seconds {}", snapshot.generated_at);
    for disk in &snapshot.disks {
        let mount = prometheus_label(&disk.mount_point);
        let device = prometheus_label(&disk.name);
        let _ = writeln!(
            out,
            "rtop_disk_used_bytes{{mount=\"{mount}\",device=\"{device}\"}} {}",
            disk.used_bytes
        );
        let _ = writeln!(
            out,
            "rtop_disk_total_bytes{{mount=\"{mount}\",device=\"{device}\"}} {}",
            disk.total_bytes
        );
    }
    for network in &snapshot.networks {
        let name = prometheus_label(&network.name);
        let _ = writeln!(
            out,
            "rtop_network_received_bytes{{interface=\"{name}\"}} {}",
            network.received_bytes
        );
        let _ = writeln!(
            out,
            "rtop_network_transmitted_bytes{{interface=\"{name}\"}} {}",
            network.transmitted_bytes
        );
    }
    for sensor in &snapshot.sensors {
        let label = prometheus_label(&sensor.label);
        let kind = prometheus_label(&format!("{:?}", sensor.kind).to_lowercase());
        let _ = writeln!(
            out,
            "rtop_sensor_value{{kind=\"{kind}\",label=\"{label}\"}} {:.2}",
            sensor.value
        );
    }
    out
}

fn prometheus_label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProcessInfo, ServiceInfo, Snapshot};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    fn fixture() -> Snapshot {
        let mut snapshot = Snapshot::new();
        snapshot.host.hostname = "testhost".into();
        snapshot.uptime_secs = 100;
        snapshot.cpu.usage_percent = 12.5;
        snapshot.memory.total_bytes = 1000;
        snapshot.memory.used_bytes = 500;
        snapshot.processes = vec![
            ProcessInfo {
                pid: 1,
                name: "init".into(),
                user: Some("root".into()),
                cmd: "/sbin/init".into(),
                cpu_percent: 0.5,
                memory_bytes: 10,
                ..Default::default()
            },
            ProcessInfo {
                pid: 42,
                name: "firefox".into(),
                user: Some("alice".into()),
                cmd: "firefox".into(),
                cpu_percent: 25.0,
                memory_bytes: 500,
                ..Default::default()
            },
        ];
        snapshot.services.push(ServiceInfo {
            name: "sshd".into(),
            description: "OpenSSH".into(),
            active_state: "active".into(),
            sub_state: "running".into(),
            scope: ServiceScope::System,
            ..Default::default()
        });
        snapshot
    }

    fn start(token: Option<&str>) -> (SocketAddr, Arc<AtomicBool>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(ApiState::new(
            fixture(),
            token.map(str::to_string),
            crate::i18n::Lang::En,
        ));
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop = shutdown.clone();
        let handle = std::thread::spawn(move || serve(listener, state, stop));
        (address, shutdown, handle)
    }

    fn request(
        address: SocketAddr,
        method: &str,
        path: &str,
        body: &str,
        token: Option<&str>,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let auth = token
            .map(|token| format!("Authorization: Bearer {token}\r\n"))
            .unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let status = response
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        let body = response
            .split_once("\r\n\r\n")
            .map(|(_, body)| body.to_string())
            .unwrap_or_default();
        (status, body)
    }

    fn stop(shutdown: Arc<AtomicBool>, handle: std::thread::JoinHandle<()>) {
        shutdown.store(true, Ordering::Relaxed);
        let _ = handle.join();
    }

    #[test]
    fn serves_health_snapshot_and_processes() {
        let (address, shutdown, handle) = start(None);
        let (status, body) = request(address, "GET", "/api/v1/health", "", None);
        assert_eq!(status, 200);
        assert!(body.contains("\"status\":\"ok\""));
        let (status, body) = request(address, "GET", "/api/v1/snapshot", "", None);
        assert_eq!(status, 200);
        assert!(body.contains("testhost"));
        let (status, body) = request(
            address,
            "GET",
            "/api/v1/processes?sort=mem&limit=1&filter=fire",
            "",
            None,
        );
        assert_eq!(status, 200);
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["count"], 1);
        assert_eq!(parsed["processes"][0]["pid"], 42);
        let (status, body) = request(address, "GET", "/api/v1/process/999", "", None);
        assert_eq!(status, 404);
        assert!(body.contains("process not found"));
        let (status, _) = request(address, "GET", "/nope", "", None);
        assert_eq!(status, 404);
        stop(shutdown, handle);
    }

    #[test]
    fn auth_protects_api_and_metrics() {
        let (address, shutdown, handle) = start(Some("secret"));
        let (status, body) = request(address, "GET", "/api/v1/health", "", None);
        assert_eq!(status, 401);
        assert!(body.contains("unauthorized"));
        let (status, _) = request(address, "GET", "/api/v1/health", "", Some("wrong"));
        assert_eq!(status, 401);
        let (status, _) = request(address, "GET", "/api/v1/health", "", Some("secret"));
        assert_eq!(status, 200);
        let (status, _body) = request(address, "GET", "/metrics", "", None);
        assert_eq!(status, 401);
        let (status, body) = request(address, "GET", "/metrics", "", Some("secret"));
        assert_eq!(status, 200);
        assert!(body.contains("rtop_cpu_usage_percent"));
        let (status, _) = request(address, "GET", "/", "", None);
        assert_eq!(status, 200);
        stop(shutdown, handle);
    }

    #[test]
    fn rejects_dangerous_process_actions() {
        let (address, shutdown, handle) = start(None);
        let (status, body) = request(
            address,
            "POST",
            "/api/v1/process/1/signal",
            r#"{"signal":"KILL"}"#,
            None,
        );
        assert_eq!(status, 400);
        assert!(body.contains("PID 1"));
        let (status, body) = request(
            address,
            "POST",
            "/api/v1/process/42/signal",
            r#"{"signal":"NOPE"}"#,
            None,
        );
        assert_eq!(status, 400);
        assert!(body.contains("unknown signal"));
        let (status, body) = request(
            address,
            "POST",
            "/api/v1/process/42/nice",
            r#"{"nice":99}"#,
            None,
        );
        assert_eq!(status, 400);
        assert!(body.contains("nice"));
        stop(shutdown, handle);
    }

    #[test]
    fn serves_json_errors_and_dashboard() {
        let (address, shutdown, handle) = start(None);
        let (status, body) = request(address, "GET", "/", "", None);
        assert_eq!(status, 200);
        assert!(body.contains("<title>rtop"));
        let (status, body) = request(address, "PUT", "/api/v1/health", "", None);
        assert_eq!(status, 405);
        assert!(body.contains("method not allowed"));
        let (status, body) = request(address, "GET", "/api/v1/services?scope=system", "", None);
        assert_eq!(status, 200);
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["count"], 1);
        stop(shutdown, handle);
    }

    #[test]
    fn metrics_escape_labels() {
        let mut snapshot = fixture();
        snapshot.disks.push(crate::model::DiskInfo {
            name: "weird\"disk".into(),
            mount_point: "/mnt/a b".into(),
            total_bytes: 10,
            used_bytes: 5,
            ..Default::default()
        });
        let text = metrics(&snapshot);
        assert!(
            text.contains("rtop_disk_used_bytes{mount=\"/mnt/a b\",device=\"weird\\\"disk\"} 5")
        );
    }
}
