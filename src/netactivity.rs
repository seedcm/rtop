//! Rolling per-process network activity history built from collector samples.

use std::collections::HashSet;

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
