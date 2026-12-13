//! Minimal HTTP/1.1 request parsing and response writing.
//!
//! The daemon only needs a handful of routes, so a dependency-free server is a
//! better fit than a full framework. Limits keep malformed clients cheap.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};

use serde::Serialize;

pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Other,
}

impl Method {
    fn parse(value: &str) -> Self {
        match value {
            "GET" => Method::Get,
            "POST" => Method::Post,
            _ => Method::Other,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_lowercase()).map(String::as_str)
    }

    pub fn query(&self, name: &str) -> Option<&str> {
        self.query.get(name).map(String::as_str)
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, String> {
        serde_json::from_slice(&self.body).map_err(|error| format!("invalid JSON body: {error}"))
    }
}

#[derive(Debug, Clone)]
pub struct HttpError {
    pub status: u16,
    pub message: String,
}

impl HttpError {
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            message: message.into(),
        }
    }

    pub fn too_large(message: impl Into<String>) -> Self {
        Self {
            status: 413,
            message: message.into(),
        }
    }

    pub fn response(&self) -> Response {
        Response::json(self.status, &serde_json::json!({ "error": self.message }))
    }
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status, self.message)
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type,
            body,
        }
    }

    pub fn json<T: Serialize>(status: u16, value: &T) -> Self {
        let body = serde_json::to_vec(value)
            .unwrap_or_else(|_| br#"{"error":"failed to encode JSON"}"#.to_vec());
        Self::new(status, "application/json; charset=utf-8", body)
    }

    pub fn text(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self::new(status, content_type, body.into())
    }

    pub fn html(body: &str) -> Self {
        Self::new(200, "text/html; charset=utf-8", body.as_bytes().to_vec())
    }

    pub fn empty(status: u16) -> Self {
        Self::new(status, "text/plain; charset=utf-8", Vec::new())
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        _ => "Unknown",
    }
}

/// Read one request from a buffered stream.
pub fn read_request<R: BufRead>(reader: &mut R, max_body: usize) -> Result<Request, HttpError> {
    let mut line = String::new();
    let read = reader
        .read_line(&mut line)
        .map_err(|error| HttpError::bad_request(format!("read error: {error}")))?;
    if read == 0 {
        return Err(HttpError::bad_request("empty request"));
    }
    if line.len() > MAX_HEADER_BYTES {
        return Err(HttpError::too_large("request line too long"));
    }
    let mut parts = line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| HttpError::bad_request("missing method"))?;
    let target = parts
        .next()
        .ok_or_else(|| HttpError::bad_request("missing target"))?;
    let version = parts.next().unwrap_or("HTTP/1.1");
    if !version.starts_with("HTTP/1.") {
        return Err(HttpError::bad_request("unsupported HTTP version"));
    }
    let method = Method::parse(method);
    let (path, query) = parse_target(target);
    if !path.starts_with('/') {
        return Err(HttpError::bad_request("path must start with '/'"));
    }

    let mut headers = HashMap::new();
    let mut header_bytes = 0usize;
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|error| HttpError::bad_request(format!("read error: {error}")))?;
        if read == 0 {
            return Err(HttpError::bad_request("unexpected EOF in headers"));
        }
        header_bytes += read;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(HttpError::too_large("headers too large"));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        let Some((name, value)) = trimmed.split_once(':') else {
            return Err(HttpError::bad_request("malformed header"));
        };
        headers.insert(name.trim().to_lowercase(), value.trim().to_string());
    }

    let content_length = match headers.get("content-length") {
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| HttpError::bad_request("invalid Content-Length"))?,
        None => 0,
    };
    if content_length > max_body.min(MAX_BODY_BYTES) {
        return Err(HttpError::too_large("request body too large"));
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|error| HttpError::bad_request(format!("incomplete body: {error}")))?;
    }

    Ok(Request {
        method,
        path,
        query,
        headers,
        body,
    })
}

/// Split \`/path?query\`, percent-decoding both parts.
pub fn parse_target(target: &str) -> (String, HashMap<String, String>) {
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path, query),
        None => (target, ""),
    };
    let mut map = HashMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(key);
        if key.is_empty() {
            continue;
        }
        map.insert(key, percent_decode(value));
    }
    (percent_decode(path), map)
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = &value[index + 1..index + 3];
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    Err(_) => {
                        out.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Serialise a response. Always \`Connection: close\`.
pub fn write_response<W: Write>(writer: &mut W, response: &Response) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        response.status,
        reason(response.status),
        response.content_type,
        response.body.len()
    );
    writer.write_all(head.as_bytes())?;
    writer.write_all(&response.body)?;
    writer.flush()
}

/// Read a request from raw bytes (used by tests).
pub fn request_from_bytes(bytes: &[u8], max_body: usize) -> Result<Request, HttpError> {
    read_request(&mut io::BufReader::new(io::Cursor::new(bytes)), max_body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_get_with_query() {
        let request = request_from_bytes(
            b"GET /api/v1/processes?sort=mem&filter=my%20app&x=a+b HTTP/1.1\r\nHost: local\r\n\r\n",
            MAX_BODY_BYTES,
        )
        .unwrap();
        assert_eq!(request.method, Method::Get);
        assert_eq!(request.path, "/api/v1/processes");
        assert_eq!(request.query("sort"), Some("mem"));
        assert_eq!(request.query("filter"), Some("my app"));
        assert_eq!(request.query("x"), Some("a b"));
        assert_eq!(request.header("host"), Some("local"));
    }

    #[test]
    fn parses_post_body() {
        let request = request_from_bytes(
            b"POST /api/v1/process/42/signal HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 18\r\n\r\n{\"signal\":\"TERM\"}\n",
            MAX_BODY_BYTES,
        )
        .unwrap();
        assert_eq!(request.method, Method::Post);
        let parsed: serde_json::Value = request.json().unwrap();
        assert_eq!(parsed["signal"], "TERM");
    }

    #[test]
    fn rejects_malformed_requests() {
        assert!(request_from_bytes(b"", MAX_BODY_BYTES).is_err());
        assert!(request_from_bytes(b"GET\r\n\r\n", MAX_BODY_BYTES).is_err());
        assert!(request_from_bytes(b"GET /x HTTP/2.0\r\n\r\n", MAX_BODY_BYTES).is_err());
        let too_big = format!(
            "POST /x HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        assert!(request_from_bytes(too_big.as_bytes(), MAX_BODY_BYTES).is_err());
    }

    #[test]
    fn percent_decoding_handles_unicode_and_bad_escapes() {
        assert_eq!(percent_decode("caf%C3%A9"), "café");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%zz"), "a%zz");
    }

    #[test]
    fn writes_a_well_formed_response() {
        let response = Response::json(200, &serde_json::json!({"ok": true}));
        let mut out = Vec::new();
        write_response(&mut out, &response).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(text.contains("Content-Type: application/json"));
        assert!(text.contains("Content-Length: 11"));
        assert!(text.ends_with("{\"ok\":true}"));
    }
}
