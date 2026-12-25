//! Tiny blocking client for the rustampd control API (std only). Used by the CLI and the desktop app.

use std::{
    io::{Read, Write},
    net::TcpStream,
    path::Path,
    time::Duration,
};

use serde_json::Value;

/// Bumped when the control API gains endpoints the desktop app needs. The app restarts an older daemon it finds running.
pub const API_LEVEL: u64 = 13;

/// Call the daemon whose data directory is `dir`. Returns the JSON body on 2xx, else the API error text.
pub fn call_with(
    dir: &Path,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let cfg = crate::load(dir).map_err(|e| e.to_string())?;
    let token = std::fs::read_to_string(dir.join("control.token")).map_err(|_| {
        "rustampd has not run yet (no control.token). Start rustampd first.".to_string()
    })?;
    let port = cfg.control_port;
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2))
        .map_err(|e| format!("cannot reach rustampd on 127.0.0.1:{port} ({e}). Is it running?"))?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        token.trim(),
        body.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut raw = String::new();
    s.read_to_string(&mut raw).map_err(|e| e.to_string())?;
    let (head, payload) = raw.split_once("\r\n\r\n").ok_or("malformed response")?;
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let v: Value = serde_json::from_str(payload).unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        Ok(v)
    } else {
        Err(v["error"]
            .as_str()
            .map(String::from)
            .unwrap_or(format!("HTTP {status}")))
    }
}

pub fn call(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    call_with(&crate::data_dir(), method, path, body)
}

/// True if the control API answers.
pub fn is_up(dir: &Path) -> bool {
    call_with(dir, "GET", "/api/status", None).is_ok()
}
