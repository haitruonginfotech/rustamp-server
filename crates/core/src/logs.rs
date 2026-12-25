//! A small in-memory activity log shared by the gateway and the daemon, mirrored to files under `<root>/logs`.
//!
//! Entries carry a source ("gateway", "php", "database", "webserver", "app", "system"), the website they belong to (may be
//! empty) and a level. The UI polls `since(id)` to follow along; the newest `CAP` entries are kept.

use std::{
    collections::VecDeque,
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

const CAP: usize = 4000;
const MAX_MSG: usize = 4000;
const ROTATE_AT: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: u64,
    pub ts: u64,
    pub level: &'static str,
    pub source: &'static str,
    pub site: String,
    pub msg: String,
}

struct Store {
    next: u64,
    buf: VecDeque<Entry>,
    dir: Option<PathBuf>,
}

fn store() -> &'static Mutex<Store> {
    static S: OnceLock<Mutex<Store>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(Store {
            next: 1,
            buf: VecDeque::new(),
            dir: None,
        })
    })
}

/// Where the mirror files go. Without it entries live in memory only.
pub fn set_dir(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    store().lock().unwrap().dir = Some(dir);
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn clip(s: &str) -> String {
    let s = s.trim_end();
    if s.len() <= MAX_MSG {
        return s.to_string();
    }
    let mut n = MAX_MSG;
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    format!("{}… (+{} bytes)", &s[..n], s.len() - n)
}

fn stamp(ts: u64) -> String {
    let secs = ts / 1000;
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    let days = (secs / 86400) as i64;
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{mo:02}-{d:02} {h:02}:{m:02}:{s:02}.{:03}Z",
        ts % 1000
    )
}

fn mirror(dir: &std::path::Path, e: &Entry) {
    let name = if e.source == "gateway" {
        "access.log"
    } else {
        "rustamp.log"
    };
    let path = dir.join(name);
    if std::fs::metadata(&path)
        .map(|m| m.len() > ROTATE_AT)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&path, dir.join(format!("{name}.1")));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let site = if e.site.is_empty() {
            String::new()
        } else {
            format!(" [{}]", e.site)
        };
        let _ = writeln!(
            f,
            "{} {:<5} {}{} {}",
            stamp(e.ts),
            e.level.to_ascii_uppercase(),
            e.source,
            site,
            e.msg.replace('\n', "\n    ")
        );
    }
}

/// Record one entry. `level` is "info", "warn" or "error".
pub fn push(level: &'static str, source: &'static str, site: &str, msg: &str) {
    let level = match level {
        "error" => "error",
        "warn" => "warn",
        _ => "info",
    };
    let msg = clip(msg);
    if msg.is_empty() {
        return;
    }
    let mut s = store().lock().unwrap();
    let e = Entry {
        id: s.next,
        ts: now_ms(),
        level,
        source,
        site: site.to_ascii_lowercase(),
        msg,
    };
    s.next += 1;
    if let Some(dir) = s.dir.clone() {
        mirror(&dir, &e);
    }
    if s.buf.len() >= CAP {
        s.buf.pop_front();
    }
    s.buf.push_back(e);
}

pub fn info(source: &'static str, site: &str, msg: &str) {
    push("info", source, site, msg)
}
pub fn warn(source: &'static str, site: &str, msg: &str) {
    push("warn", source, site, msg)
}
pub fn error(source: &'static str, site: &str, msg: &str) {
    push("error", source, site, msg)
}

pub struct Filter<'a> {
    pub after: u64,
    pub source: &'a str,
    pub site: &'a str,
    /// Lowest level to show: "info" (everything), "warn" or "error".
    pub level: &'a str,
    pub q: &'a str,
    pub limit: usize,
}

fn rank(l: &str) -> u8 {
    match l {
        "error" => 2,
        "warn" => 1,
        _ => 0,
    }
}

/// Entries newer than `after` that pass the filter, oldest first, at most `limit` (the newest ones win), plus the newest id.
pub fn since(f: &Filter) -> (Vec<Entry>, u64) {
    let s = store().lock().unwrap();
    let last = s.next - 1;
    let q = f.q.to_lowercase();
    let min = rank(f.level);
    let mut out: Vec<Entry> = s
        .buf
        .iter()
        .rev()
        .take_while(|e| e.id > f.after)
        .filter(|e| {
            (f.source.is_empty() || e.source == f.source)
                && (f.site.is_empty() || e.site == f.site)
                && rank(e.level) >= min
                && (q.is_empty() || e.msg.to_lowercase().contains(&q) || e.site.contains(&q))
        })
        .take(f.limit.max(1))
        .cloned()
        .collect();
    out.reverse();
    (out, last)
}

pub fn clear() {
    store().lock().unwrap().buf.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_ids() {
        clear();
        let base = since(&Filter {
            after: 0,
            source: "",
            site: "",
            level: "info",
            q: "",
            limit: 10,
        })
        .1;
        info("gateway", "A.local", "GET / 200");
        warn("php", "a.local", "Notice: x");
        error("system", "", "boom");
        let all = since(&Filter {
            after: base,
            source: "",
            site: "",
            level: "info",
            q: "",
            limit: 10,
        })
        .0;
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].site, "a.local");
        let only = since(&Filter {
            after: base,
            source: "",
            site: "",
            level: "warn",
            q: "",
            limit: 10,
        })
        .0;
        assert_eq!(only.len(), 2);
        let q = since(&Filter {
            after: base,
            source: "php",
            site: "a.local",
            level: "info",
            q: "NOTICE",
            limit: 10,
        })
        .0;
        assert_eq!(q.len(), 1);
        let (none, last) = since(&Filter {
            after: base + 3,
            source: "",
            site: "",
            level: "info",
            q: "",
            limit: 10,
        });
        assert!(none.is_empty() && last == base + 3);
        assert_eq!(stamp(0), "1970-01-01 00:00:00.000Z");
        assert!(clip(&"é".repeat(5000)).len() < 4100);
    }
}
