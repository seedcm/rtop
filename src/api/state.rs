//! Shared runtime state for the HTTP API and the sampler thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use crate::i18n::Lang;
use crate::model::Snapshot;

use super::http::Request;

/// State shared by every API connection and the sampler thread.
pub struct ApiState {
    snapshot: Arc<RwLock<Arc<Snapshot>>>,
    token: Option<String>,
    lang: Lang,
    /// Set to ask the sampler for an immediate refresh after an action.
    pub refresh: Arc<AtomicBool>,
    pub started: Instant,
    pub address: String,
}

impl ApiState {
    /// Create state around a snapshot shared with the sampler.
    pub fn with_shared(
        snapshot: Arc<RwLock<Arc<Snapshot>>>,
        token: Option<String>,
        lang: Lang,
        refresh: Arc<AtomicBool>,
        address: String,
    ) -> Self {
        Self {
            snapshot,
            token,
            lang,
            refresh,
            started: Instant::now(),
            address,
        }
    }

    pub fn new(snapshot: Snapshot, token: Option<String>, lang: Lang) -> Self {
        Self::with_shared(
            Arc::new(RwLock::new(Arc::new(snapshot))),
            token,
            lang,
            Arc::new(AtomicBool::new(false)),
            "127.0.0.1:0".to_string(),
        )
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_else(|_| Arc::new(Snapshot::new()))
    }

    pub fn set_snapshot(&self, snapshot: Snapshot) {
        if let Ok(mut guard) = self.snapshot.write() {
            *guard = Arc::new(snapshot);
        }
    }

    pub fn shared(&self) -> Arc<RwLock<Arc<Snapshot>>> {
        self.snapshot.clone()
    }

    pub fn lang(&self) -> Lang {
        self.lang
    }

    pub fn requires_auth(&self) -> bool {
        self.token.is_some()
    }

    pub fn authorized(&self, request: &Request) -> bool {
        let Some(expected) = &self.token else {
            return true;
        };
        let Some(header) = request.header("authorization") else {
            return false;
        };
        let Some(provided) = header
            .strip_prefix("Bearer ")
            .or_else(|| header.strip_prefix("bearer "))
        else {
            return false;
        };
        constant_time_eq(expected.as_bytes(), provided.trim().as_bytes())
    }

    pub fn request_refresh(&self) {
        self.refresh.store(true, Ordering::Relaxed);
    }

    pub fn take_refresh(&self) -> bool {
        self.refresh.swap(false, Ordering::Relaxed)
    }
}

fn constant_time_eq(expected: &[u8], provided: &[u8]) -> bool {
    if expected.len() != provided.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in expected.iter().zip(provided.iter()) {
        difference |= a ^ b;
    }
    difference == 0
}

/// Generate a URL-safe random token (24 random bytes, 48 hex chars).
pub fn generate_token() -> String {
    let mut bytes = [0u8; 24];
    if !fill_random(&mut bytes) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        let mut state = now ^ (std::process::id() as u64).rotate_left(32);
        for byte in &mut bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = state as u8;
        }
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(unix)]
fn fill_random(buffer: &mut [u8]) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open("/dev/urandom") else {
        return false;
    };
    file.read_exact(buffer).is_ok()
}

#[cfg(not(unix))]
fn fill_random(_buffer: &mut [u8]) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Snapshot;

    fn request(auth: Option<&str>) -> Request {
        let raw = match auth {
            Some(value) => {
                format!("GET /api/v1/health HTTP/1.1\r\nAuthorization: Bearer {value}\r\n\r\n")
            }
            None => "GET /api/v1/health HTTP/1.1\r\n\r\n".to_string(),
        };
        crate::api::http::request_from_bytes(raw.as_bytes(), 1024).unwrap()
    }

    #[test]
    fn auth_is_optional_and_constant_time() {
        let state = ApiState::new(Snapshot::new(), None, Lang::Zh);
        assert!(!state.requires_auth());
        assert!(state.authorized(&request(None)));

        let state = ApiState::new(Snapshot::new(), Some("secret".into()), Lang::Zh);
        assert!(state.requires_auth());
        assert!(state.authorized(&request(Some("secret"))));
        assert!(!state.authorized(&request(Some("wrong"))));
        assert!(!state.authorized(&request(None)));
    }

    #[test]
    fn tokens_are_hex_and_unique() {
        let a = generate_token();
        let b = generate_token();
        assert_eq!(a.len(), 48);
        assert!(a.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn snapshots_can_be_replaced() {
        let state = ApiState::new(Snapshot::new(), None, Lang::En);
        let mut snapshot = Snapshot::new();
        snapshot.host.hostname = "new".into();
        state.set_snapshot(snapshot);
        assert_eq!(state.snapshot().host.hostname, "new");
        state.request_refresh();
        assert!(state.take_refresh());
        assert!(!state.take_refresh());
    }
}
