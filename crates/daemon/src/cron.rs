//! Per-site scheduled jobs ("cron"), set up like cPanel: five fields (minute hour day month weekday) and a command.
//! Jobs live in `<data>/cron.json` and run while the daemon runs, in the site's folder with the site's PHP.
//! Kinds: `php` (arguments for the site's PHP CLI, e.g. `artisan schedule:run`), `url` (a path on the site itself,
//! e.g. `/wp-cron.php`) and `shell` (any command line). A job that is still running is not started twice.

use crate::state::Daemon;
use hyper::StatusCode;
use rustamp_core::{Config, SiteKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

type Reply = Result<Value, (StatusCode, String)>;

fn fail(code: StatusCode, m: impl ToString) -> (StatusCode, String) {
    (code, m.to_string())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// Unix seconds when it started.
    pub at: u64,
    pub ok: bool,
    pub ms: u64,
    pub code: Option<i32>,
    /// The last part of what it printed.
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub domain: String,
    pub name: String,
    /// `php` | `url` | `shell`
    pub kind: String,
    pub command: String,
    /// Five cPanel-style fields, or an alias such as `@hourly`.
    pub schedule: String,
    pub enabled: bool,
    /// Seconds before a run is stopped.
    pub timeout: u64,
    #[serde(default)]
    pub last: Option<Run>,
}

// ---------------------------------------------------------------- schedule

#[derive(Debug, Clone, PartialEq)]
pub struct Sched {
    min: u64,
    hour: u32,
    dom: u32,
    mon: u32,
    dow: u32,
    dom_star: bool,
    dow_star: bool,
}

fn alias(s: &str) -> Option<&'static str> {
    Some(match s {
        "@hourly" => "0 * * * *",
        "@daily" | "@midnight" => "0 0 * * *",
        "@weekly" => "0 0 * * 0",
        "@monthly" => "0 0 1 * *",
        "@yearly" | "@annually" => "0 0 1 1 *",
        _ => return None,
    })
}

/// One field to a bit mask. Accepts `*`, `*/n`, `a`, `a-b`, `a-b/n` and comma lists.
fn field(text: &str, lo: u32, hi: u32, what: &str) -> Result<u64, String> {
    let mut mask = 0u64;
    for part in text.split(',') {
        if part.is_empty() {
            return Err(format!("{what}: empty entry in \"{text}\""));
        }
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (
                r,
                s.parse::<u32>()
                    .map_err(|_| format!("{what}: \"{s}\" is not a number"))?,
            ),
            None => (part, 1),
        };
        if step == 0 {
            return Err(format!("{what}: the step cannot be 0"));
        }
        let (a, b) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (
                a.parse::<u32>()
                    .map_err(|_| format!("{what}: \"{a}\" is not a number"))?,
                b.parse::<u32>()
                    .map_err(|_| format!("{what}: \"{b}\" is not a number"))?,
            )
        } else {
            let v = range
                .parse::<u32>()
                .map_err(|_| format!("{what}: \"{range}\" is not a number"))?;
            (v, if part.contains('/') { hi } else { v })
        };
        // weekday 7 is Sunday too
        let (a, b) = if what == "weekday" && b == 7 && a <= 7 {
            (a, 7)
        } else {
            (a, b)
        };
        if a < lo || b > hi || a > b {
            return Err(format!("{what}: {part} is outside {lo}-{hi}"));
        }
        let mut v = a;
        while v <= b {
            mask |= 1 << v;
            v += step;
        }
    }
    Ok(mask)
}

pub fn parse(s: &str) -> Result<Sched, String> {
    let s = s.trim();
    let expanded = alias(s).unwrap_or(s);
    let f: Vec<&str> = expanded.split_whitespace().collect();
    if f.len() != 5 {
        return Err(
            "a schedule has five fields: minute hour day month weekday (for example */5 * * * *)"
                .into(),
        );
    }
    let dow_raw = field(f[4], 0, 7, "weekday")?;
    // 7 and 0 are both Sunday
    let dow = ((dow_raw & 0x7f) | if dow_raw & (1 << 7) != 0 { 1 } else { 0 }) as u32;
    Ok(Sched {
        min: field(f[0], 0, 59, "minute")?,
        hour: field(f[1], 0, 23, "hour")? as u32,
        dom: field(f[2], 1, 31, "day")? as u32,
        mon: field(f[3], 1, 12, "month")? as u32,
        dow,
        dom_star: f[2].starts_with('*'),
        dow_star: f[4].starts_with('*'),
    })
}

/// 0 = Sunday.
fn weekday(y: u32, m: u32, d: u32) -> u32 {
    const T: [u32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    (y + y / 4 - y / 100 + y / 400 + T[(m - 1) as usize] + d) % 7
}

impl Sched {
    pub fn matches(&self, y: u32, mo: u32, d: u32, h: u32, mi: u32) -> bool {
        if self.min & (1 << mi) == 0 || self.hour & (1 << h) == 0 || self.mon & (1 << mo) == 0 {
            return false;
        }
        let (dom_ok, dow_ok) = (
            self.dom & (1 << d) != 0,
            self.dow & (1 << weekday(y, mo, d)) != 0,
        );
        // like cron: when both day fields are restricted, either one is enough
        match (self.dom_star, self.dow_star) {
            (true, true) => true,
            (true, false) => dow_ok,
            (false, true) => dom_ok,
            (false, false) => dom_ok || dow_ok,
        }
    }
}

// ---------------------------------------------------------------- storage

static LOCK: Mutex<()> = Mutex::new(());

fn file(dir: &Path) -> PathBuf {
    dir.join("cron.json")
}

pub fn load(dir: &Path) -> Vec<Job> {
    std::fs::read_to_string(file(dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(dir: &Path, jobs: &[Job]) -> Result<(), String> {
    let tmp = dir.join("cron.json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(jobs).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file(dir)).map_err(|e| e.to_string())
}

/// Edits the stored list under the lock.
fn edit<T>(
    dir: &Path,
    f: impl FnOnce(&mut Vec<Job>) -> Result<T, (StatusCode, String)>,
) -> Result<T, (StatusCode, String)> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut jobs = load(dir);
    let r = f(&mut jobs)?;
    save(dir, &jobs).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(r)
}

/// Called when a site is deleted: its jobs go with it.
pub fn remove_site(dir: &Path, domain: &str) {
    let _ = edit(dir, |j| {
        j.retain(|x| x.domain != domain);
        Ok(())
    });
}

fn running() -> &'static Mutex<HashSet<String>> {
    static R: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashSet::new()))
}

// ---------------------------------------------------------------- running a job

fn work_dir(cfg: &Config, domain: &str) -> Option<PathBuf> {
    let site = cfg.sites.iter().find(|s| s.domain == domain)?;
    let root = match &site.kind {
        SiteKind::Php { root, .. } | SiteKind::Static { root } | SiteKind::App { root, .. } => {
            root.clone()
        }
        SiteKind::Proxy { .. } => return None,
    };
    // Laravel is served from <project>/public but its artisan sits one level up
    if root.file_name().map(|n| n == "public").unwrap_or(false)
        && root
            .parent()
            .map(|p| p.join("artisan").is_file())
            .unwrap_or(false)
    {
        return root.parent().map(Path::to_path_buf);
    }
    Some(root)
}

fn php_dir(cfg: &Config, domain: &str) -> Option<PathBuf> {
    cfg.sites.iter().find(|s| s.domain == domain).and_then(|s| {
        if let SiteKind::Php { php_dir, .. } = &s.kind {
            Some(php_dir.clone())
        } else {
            None
        }
    })
}

fn with_path(dirs: &[PathBuf]) -> Option<std::ffi::OsString> {
    let mut v: Vec<PathBuf> = dirs.to_vec();
    v.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(v).ok()
}

/// Splits a command line into words; double and single quotes group words.
pub fn words(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut q, mut any) = (Vec::new(), String::new(), None::<char>, false);
    for c in s.chars() {
        match (q, c) {
            (Some(x), c) if c == x => q = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                q = Some(c);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn tail(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.len() <= max {
        return s.to_string();
    }
    let mut i = s.len() - max;
    while !s.is_char_boundary(i) {
        i += 1;
    }
    format!("…{}", &s[i..])
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

async fn run_process(mut c: tokio::process::Command, secs: u64) -> (bool, Option<i32>, String) {
    c.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    match tokio::time::timeout(Duration::from_secs(secs), async {
        c.spawn()?.wait_with_output().await
    })
    .await
    {
        Err(_) => (false, None, format!("stopped after {secs} s (timeout)")),
        Ok(Err(e)) => (false, None, format!("could not start: {e}")),
        Ok(Ok(o)) => (
            o.status.success(),
            o.status.code(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        ),
    }
}

/// GET `path` on the site itself over HTTPS on this machine (trusting RUSTAMP's own CA).
async fn http_get(
    d: &Arc<Daemon>,
    cfg: &Config,
    domain: &str,
    path: &str,
    secs: u64,
) -> (bool, Option<i32>, String) {
    use http_body_util::{BodyExt, Empty};
    use hyper_util::rt::TokioIo;
    use rustls_pki_types::{CertificateDer, ServerName, pem::PemObject};
    let go = async {
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(d.ca_pem().as_bytes()).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        #[allow(deprecated)]
        let mut c = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
        c.alpn_protocols = vec![b"http/1.1".to_vec()];
        let tcp = tokio::net::TcpStream::connect(("127.0.0.1", cfg.https_port))
            .await
            .map_err(|e| format!("cannot reach the local gateway: {e}"))?;
        let io = tokio_rustls::TlsConnector::from(Arc::new(c))
            .connect(
                ServerName::try_from(domain.to_string()).map_err(|e| e.to_string())?,
                tcp,
            )
            .await
            .map_err(|e| e.to_string())?;
        let (mut s, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io))
            .await
            .map_err(|e| e.to_string())?;
        tokio::spawn(conn);
        let req = hyper::Request::builder()
            .uri(path)
            .header("host", domain)
            .header("user-agent", "RUSTAMP-Cron")
            .body(Empty::<bytes::Bytes>::new())
            .map_err(|e| e.to_string())?;
        let res = s.send_request(req).await.map_err(|e| e.to_string())?;
        let code = res.status().as_u16();
        let body = res
            .into_body()
            .collect()
            .await
            .map_err(|e| e.to_string())?
            .to_bytes();
        Ok::<_, String>((
            code,
            String::from_utf8_lossy(&body[..body.len().min(4000)]).into_owned(),
        ))
    };
    match tokio::time::timeout(Duration::from_secs(secs), go).await {
        Err(_) => (false, None, format!("stopped after {secs} s (timeout)")),
        Ok(Err(e)) => (false, None, e),
        Ok(Ok((code, body))) => (
            code < 400,
            Some(code as i32),
            format!("HTTP {code}\n{body}"),
        ),
    }
}

async fn execute(d: &Arc<Daemon>, cfg: &Config, job: &Job) -> Run {
    let started = Instant::now();
    let at = now_secs();
    let dir = work_dir(cfg, &job.domain);
    let (ok, code, out) = match job.kind.as_str() {
        "url" => {
            let path = if job.command.starts_with('/') {
                job.command.clone()
            } else {
                format!("/{}", job.command)
            };
            http_get(d, cfg, &job.domain, &path, job.timeout).await
        }
        "php" => match (php_dir(cfg, &job.domain), dir) {
            (Some(pd), Some(wd)) => {
                let exe = pd.join(if cfg!(windows) { "php.exe" } else { "php" });
                if !exe.is_file() {
                    (
                        false,
                        None,
                        format!("php CLI not found in {}", pd.display()),
                    )
                } else {
                    let _ = crate::phpman::ensure_ini(&pd);
                    let mut c = tokio::process::Command::new(&exe);
                    c.args(words(&job.command)).current_dir(&wd);
                    if let Some(p) = with_path(&[pd]) {
                        c.env("PATH", p);
                    }
                    run_process(c, job.timeout).await
                }
            }
            _ => (false, None, "this site has no PHP runtime".to_string()),
        },
        _ => match dir {
            Some(wd) => {
                let mut extra = Vec::new();
                if let Some(pd) = php_dir(cfg, &job.domain) {
                    extra.push(pd);
                }
                if let Some(site) = cfg.sites.iter().find(|s| s.domain == job.domain)
                    && let SiteKind::App {
                        runtime_dir: Some(rd),
                        ..
                    } = &site.kind
                {
                    extra.push(rd.clone());
                }
                #[cfg(windows)]
                let mut c = {
                    let mut c = tokio::process::Command::new("cmd");
                    c.args(["/D", "/S", "/C"])
                        .raw_arg(format!("\"{}\"", job.command));
                    c
                };
                #[cfg(not(windows))]
                let mut c = {
                    let mut c = tokio::process::Command::new("sh");
                    c.arg("-c").arg(&job.command);
                    c
                };
                c.current_dir(&wd);
                if let Some(p) = with_path(&extra) {
                    c.env("PATH", p);
                }
                run_process(c, job.timeout).await
            }
            None => (false, None, "this site has no folder to run in".to_string()),
        },
    };
    Run {
        at,
        ok,
        ms: started.elapsed().as_millis() as u64,
        code,
        output: tail(&out, 4000),
    }
}

/// Runs a job now (scheduled or by hand) and stores the result. `Err` when it is already running.
pub async fn run_job(d: &Arc<Daemon>, id: &str) -> Reply {
    let cfg = d.config().await;
    let job = load(&d.dir)
        .into_iter()
        .find(|j| j.id == id)
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such job"))?;
    if cfg
        .sites
        .iter()
        .find(|s| s.domain == job.domain)
        .map(|s| s.stopped)
        .unwrap_or(true)
    {
        return Err(fail(
            StatusCode::CONFLICT,
            format!("{} is stopped: start the site first", job.domain),
        ));
    }
    if !running()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(job.id.clone())
    {
        return Err(fail(StatusCode::CONFLICT, "this job is still running"));
    }
    let run = execute(d, &cfg, &job).await;
    running()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&job.id);
    let line = format!(
        "job \"{}\" {} in {} ms{}",
        job.name,
        if run.ok { "finished" } else { "failed" },
        run.ms,
        run.code.map(|c| format!(" (exit {c})")).unwrap_or_default()
    );
    if run.ok {
        rustamp_core::logs::info("cron", &job.domain, &line);
    } else {
        rustamp_core::logs::error(
            "cron",
            &job.domain,
            &format!("{line}: {}", run.output.lines().next().unwrap_or("")),
        );
    }
    let r2 = run.clone();
    let _ = edit(&d.dir, |jobs| {
        if let Some(j) = jobs.iter_mut().find(|j| j.id == job.id) {
            j.last = Some(r2);
        }
        Ok(())
    });
    Ok(json!(run))
}

/// Checks the clock; once per minute starts every job that is due.
pub async fn scheduler(d: Arc<Daemon>) {
    let mut last = None;
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let (y, mo, dd, h, mi, _) = crate::sqlbackup::local_parts();
        if last == Some((y, mo, dd, h, mi)) {
            continue;
        }
        last = Some((y, mo, dd, h, mi));
        let cfg = d.config().await;
        for job in load(&d.dir) {
            if !job.enabled
                || cfg
                    .sites
                    .iter()
                    .find(|s| s.domain == job.domain)
                    .map(|s| s.stopped)
                    .unwrap_or(true)
            {
                continue;
            }
            if parse(&job.schedule)
                .map(|s| s.matches(y, mo, dd, h, mi))
                .unwrap_or(false)
            {
                let d = d.clone();
                tokio::spawn(async move {
                    let _ = run_job(&d, &job.id).await;
                });
            }
        }
    }
}

// ---------------------------------------------------------------- API

fn check(cfg: &Config, j: &Job) -> Result<(), (StatusCode, String)> {
    let bad = |m: &str| Err(fail(StatusCode::BAD_REQUEST, m));
    let Some(site) = cfg.sites.iter().find(|s| s.domain == j.domain) else {
        return Err(fail(StatusCode::NOT_FOUND, "no such site"));
    };
    if !["php", "url", "shell"].contains(&j.kind.as_str()) {
        return bad("the type must be php, url or shell");
    }
    if j.command.trim().is_empty() {
        return bad("enter the command");
    }
    if j.command.len() > 2000 || j.command.contains(['\n', '\r', '\0']) {
        return bad("the command must be one line, up to 2000 characters");
    }
    if j.kind == "php" && !matches!(site.kind, SiteKind::Php { .. }) {
        return bad("PHP commands need a PHP site");
    }
    if j.kind == "shell" && matches!(site.kind, SiteKind::Proxy { .. }) {
        return bad("this site has no folder to run a command in");
    }
    if j.kind == "url" && !j.command.starts_with('/') {
        return bad("a URL job is a path on the site, starting with /, for example /wp-cron.php");
    }
    if !(1..=86400).contains(&j.timeout) {
        return bad("the timeout must be between 1 and 86400 seconds");
    }
    parse(&j.schedule).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    Ok(())
}

pub async fn list(d: &Arc<Daemon>) -> Value {
    let cfg = d.config().await;
    let busy = running().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let jobs: Vec<Value> = load(&d.dir)
        .into_iter()
        .map(|j| {
            let stopped = cfg
                .sites
                .iter()
                .find(|s| s.domain == j.domain)
                .map(|s| s.stopped);
            let mut v = json!(j);
            v["running"] = json!(busy.contains(&j.id));
            v["site_missing"] = json!(stopped.is_none());
            v["site_stopped"] = json!(stopped.unwrap_or(false));
            v
        })
        .collect();
    let sites: Vec<Value> = cfg
        .sites
        .iter()
        .map(|s| {
            let kind = match &s.kind {
                SiteKind::Php { .. } => "php",
                SiteKind::Static { .. } => "static",
                SiteKind::App { .. } => "app",
                SiteKind::Proxy { .. } => "proxy",
            };
            json!({ "domain": s.domain, "kind": kind, "stopped": s.stopped })
        })
        .collect();
    json!({ "jobs": jobs, "sites": sites })
}

fn text(v: &Value, k: &str) -> Option<String> {
    v[k].as_str().map(|s| s.trim().to_string())
}

pub async fn create(d: &Arc<Daemon>, v: &Value) -> Reply {
    let cfg = d.config().await;
    let kind = text(v, "kind").unwrap_or_else(|| "shell".into());
    let command = text(v, "command").unwrap_or_default();
    let mut id = [0u8; 4];
    getrandom::fill(&mut id).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let job = Job {
        id: id.iter().map(|b| format!("{b:02x}")).collect(),
        domain: text(v, "domain").unwrap_or_default(),
        name: text(v, "name")
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| command.chars().take(40).collect()),
        kind,
        command,
        schedule: text(v, "schedule").unwrap_or_default(),
        enabled: v["enabled"].as_bool().unwrap_or(true),
        timeout: v["timeout"].as_u64().unwrap_or(300),
        last: None,
    };
    check(&cfg, &job)?;
    edit(&d.dir, |jobs| {
        jobs.push(job.clone());
        Ok(())
    })?;
    rustamp_core::logs::info(
        "cron",
        &job.domain,
        &format!("job \"{}\" added ({})", job.name, job.schedule),
    );
    Ok(json!(job))
}

pub async fn update(d: &Arc<Daemon>, id: &str, v: &Value) -> Reply {
    let cfg = d.config().await;
    edit(&d.dir, |jobs| {
        let j = jobs
            .iter_mut()
            .find(|j| j.id == id)
            .ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such job"))?;
        let mut n = j.clone();
        if let Some(x) = text(v, "name").filter(|x| !x.is_empty()) {
            n.name = x;
        }
        if let Some(x) = text(v, "kind") {
            n.kind = x;
        }
        if let Some(x) = text(v, "command") {
            n.command = x;
        }
        if let Some(x) = text(v, "schedule") {
            n.schedule = x;
        }
        if let Some(x) = v["enabled"].as_bool() {
            n.enabled = x;
        }
        if let Some(x) = v["timeout"].as_u64() {
            n.timeout = x;
        }
        check(&cfg, &n)?;
        *j = n.clone();
        Ok(json!(n))
    })
}

pub async fn delete(d: &Arc<Daemon>, id: &str) -> Reply {
    edit(&d.dir, |jobs| {
        let before = jobs.len();
        jobs.retain(|j| j.id != id);
        if jobs.len() == before {
            return Err(fail(StatusCode::NOT_FOUND, "no such job"));
        }
        Ok(json!({ "deleted": id }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules_like_cpanel() {
        let m = |s: &str, y, mo, d, h, mi| parse(s).unwrap().matches(y, mo, d, h, mi);
        // 2026-12-11 is a Friday
        assert_eq!(weekday(2026, 12, 11), 5);
        assert_eq!(weekday(2000, 1, 1), 6);
        assert!(m("* * * * *", 2026, 12, 11, 8, 3));
        assert!(m("*/5 * * * *", 2026, 12, 11, 8, 15) && !m("*/5 * * * *", 2026, 12, 11, 8, 16));
        assert!(m("15 21 * * *", 2026, 12, 11, 21, 15) && !m("15 21 * * *", 2026, 12, 11, 21, 16));
        assert!(
            m("0 9-17 * * 1-5", 2026, 12, 11, 17, 0) && !m("0 9-17 * * 1-5", 2026, 12, 11, 18, 0)
        );
        assert!(!m("0 9-17 * * 1-5", 2026, 12, 12, 10, 0)); // Saturday
        assert!(m("30 23 25 * *", 2026, 12, 25, 23, 30));
        assert!(m("0 0 * * 7", 2026, 12, 13, 0, 0) && m("0 0 * * 0", 2026, 12, 13, 0, 0)); // Sunday
        assert!(m("0,30 * * * *", 2026, 12, 11, 5, 30) && !m("0,30 * * * *", 2026, 12, 11, 5, 29));
        assert!(
            m("10-20/5 * * * *", 2026, 12, 11, 5, 15) && !m("10-20/5 * * * *", 2026, 12, 11, 5, 16)
        );
        assert!(m("0 0 1 1 *", 2027, 1, 1, 0, 0) && !m("0 0 1 1 *", 2027, 2, 1, 0, 0));
        // both day fields set: either matches
        assert!(
            m("0 0 13 * 5", 2026, 12, 11, 0, 0)
                && m("0 0 13 * 5", 2026, 12, 13, 0, 0)
                && !m("0 0 13 * 5", 2026, 12, 12, 0, 0)
        );
        assert!(m("@hourly", 2026, 12, 11, 7, 0) && !m("@hourly", 2026, 12, 11, 7, 1));
        assert!(
            m("@daily", 2026, 12, 11, 0, 0)
                && m("@weekly", 2026, 12, 13, 0, 0)
                && m("@monthly", 2026, 12, 1, 0, 0)
        );
        for bad in [
            "",
            "* * * *",
            "* * * * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "* * * * 8",
            "*/0 * * * *",
            "a * * * *",
            "5-1 * * * *",
            "1,,2 * * * *",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn command_words() {
        assert_eq!(
            words("artisan schedule:run"),
            vec!["artisan", "schedule:run"]
        );
        assert_eq!(
            words("wp.php --msg \"hello world\" 'a b' \"\""),
            vec!["wp.php", "--msg", "hello world", "a b", ""]
        );
        assert_eq!(tail("abcdef", 3), "…def");
        assert_eq!(tail("ab", 3), "ab");
    }
}
