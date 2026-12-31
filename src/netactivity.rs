//! Rolling per-process network activity history built from collector samples.

use std::collections::HashSet;

use crate::i18n::Lang;
use crate::model::{NetworkUsage, Snapshot};

#[derive(Debug, Clone, Default)]
pub struct NetActivityRecord {
    pub app: String,
    pub pid: u32,
    pub process: String,
    pub protocol: String,
    pub local: String,
    pub local_port: u16,
    pub remote: String,
    pub remote_ip: String,
    pub remote_port: u16,
    pub state: String,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub send_rate: f64,
    pub recv_rate: f64,
    pub first_seen: i64,
    pub last_seen: i64,
    pub active: bool,
}

impl NetActivityRecord {
    pub fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.pid, self.protocol, self.local, self.remote, self.state
        )
    }

    pub fn duration(&self, now: i64) -> i64 {
        let end = if self.active { now } else { self.last_seen };
        end.saturating_sub(self.first_seen).max(0)
    }
}

fn usage_key(usage: &NetworkUsage) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        usage.pid, usage.protocol, usage.local, usage.remote, usage.state
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetSort {
    #[default]
    Time,
    App,
    Pid,
    Process,
    LocalPort,
    Remote,
    Up,
    Down,
    Duration,
    Protocol,
    State,
}

impl NetSort {
    pub fn next(self) -> Self {
        match self {
            Self::Time => Self::App,
            Self::App => Self::Pid,
            Self::Pid => Self::Process,
            Self::Process => Self::LocalPort,
            Self::LocalPort => Self::Remote,
            Self::Remote => Self::Up,
            Self::Up => Self::Down,
            Self::Down => Self::Duration,
            Self::Duration => Self::Protocol,
            Self::Protocol => Self::State,
            Self::State => Self::Time,
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Time, Lang::Zh) => "时间",
            (Self::App, Lang::Zh) => "应用",
            (Self::Pid, Lang::Zh) => "PID",
            (Self::Process, Lang::Zh) => "进程",
            (Self::LocalPort, Lang::Zh) => "本地端口",
            (Self::Remote, Lang::Zh) => "远端",
            (Self::Up, Lang::Zh) => "上行",
            (Self::Down, Lang::Zh) => "下行",
            (Self::Duration, Lang::Zh) => "持续",
            (Self::Protocol, Lang::Zh) => "协议",
            (Self::State, Lang::Zh) => "状态",
            (Self::Time, Lang::En) => "time",
            (Self::App, Lang::En) => "app",
            (Self::Pid, Lang::En) => "pid",
            (Self::Process, Lang::En) => "process",
            (Self::LocalPort, Lang::En) => "local port",
            (Self::Remote, Lang::En) => "remote",
            (Self::Up, Lang::En) => "up",
            (Self::Down, Lang::En) => "down",
            (Self::Duration, Lang::En) => "duration",
            (Self::Protocol, Lang::En) => "protocol",
            (Self::State, Lang::En) => "state",
        }
    }
}

fn matches(record: &NetActivityRecord, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {} {} {} {} {} {} {} {} {} {}",
        record.app,
        record.process,
        record.pid,
        record.protocol,
        record.state,
        record.local,
        record.local_port,
        record.remote,
        record.remote_ip,
        record.remote_port,
        record.bytes_sent,
        record.bytes_received,
        if record.active {
            "active 活动"
        } else {
            "ended 结束"
        },
    )
    .to_lowercase();
    haystack.contains(needle)
}

fn compare(
    a: &NetActivityRecord,
    b: &NetActivityRecord,
    sort: NetSort,
    now: i64,
) -> std::cmp::Ordering {
    match sort {
        NetSort::Time => a.last_seen.cmp(&b.last_seen),
        NetSort::App => a.app.to_lowercase().cmp(&b.app.to_lowercase()),
        NetSort::Pid => a.pid.cmp(&b.pid),
        NetSort::Process => a.process.to_lowercase().cmp(&b.process.to_lowercase()),
        NetSort::LocalPort => a.local_port.cmp(&b.local_port),
        NetSort::Remote => (a.remote_ip.to_lowercase(), a.remote_port)
            .cmp(&(b.remote_ip.to_lowercase(), b.remote_port)),
        NetSort::Up => a.send_rate.total_cmp(&b.send_rate),
        NetSort::Down => a.recv_rate.total_cmp(&b.recv_rate),
        NetSort::Duration => a.duration(now).cmp(&b.duration(now)),
        NetSort::Protocol => a.protocol.cmp(&b.protocol),
        NetSort::State => a.active.cmp(&b.active),
    }
}

pub fn filter_and_sort(
    records: &[NetActivityRecord],
    filter: &str,
    sort: NetSort,
    desc: bool,
    now: i64,
) -> Vec<NetActivityRecord> {
    let needle = filter.trim().to_lowercase();
    let mut out: Vec<NetActivityRecord> = records
        .iter()
        .filter(|record| matches(record, &needle))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        let order = compare(a, b, sort, now);
        if desc { order.reverse() } else { order }.then_with(|| b.last_seen.cmp(&a.last_seen))
    });
    out
}

pub fn update_records(records: &mut Vec<NetActivityRecord>, snapshot: &Snapshot, now: i64) {
    let mut active_keys = HashSet::new();
    for usage in &snapshot.network_usage {
        let key = usage_key(usage);
        active_keys.insert(key.clone());
        let app = snapshot
            .windows
            .get(&usage.pid)
            .map(|window| {
                if !window.app.is_empty() {
                    window.app.clone()
                } else if !window.class.is_empty() {
                    window.class.clone()
                } else {
                    window.title.clone()
                }
            })
            .filter(|app| !app.is_empty())
            .unwrap_or_else(|| usage.process.clone());
        if let Some(record) = records.iter_mut().find(|record| record.key() == key) {
            record.app = app;
            record.process = usage.process.clone();
            record.bytes_sent = usage.bytes_sent;
            record.bytes_received = usage.bytes_received;
            record.send_rate = usage.send_rate;
            record.recv_rate = usage.recv_rate;
            record.last_seen = now;
            record.active = true;
        } else {
            records.push(NetActivityRecord {
                app,
                pid: usage.pid,
                process: usage.process.clone(),
                protocol: usage.protocol.clone(),
                local: usage.local.clone(),
                local_port: usage.local_port,
                remote: usage.remote.clone(),
                remote_ip: usage.remote_ip.clone(),
                remote_port: usage.remote_port,
                state: usage.state.clone(),
                bytes_sent: usage.bytes_sent,
                bytes_received: usage.bytes_received,
                send_rate: usage.send_rate,
                recv_rate: usage.recv_rate,
                first_seen: now,
                last_seen: now,
                active: true,
            });
        }
    }
    for record in records.iter_mut() {
        if !active_keys.contains(&record.key()) {
            record.active = false;
            record.send_rate = 0.0;
            record.recv_rate = 0.0;
        }
    }
    records.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then_with(|| b.last_seen.cmp(&a.last_seen))
            .then_with(|| b.first_seen.cmp(&a.first_seen))
    });
    if records.len() > 500 {
        let mut inactive = records
            .iter()
            .enumerate()
            .filter(|(_, record)| !record.active)
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        inactive.sort_unstable();
        while records.len() > 500 {
            if let Some(index) = inactive.pop() {
                if index < records.len() {
                    records.remove(index);
                }
            } else {
                records.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_matches_fields_and_sort_is_reversible() {
        let mut records = Vec::new();
        let mut snapshot = Snapshot::new();
        for (pid, process, _app, up, remote) in [
            (1, "alpha", "AppA", 5.0, "1.1.1.1"),
            (2, "beta", "AppB", 20.0, "2.2.2.2"),
        ] {
            snapshot.network_usage.push(NetworkUsage {
                pid,
                process: process.into(),
                protocol: "tcp".into(),
                local: "127.0.0.1".into(),
                local_port: 1000 + pid as u16,
                remote: remote.into(),
                remote_ip: remote.into(),
                remote_port: 443,
                state: "ESTAB".into(),
                send_rate: up,
                recv_rate: 0.0,
                ..Default::default()
            });
        }
        update_records(&mut records, &snapshot, 100);
        let filtered = filter_and_sort(&records, "beta", NetSort::Time, true, 101);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].pid, 2);
        let by_up = filter_and_sort(&records, "", NetSort::Up, true, 101);
        assert_eq!(by_up[0].pid, 2);
        let asc = filter_and_sort(&records, "", NetSort::Up, false, 101);
        assert_eq!(asc[0].pid, 1);
        let by_port = filter_and_sort(&records, "1001", NetSort::LocalPort, false, 101);
        assert_eq!(by_port.len(), 1);
        assert_eq!(by_port[0].pid, 1);
    }

    #[test]
    fn activity_keeps_history_and_duration() {
        let mut snapshot = Snapshot::new();
        snapshot.network_usage.push(NetworkUsage {
            pid: 42,
            process: "demo".into(),
            protocol: "tcp".into(),
            local: "127.0.0.1".into(),
            local_port: 1234,
            remote: "1.2.3.4".into(),
            remote_ip: "1.2.3.4".into(),
            remote_port: 443,
            state: "ESTAB".into(),
            bytes_sent: 100,
            bytes_received: 200,
            send_rate: 10.0,
            recv_rate: 20.0,
        });
        let mut records = Vec::new();
        update_records(&mut records, &snapshot, 100);
        assert_eq!(records.len(), 1);
        assert!(records[0].active);
        assert_eq!(records[0].app, "demo");
        assert_eq!(records[0].remote_port, 443);
        update_records(&mut records, &snapshot, 110);
        assert_eq!(records[0].first_seen, 100);
        assert_eq!(records[0].duration(115), 15);
        snapshot.network_usage.clear();
        update_records(&mut records, &snapshot, 120);
        assert_eq!(records.len(), 1);
        assert!(!records[0].active);
        assert_eq!(records[0].duration(200), 10);
    }
}
