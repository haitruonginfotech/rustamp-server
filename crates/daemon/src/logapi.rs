//! `/api/logs…`: the live activity log plus the log files RUSTAMP and the servers write under `<root>/logs`.

use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use rustamp_core::{Config, logs};
use serde_json::{Value, json};

const TAIL_BYTES: u64 = 256 * 1024;

fn unescape(s: &str) -> String {
    let s = s.replace('+', " ");
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One value out of `a=1&b=two`.
pub fn param(query: &str, key: &str) -> String {
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| unescape(v))
        .unwrap_or_default()
}

/// The activity log: `?after=<id>&source=&site=&level=&q=&limit=`.
pub fn entries(query: &str) -> Value {
    let after = param(query, "after").parse().unwrap_or(0);
    let limit = param(query, "limit")
        .parse()
        .unwrap_or(500usize)
        .clamp(1, 2000);
    let (source, site, level, q) = (
        param(query, "source"),
        param(query, "site").to_ascii_lowercase(),
        param(query, "level"),
        param(query, "q"),
    );
    let (list, last) = logs::since(&logs::Filter {
        after,
        source: &source,
        site: &site,
        level: &level,
        q: &q,
        limit,
    });
    let rows: Vec<Value> = list.iter().map(|e| json!({ "id": e.id, "ts": e.ts, "level": e.level, "source": e.source, "site": e.site, "msg": e.msg })).collect();
    json!({ "entries": rows, "last": last })
}

fn dirs(cfg: &Config) -> Vec<(String, PathBuf)> {
    vec![
        (String::new(), cfg.logs_dir()),
        (
            "nginx/".into(),
            cfg.root().join("conf").join("nginx").join("logs"),
        ),
        (
            "apache/".into(),
            cfg.root().join("conf").join("apache").join("logs"),
        ),
    ]
}

fn label(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.starts_with("access") {
        "gateway"
    } else if n.starts_with("rustamp") {
        "system"
    } else if n.starts_with("nginx/") || n.starts_with("apache/") {
        "webserver"
    } else if n.ends_with(".err") {
        "database"
    } else {
        "app"
    }
}

/// Every log file there is, newest first.
pub fn files(cfg: &Config) -> Value {
    let mut out = vec![];
    for (prefix, dir) in dirs(cfg) {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            let n = e.file_name().to_string_lossy().into_owned();
            if !m.is_file() || n.ends_with(".pid") {
                continue;
            }
            let name = format!("{prefix}{n}");
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            out.push(
                json!({ "name": name, "size": m.len(), "mtime": mtime, "kind": label(&name) }),
            );
        }
    }
    out.sort_by_key(|v| std::cmp::Reverse(v["mtime"].as_u64().unwrap_or(0)));
    json!({ "files": out, "dir": cfg.logs_dir() })
}

/// A listed name → its path, refusing anything that could leave the log folders.
fn resolve(cfg: &Config, name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains("..") || name.contains('\\') || name.starts_with('/') {
        return None;
    }
    let (prefix, file) = match name.split_once('/') {
        Some((p, f)) => (format!("{p}/"), f),
        None => (String::new(), name),
    };
    if file.contains('/') || file.is_empty() {
        return None;
    }
    let dir = dirs(cfg).into_iter().find(|(p, _)| *p == prefix)?.1;
    let path = dir.join(file);
    path.is_file().then_some(path)
}

fn tail(path: &Path) -> std::io::Result<(String, u64, bool)> {
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let start = size.saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    f.take(TAIL_BYTES).read_to_end(&mut buf)?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if start > 0
        && let Some(i) = text.find('\n')
    {
        text = text[i + 1..].to_string(); // the first line is cut in half
    }
    Ok((text, size, start > 0))
}

pub fn file(cfg: &Config, name: &str) -> Result<Value, String> {
    let path = resolve(cfg, name).ok_or_else(|| "no such log file".to_string())?;
    let (text, size, truncated) = tail(&path).map_err(|e| e.to_string())?;
    Ok(json!({ "name": name, "size": size, "truncated": truncated, "text": text }))
}

/// Empty the activity log (no `file`) or truncate one file.
pub fn clear(cfg: &Config, name: &str) -> Result<(), String> {
    if name.is_empty() {
        logs::clear();
        return Ok(());
    }
    let path = resolve(cfg, name).ok_or_else(|| "no such log file".to_string())?;
    std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_and_names() {
        assert_eq!(param("a=1&q=x%20y+z&b=", "q"), "x y z");
        assert_eq!(param("a=1", "b"), "");
        let dir = std::env::temp_dir().join(format!("rustamp-logapi-{}", std::process::id()));
        let cfg = Config {
            data_root: Some(dir.clone()),
            ..Default::default()
        };
        std::fs::create_dir_all(cfg.logs_dir()).unwrap();
        std::fs::write(cfg.logs_dir().join("a.local.log"), "one\ntwo\n").unwrap();
        assert!(resolve(&cfg, "a.local.log").is_some());
        assert!(resolve(&cfg, "../x").is_none());
        assert!(resolve(&cfg, "nginx/../../x").is_none());
        assert!(resolve(&cfg, "C:\\x").is_none());
        assert_eq!(file(&cfg, "a.local.log").unwrap()["text"], "one\ntwo\n");
        clear(&cfg, "a.local.log").unwrap();
        assert_eq!(file(&cfg, "a.local.log").unwrap()["size"], 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
