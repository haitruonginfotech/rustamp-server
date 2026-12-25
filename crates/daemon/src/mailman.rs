//! Mail for local sites: Mailpit (MIT, one small binary) catches everything PHP sends, so a WooCommerce checkout or a
//! password reset can be inspected without anything leaving the computer. Each site chooses what else happens to its mail:
//! nothing, pass it on to the recipients listed on the Mail page, or pass it on to everyone (the Mail page holds the default).
//! Mailpit has no per-site rules, so sites reach it through three doors on loopback: its own SMTP port (keep only), and two
//! RUSTAMP doors (`smtp_port + 1` = listed recipients, `smtp_port + 2` = everyone) that hand every message to Mailpit and then
//! ask it to release the allowed recipients through the SMTP server. Settings live in `<data>/mail.json`; the SMTP password
//! is sealed like the remote-database passwords and handed to Mailpit through its environment, never written to a file.
//!
//! Mailpit is downloaded on first use (a pinned version with its SHA-256) into `<root>/bin/mailpit`, listens on
//! 127.0.0.1 only, and every installed PHP gets `SMTP=127.0.0.1` / `smtp_port` in its php.ini while Mail is on.

use crate::{
    phpman::{self, Job},
    secret,
    state::Daemon,
};
use hyper::StatusCode;
use rustamp_core::Config;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::Command,
};

type Reply = Result<Value, (StatusCode, String)>;

/// Used when GitHub cannot be asked for the newest release (offline, rate limit): a known version with its SHA-256.
pub const FALLBACK_VERSION: &str = "1.34.1";
const FALLBACK_SHA256: &str = "6a562cb4d37d5806fa024e0614de7513e0b132934d47bd9b249bed1ff31eced3";
const FALLBACK_URL: &str =
    "https://github.com/axllent/mailpit/releases/download/v1.34.1/mailpit-windows-amd64.zip";
const FALLBACK_SIZE: u64 = 11_348_991;
const LATEST_API: &str = "https://api.github.com/repos/axllent/mailpit/releases/latest";
const DOWNLOAD_PREFIX: &str = "https://github.com/axllent/mailpit/releases/download/";
pub const HOME: &str = "https://mailpit.axllent.org/";
/// Older program folders kept next to the newest one, so a bad update can be undone by hand.
const KEEP: usize = 2;
pub const SMTP_PORT: u16 = 1025;
pub const UI_PORT: u16 = 8025;
const JOB: &str = "mail:mailpit";

fn fail(code: StatusCode, m: impl ToString) -> (StatusCode, String) {
    (code, m.to_string())
}

// ---------------------------------------------------------------- settings

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relay {
    /// What a site gets when it has not chosen: `off` (kept here only) | `matching` (also passed on to `only`) | `all`.
    pub mode: String,
    pub host: String,
    pub port: u16,
    /// `none` | `starttls` | `tls`
    pub security: String,
    /// `none` | `plain` | `login`
    pub auth: String,
    pub user: String,
    /// Sealed (see `secret`), never sent to the UI.
    #[serde(default)]
    pub pass: String,
    /// Recipients that may leave in `matching` mode: addresses (`me@x.com`) or whole domains (`x.com`), comma separated.
    pub only: String,
}

impl Default for Relay {
    fn default() -> Self {
        Self {
            mode: "off".into(),
            host: String::new(),
            port: 587,
            security: "starttls".into(),
            auth: "plain".into(),
            user: String::new(),
            pass: String::new(),
            only: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "d_smtp")]
    pub smtp_port: u16,
    #[serde(default = "d_ui")]
    pub ui_port: u16,
    #[serde(default)]
    pub relay: Relay,
}

fn d_smtp() -> u16 {
    SMTP_PORT
}
fn d_ui() -> u16 {
    UI_PORT
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            smtp_port: SMTP_PORT,
            ui_port: UI_PORT,
            relay: Relay::default(),
        }
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join("mail.json")
}

pub fn load(dir: &Path) -> Settings {
    std::fs::read_to_string(file(dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(dir: &Path, s: &Settings) -> Result<(), String> {
    let tmp = dir.join("mail.json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(s).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file(dir)).map_err(|e| e.to_string())
}

fn clean(v: &str, max: usize, what: &str) -> Result<String, String> {
    let v = v.trim();
    if v.chars().count() > max || v.chars().any(|c| c.is_control()) {
        return Err(format!("{what} is too long or has control characters"));
    }
    Ok(v.to_string())
}

/// `me@x.com, shop.test` → a Go regular expression that matches exactly those addresses / every address at those domains.
pub fn only_regex(list: &str) -> Result<String, String> {
    let mut parts = Vec::new();
    for e in list
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        if e.len() > 254
            || !e.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(b, b'.' | b'-' | b'_' | b'+' | b'%' | b'@' | b'*')
            })
        {
            return Err(format!("\"{e}\" is not an address or a domain"));
        }
        let esc = |s: &str| s.replace('.', "\\.").replace('+', "\\+").replace('*', ".*");
        parts.push(if let Some((local, dom)) = e.split_once('@') {
            if dom.is_empty() || dom.contains('@') {
                return Err(format!("\"{e}\" is not an address or a domain"));
            }
            if local.is_empty() {
                format!(".*@{}", esc(dom))
            } else {
                format!("{}@{}", esc(local), esc(dom))
            }
        } else {
            format!(".*@{}", esc(e))
        });
    }
    if parts.is_empty() {
        return Err("list at least one address or domain that may receive real mail".into());
    }
    Ok(format!("(?i)^(?:{})$", parts.join("|")))
}

fn check_relay(r: &Relay) -> Result<(), String> {
    if !matches!(r.mode.as_str(), "off" | "matching" | "all") {
        return Err("mode must be off, matching or all".into());
    }
    if !matches!(r.security.as_str(), "none" | "starttls" | "tls") {
        return Err("security must be none, starttls or tls".into());
    }
    if !matches!(r.auth.as_str(), "none" | "plain" | "login") {
        return Err("auth must be none, plain or login".into());
    }
    if r.port == 0 {
        return Err("bad SMTP port".into());
    }
    if !r.host.is_empty()
        && !r
            .host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
    {
        return Err("bad SMTP host".into());
    }
    if r.mode != "off" && r.host.is_empty() {
        return Err("enter the SMTP server first".into());
    }
    if r.mode != "off" && r.auth != "none" && r.user.is_empty() {
        return Err("this login needs a user name".into());
    }
    if r.mode == "matching" {
        only_regex(&r.only)?;
    }
    Ok(())
}

/// The relay as Mailpit environment variables (`MP_SMTP_RELAY_*`); empty when no SMTP server is set.
fn relay_env(r: &Relay) -> Result<Vec<(String, String)>, String> {
    if r.host.is_empty() {
        return Ok(vec![]);
    }
    let mut e = vec![
        ("MP_SMTP_RELAY_HOST".to_string(), r.host.clone()),
        ("MP_SMTP_RELAY_PORT".to_string(), r.port.to_string()),
    ];
    match r.security.as_str() {
        "starttls" => e.push(("MP_SMTP_RELAY_STARTTLS".into(), "true".into())),
        "tls" => e.push(("MP_SMTP_RELAY_TLS".into(), "true".into())),
        _ => {}
    }
    if r.auth != "none" {
        e.push(("MP_SMTP_RELAY_AUTH".into(), r.auth.clone()));
        e.push(("MP_SMTP_RELAY_USERNAME".into(), r.user.clone()));
        e.push(("MP_SMTP_RELAY_PASSWORD".into(), secret::reveal(&r.pass)?));
    }
    Ok(e)
}

// ---------------------------------------------------------------- per-site mode

fn mode_ok(m: &str) -> bool {
    matches!(m, "off" | "matching" | "all")
}

/// The door a site hands its mail to: Mailpit itself (keep only) or one of the two RUSTAMP doors in front of it.
pub fn door_port(s: &Settings, mode: &str) -> u16 {
    match mode {
        "matching" => s.smtp_port + 1,
        "all" => s.smtp_port + 2,
        _ => s.smtp_port,
    }
}

fn only_list(list: &str) -> Vec<String> {
    list.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// `*` matches any run of characters.
fn glob(p: &str, s: &str) -> bool {
    match p.split_once('*') {
        None => p == s,
        Some((head, rest)) => {
            let Some(tail) = s.strip_prefix(head) else {
                return false;
            };
            if rest.is_empty() {
                return true;
            }
            (0..=tail.len()).any(|i| tail.is_char_boundary(i) && glob(rest, &tail[i..]))
        }
    }
}

/// May mail to `addr` leave the computer in `matching` mode? Same rules as the list on the Mail page: an address, or a whole domain.
pub fn may_leave(list: &str, addr: &str) -> bool {
    let a = addr.trim().to_ascii_lowercase();
    let Some((_, dom)) = a.rsplit_once('@') else {
        return false;
    };
    only_list(list).iter().any(|e| match e.split_once('@') {
        Some(("", d)) => glob(d, dom),
        Some(_) => glob(e, &a),
        None => glob(e, dom),
    })
}

/// The mode a site really gets: its own choice or else the default, and `off` whenever nothing could be sent out anyway.
pub fn effective_mode(s: &Settings, site: Option<&str>) -> &'static str {
    let m = site.filter(|m| mode_ok(m)).unwrap_or(s.relay.mode.as_str());
    if s.relay.host.is_empty() {
        return "off";
    }
    match m {
        "all" => "all",
        "matching" if !only_list(&s.relay.only).is_empty() => "matching",
        _ => "off",
    }
}

/// `-d name=value` settings for a site's PHP workers (empty while Mail is off or Mailpit is missing: php.ini applies).
pub fn php_args(dd: &Path, cfg: &Config, site: Option<&str>) -> Vec<String> {
    let s = load(dd);
    let exe = exe_path(&cfg.bin_dir("mailpit"));
    if !s.enabled || exe.is_none() {
        return vec![];
    }
    let port = door_port(&s, effective_mode(&s, site));
    let mut v = vec!["SMTP=127.0.0.1".to_string(), format!("smtp_port={port}")];
    if !cfg!(windows)
        && let Some(m) = exe
    {
        v.push(format!(
            "sendmail_path={} sendmail -S 127.0.0.1:{port}",
            m.display()
        ));
    }
    v
}

/// Refuses a site mode that cannot work yet (nothing to send through).
pub fn check_site_mode(dd: &Path, mode: &str) -> Result<(), String> {
    if mode.is_empty() || mode == "default" || mode == "off" {
        return Ok(());
    }
    if !mode_ok(mode) {
        return Err("mail mode must be default, off, matching or all".into());
    }
    let s = load(dd);
    if s.relay.host.is_empty() {
        return Err("set up the SMTP server on the Mail page first".into());
    }
    if mode == "matching" && only_list(&s.relay.only).is_empty() {
        return Err("list the recipients that may get real mail on the Mail page first".into());
    }
    Ok(())
}

// ---------------------------------------------------------------- program

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "mailpit.exe"
    } else {
        "mailpit"
    }
}

/// Installed versions, newest first: every `bin/mailpit/v<version>` that holds the program.
pub fn versions(bin: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(bin)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.strip_prefix('v'))
                .map(String::from)
        })
        .filter(|n| {
            crate::toolman::version_ok(n) && bin.join(format!("v{n}")).join(exe_name()).is_file()
        })
        .collect();
    v.sort_by_key(|a| std::cmp::Reverse(phpman::version_key(a)));
    v
}

/// The newest installed program, or one dropped straight into `bin/mailpit` (version unknown).
pub fn exe_path(bin: &Path) -> Option<PathBuf> {
    versions(bin)
        .first()
        .map(|v| bin.join(format!("v{v}")).join(exe_name()))
        .or_else(|| Some(bin.join(exe_name())).filter(|p| p.is_file()))
}

pub fn current_version(bin: &Path) -> Option<String> {
    versions(bin).into_iter().next()
}

// ---------------------------------------------------------------- newest release (GitHub)

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

fn asset_name() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "mailpit-windows-arm64.zip"
    } else {
        "mailpit-windows-amd64.zip"
    }
}

/// The Windows build of a GitHub "latest release" answer. The download must live on the project's own release page and
/// carry the SHA-256 GitHub computed for it; anything else is refused.
pub fn parse_release(json: &str) -> Result<Release, String> {
    let v: Value =
        serde_json::from_str(json).map_err(|e| format!("unreadable release answer: {e}"))?;
    let version = v["tag_name"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();
    if !crate::toolman::version_ok(&version) {
        return Err("the release has no usable version".into());
    }
    let a = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"] == asset_name()))
        .ok_or_else(|| format!("the release has no {}", asset_name()))?;
    let url = a["browser_download_url"].as_str().unwrap_or("").to_string();
    if !url.starts_with(DOWNLOAD_PREFIX) || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("the download address is not on Mailpit's release page".into());
    }
    let sha = a["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .unwrap_or("")
        .to_ascii_lowercase();
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("the release has no SHA-256 to check the download against".into());
    }
    Ok(Release {
        version,
        url,
        sha256: sha,
        size: a["size"].as_u64().unwrap_or(0),
    })
}

struct Checked {
    at: u64,
    when: Instant,
    rel: Result<Release, String>,
}

fn latest_cache() -> &'static Mutex<Option<Checked>> {
    static C: std::sync::OnceLock<Mutex<Option<Checked>>> = std::sync::OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

/// Asks GitHub for the newest release; the answer is reused for ten minutes unless `force`.
pub async fn latest(force: bool) -> Result<Release, String> {
    if !force
        && let Some(c) = latest_cache()
            .lock()
            .unwrap()
            .as_ref()
            .filter(|c| c.when.elapsed() < Duration::from_secs(600))
    {
        return c.rel.clone();
    }
    let out = phpman::curl()
        .args([
            "-fsSL",
            "--max-time",
            "20",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: rustamp-server",
            LATEST_API,
        ])
        .output()
        .await
        .map_err(|e| format!("cannot run curl: {e}"))?;
    let rel = if out.status.success() {
        parse_release(&String::from_utf8_lossy(&out.stdout))
    } else {
        Err(format!(
            "cannot reach github.com: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    };
    *latest_cache().lock().unwrap() = Some(Checked {
        at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        when: Instant::now(),
        rel: rel.clone(),
    });
    rel
}

fn fallback() -> Option<Release> {
    (!cfg!(target_arch = "aarch64")).then(|| Release {
        version: FALLBACK_VERSION.into(),
        url: FALLBACK_URL.into(),
        sha256: FALLBACK_SHA256.into(),
        size: FALLBACK_SIZE,
    })
}

pub async fn alive(d: &Arc<Daemon>) -> bool {
    matches!(
        d.mail.lock().await.as_mut().map(|c| c.try_wait()),
        Some(Ok(None))
    )
}

fn busy(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(300),
    )
    .is_ok()
}

pub async fn start(d: &Arc<Daemon>) -> Result<(), String> {
    let cfg = d.config().await;
    let s = load(&d.dir);
    let Some(exe) = exe_path(&cfg.bin_dir("mailpit")) else {
        return Err("Mailpit is not installed yet".into());
    };
    check_relay(&s.relay)?;
    let mut g = d.mail.lock().await;
    if matches!(g.as_mut().map(|c| c.try_wait()), Some(Ok(None))) {
        return Ok(());
    }
    *g = None;
    for (p, what) in [
        (s.smtp_port, "SMTP"),
        (s.smtp_port + 1, "SMTP door for listed recipients"),
        (s.smtp_port + 2, "SMTP door for everyone"),
        (s.ui_port, "web"),
    ] {
        if busy(p) {
            return Err(format!(
                "port {p} ({what}) is already used by another program: change it in the Mail settings"
            ));
        }
    }
    let logs = cfg.logs_dir();
    let _ = std::fs::create_dir_all(&logs);
    let data = d.dir.join("mailpit");
    let _ = std::fs::create_dir_all(&data);
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs.join("mailpit.log"))
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    let log2 = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs.join("mailpit.log"))
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    let mut c = Command::new(&exe);
    c.arg("--listen").arg(format!("127.0.0.1:{}", s.ui_port));
    c.arg("--smtp").arg(format!("127.0.0.1:{}", s.smtp_port));
    c.arg("--database").arg(data.join("mailpit.db"));
    c.arg("--disable-version-check").arg("--max").arg("1000");
    // No relay flags on purpose: Mailpit only keeps what reaches its own port; the RUSTAMP doors release mail through it.
    for (k, v) in relay_env(&s.relay)? {
        c.env(k, v);
    }
    c.current_dir(&data)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log2)
        .kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let mut child = c
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
    for _ in 0..60 {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!(
                "Mailpit exited right away ({st}); see {}",
                logs.join("mailpit.log").display()
            ));
        }
        if TcpStream::connect(("127.0.0.1", s.ui_port)).await.is_ok()
            && TcpStream::connect(("127.0.0.1", s.smtp_port)).await.is_ok()
        {
            if let Err(e) = open_doors(d, &s).await {
                let _ = child.kill().await;
                return Err(e);
            }
            *g = Some(child);
            drop(g);
            let mode = match s.relay.mode.as_str() {
                "all" => "new sites pass ALL mail to the SMTP server",
                "matching" => "new sites pass mail to the listed recipients only",
                _ => "new sites keep mail here only",
            };
            rustamp_core::logs::info(
                "mail",
                "",
                &format!(
                    "Mailpit is running (SMTP {}, web {}): {mode}",
                    s.smtp_port, s.ui_port
                ),
            );
            configure_php(&cfg.bin_dir("php"), &s);
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let _ = child.kill().await;
    Err("Mailpit did not answer within 15 seconds".into())
}

pub async fn stop(d: &Arc<Daemon>) {
    close_doors(d).await;
    let child = d.mail.lock().await.take();
    if let Some(mut c) = child {
        let _ = c.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(5), c.wait()).await;
        rustamp_core::logs::info("mail", "", "Mailpit stopped");
    }
}

/// Start with the app when Mail is on and installed.
pub async fn autostart(d: &Arc<Daemon>) {
    if !load(&d.dir).enabled {
        return;
    }
    if let Err(e) = start(d).await {
        rustamp_core::logs::warn("mail", "", &format!("could not start automatically: {e}"));
    }
}

// ---------------------------------------------------------------- php.ini

/// Point one php.ini at the catcher. Returns true when the file changed.
pub fn configure_ini(dir: &Path, smtp_port: u16, mailpit: Option<&Path>) -> bool {
    let ini = dir.join("php.ini");
    let Ok(text) = std::fs::read_to_string(&ini) else {
        return false;
    };
    let mut t = phpman::set_ini_key(&text, "SMTP", "127.0.0.1");
    t = phpman::set_ini_key(&t, "smtp_port", &smtp_port.to_string());
    if phpman::get_ini_value(&t, "sendmail_from")
        .map(|v| v.is_empty())
        .unwrap_or(true)
    {
        t = phpman::set_ini_key(&t, "sendmail_from", "rustamp@localhost");
    }
    if !cfg!(windows)
        && let Some(m) = mailpit
    {
        t = phpman::set_ini_key(
            &t,
            "sendmail_path",
            &format!("\"{} sendmail -S 127.0.0.1:{smtp_port}\"", m.display()),
        );
    }
    if t == text {
        return false;
    }
    std::fs::write(&ini, t).is_ok()
}

/// Every installed PHP learns where to send mail. Idempotent.
pub fn configure_php(bin_php: &Path, s: &Settings) -> usize {
    let exe = exe_path(
        &bin_php
            .parent()
            .map(|p| p.join("mailpit"))
            .unwrap_or_default(),
    );
    phpman::installed(bin_php, None)
        .iter()
        .filter(|i| configure_ini(&i.dir, s.smtp_port, exe.as_deref()))
        .count()
}

/// For a PHP that was just installed: same setup when Mail is on.
pub fn configure_new_php(dir: &Path, dd: &Path, bin_php: &Path) {
    let s = load(dd);
    if s.enabled {
        let exe = exe_path(
            &bin_php
                .parent()
                .map(|p| p.join("mailpit"))
                .unwrap_or_default(),
        );
        configure_ini(dir, s.smtp_port, exe.as_deref());
    }
}

// ---------------------------------------------------------------- download

/// `update == false`: first install (newest release, or the built-in known version when GitHub cannot be asked).
/// `update == true`: only when a newer release than the installed one exists. A running Mailpit is restarted afterwards.
pub async fn install(d: &Arc<Daemon>, update: bool) -> Reply {
    if !cfg!(windows) {
        return Err(fail(
            StatusCode::NOT_IMPLEMENTED,
            "automatic download is for Windows. Put the mailpit binary into <root>/bin/mailpit yourself.",
        ));
    }
    let cfg = d.config().await;
    let bin = cfg.bin_dir("mailpit");
    let have = current_version(&bin);
    if !update && exe_path(&bin).is_some() {
        return Ok(json!({ "ok": true, "already": true }));
    }
    let rel = match latest(true).await {
        Ok(r) => r,
        Err(e) if !update => fallback().ok_or_else(|| fail(StatusCode::BAD_GATEWAY, e))?,
        Err(e) => return Err(fail(StatusCode::BAD_GATEWAY, e)),
    };
    if update
        && have
            .as_deref()
            .map(|h| phpman::version_key(h) >= phpman::version_key(&rel.version))
            .unwrap_or(false)
    {
        return Err(fail(
            StatusCode::CONFLICT,
            format!(
                "Mailpit {} is already the newest version",
                have.unwrap_or_default()
            ),
        ));
    }
    if versions(&bin).contains(&rel.version) {
        return Ok(json!({ "ok": true, "already": true }));
    }
    {
        let mut g = d.downloads.lock().unwrap();
        if matches!(g.get(JOB), Some(j) if !matches!(j.state, "done" | "error")) {
            return Ok(json!({ "ok": true, "already": true }));
        }
        g.insert(
            JOB.into(),
            Job {
                id: JOB.into(),
                version: format!("Mailpit {}", rel.version),
                state: "downloading",
                received: 0,
                total: rel.size,
                error: None,
            },
        );
    }
    let d2 = d.clone();
    let ver = rel.version.clone();
    tokio::spawn(async move {
        let was_running = alive(&d2).await;
        let res = install_inner(&d2.downloads, &bin, &rel).await;
        match res {
            Ok(()) => {
                prune(&bin);
                rustamp_core::logs::info("mail", "", &format!("Mailpit {} installed", rel.version));
                if was_running {
                    stop(&d2).await;
                    if let Err(e) = start(&d2).await {
                        rustamp_core::logs::error(
                            "mail",
                            "",
                            &format!("could not restart Mailpit after the update: {e}"),
                        );
                    }
                }
                phpman::set(&d2.downloads, JOB, |j| j.state = "done");
            }
            Err(e) => {
                rustamp_core::logs::error("mail", "", &format!("Mailpit download failed: {e}"));
                phpman::set(&d2.downloads, JOB, |j| {
                    j.state = "error";
                    j.error = Some(e);
                });
            }
        }
    });
    Ok(json!({ "ok": true, "version": ver }))
}

/// Keep the newest `KEEP` program folders.
fn prune(bin: &Path) {
    for v in versions(bin).into_iter().skip(KEEP) {
        let _ = std::fs::remove_dir_all(bin.join(format!("v{v}")));
    }
}

async fn install_inner(jobs: &phpman::Jobs, bin: &Path, rel: &Release) -> Result<(), String> {
    let root = bin
        .parent()
        .and_then(|p| p.parent())
        .unwrap_or(bin)
        .to_path_buf();
    let tmp = root.join("bin").join(".downloads");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let part = tmp.join("mailpit.zip.part");
    let _ = std::fs::remove_file(&part);
    let mut child = phpman::curl()
        .args(["-fL", "--retry", "2", "--connect-timeout", "15", "-o"])
        .arg(&part)
        .arg(&rel.url)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    let status = loop {
        tokio::select! {
            st = child.wait() => break st.map_err(|e| e.to_string())?,
            _ = tokio::time::sleep(Duration::from_millis(300)) => {
                let n = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                phpman::set(jobs, JOB, |j| { j.received = n; if j.total < n { j.total = n; } });
            }
        }
    };
    if !status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("download failed from {}", rel.url));
    }
    phpman::set(jobs, JOB, |j| j.state = "verifying");
    let p2 = part.clone();
    let got = tokio::task::spawn_blocking(move || phpman::sha256_file(&p2))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    if got != rel.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "SHA-256 mismatch (expected {}, got {got}); file discarded",
            rel.sha256
        ));
    }
    phpman::set(jobs, JOB, |j| j.state = "extracting");
    std::fs::create_dir_all(bin).map_err(|e| e.to_string())?;
    let staging = bin.join("installing");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    if let Err(e) = phpman::extract(&part, &staging).await {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    if !staging.join(exe_name()).is_file() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err("the archive does not contain mailpit.exe".into());
    }
    let fin = bin.join(format!("v{}", rel.version));
    let _ = std::fs::remove_dir_all(&fin);
    std::fs::rename(&staging, &fin).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&part);
    Ok(())
}

// ---------------------------------------------------------------- talking to the running Mailpit

/// Tiny HTTP/1.0 client for Mailpit's own API on loopback (JSON in, JSON out).
async fn local(method: &str, port: u16, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let mut s = tokio::time::timeout(
        Duration::from_secs(3),
        TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    .map_err(|_| "timeout".to_string())?
    .map_err(|e| e.to_string())?;
    let payload = body.map(|b| b.to_string()).unwrap_or_default();
    let extra = if body.is_some() {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        )
    } else {
        String::new()
    };
    s.write_all(format!("{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\n{extra}Connection: close\r\n\r\n{payload}").as_bytes()).await.map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut buf))
        .await
        .map_err(|_| "timeout".to_string())?
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&buf);
    let (head, body) = text.split_once("\r\n\r\n").ok_or("bad reply")?;
    if !head.contains(" 200") && !head.contains(" 201") {
        let first = head.lines().next().unwrap_or("error").to_string();
        let why = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v["Error"].as_str().map(str::to_string))
            .unwrap_or_else(|| body.trim().chars().take(300).collect());
        return Err(if why.is_empty() {
            first
        } else {
            format!("{first}: {why}")
        });
    }
    Ok(serde_json::from_str(body).unwrap_or(Value::Null))
}

async fn line(s: &mut TcpStream) -> Result<String, String> {
    let mut out = String::new();
    let mut b = [0u8; 1];
    loop {
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut b))
            .await
            .map_err(|_| "the mail server did not answer".to_string())?
            .map_err(|e| e.to_string())?;
        if b[0] == b'\n' {
            break;
        }
        if b[0] != b'\r' {
            out.push(b[0] as char);
        }
        if out.len() > 2000 {
            break;
        }
    }
    Ok(out)
}

/// Reads one (possibly multi-line) SMTP reply; returns its code.
async fn reply(s: &mut TcpStream) -> Result<(u16, String), String> {
    loop {
        let l = line(s).await?;
        let code: u16 = l
            .get(0..3)
            .and_then(|c| c.parse().ok())
            .ok_or_else(|| format!("unexpected answer: {l}"))?;
        if l.as_bytes().get(3) != Some(&b'-') {
            return Ok((code, l));
        }
    }
}

/// Hands one message to an SMTP server on loopback (Mailpit). `data` is the message as it travels (CRLF lines, no final dot).
async fn smtp_submit(port: u16, from: &str, rcpt: &[String], data: &[u8]) -> Result<(), String> {
    let mut s = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| e.to_string())?;
    let want = |r: (u16, String), ok: &[u16]| if ok.contains(&r.0) { Ok(()) } else { Err(r.1) };
    want(reply(&mut s).await?, &[220])?;
    let mut cmds = vec![
        ("EHLO rustamp.local".to_string(), vec![250u16]),
        (format!("MAIL FROM:<{from}>"), vec![250]),
    ];
    cmds.extend(
        rcpt.iter()
            .map(|r| (format!("RCPT TO:<{r}>"), vec![250, 251])),
    );
    cmds.push(("DATA".to_string(), vec![354]));
    for (cmd, ok) in cmds {
        s.write_all(format!("{cmd}\r\n").as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        want(reply(&mut s).await?, &ok)?;
    }
    let mut out = Vec::with_capacity(data.len() + 16);
    for l in data.split_inclusive(|b| *b == b'\n') {
        if l.first() == Some(&b'.') {
            out.push(b'.');
        }
        out.extend_from_slice(l);
    }
    if !out.ends_with(b"\r\n") {
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b".\r\n");
    s.write_all(&out).await.map_err(|e| e.to_string())?;
    want(reply(&mut s).await?, &[250])?;
    let _ = s.write_all(b"QUIT\r\n").await;
    Ok(())
}

async fn smtp_send(
    port: u16,
    from: &str,
    to: &str,
    subject: &str,
    body: &str,
) -> Result<(), String> {
    let msg = format!(
        "From: RUSTAMP Server <{from}>\r\nTo: <{to}>\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
    );
    smtp_submit(port, from, &[to.to_string()], msg.as_bytes()).await
}

// ---------------------------------------------------------------- the doors

const MAX_MAIL: usize = 25 * 1024 * 1024;

fn unique() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "{t:x}.{:x}.{:x}",
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::process::id()
    )
}

/// The `Message-ID` of a message (with its angle brackets), if the header block has one.
fn message_id(data: &[u8]) -> Option<String> {
    for l in data.split(|b| *b == b'\n') {
        let l = String::from_utf8_lossy(l);
        let l = l.trim_end_matches('\r');
        if l.is_empty() {
            return None;
        }
        if l.len() > 11
            && l.get(..11)
                .map(|h| h.eq_ignore_ascii_case("message-id:"))
                .unwrap_or(false)
        {
            let v = l[11..].trim();
            return (!v.is_empty()).then(|| v.to_string());
        }
    }
    None
}

fn urlenc(v: &str) -> String {
    v.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// `<me@x.com> SIZE=100` → `me@x.com`
fn angle(v: &str) -> String {
    let v = v.trim();
    match (v.find('<'), v.find('>')) {
        (Some(a), Some(b)) if b > a => v[a + 1..b].trim().to_string(),
        _ => v.split_whitespace().next().unwrap_or("").to_string(),
    }
}

async fn say(r: &mut BufReader<TcpStream>, text: &str) -> Result<(), String> {
    r.get_mut()
        .write_all(text.as_bytes())
        .await
        .map_err(|e| e.to_string())
}

/// Asks Mailpit to send an already caught message on to `to` through the SMTP server.
async fn release(s: &Settings, id: &str, to: &[String]) -> Result<(), String> {
    let q = format!(
        "/api/v1/search?limit=1&query={}",
        urlenc(&format!(
            "message-id:{}",
            id.trim_start_matches('<').trim_end_matches('>')
        ))
    );
    let mut mid = None;
    for _ in 0..4 {
        if let Ok(v) = local("GET", s.ui_port, &q, None).await
            && let Some(i) = v["messages"][0]["ID"].as_str()
        {
            mid = Some(i.to_string());
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let mid = mid.ok_or("the message was not found in the inbox")?;
    local(
        "POST",
        s.ui_port,
        &format!("/api/v1/message/{mid}/release"),
        Some(&json!({ "To": to })),
    )
    .await
    .map(|_| ())
}

/// One message from a site: always kept in the inbox, then passed on to whoever `mode` allows.
async fn pass(
    d: &Arc<Daemon>,
    from: &str,
    rcpt: &[String],
    mut data: Vec<u8>,
    mode: &str,
) -> Result<(), String> {
    let s = load(&d.dir);
    let id = match message_id(&data) {
        Some(id) => id,
        None => {
            let id = format!("<{}@rustamp.local>", unique());
            let mut n = format!("Message-ID: {id}\r\n").into_bytes();
            n.extend_from_slice(&data);
            data = n;
            id
        }
    };
    smtp_submit(s.smtp_port, from, rcpt, &data).await?;
    let out: Vec<String> = match mode {
        "all" => rcpt.to_vec(),
        _ => rcpt
            .iter()
            .filter(|a| may_leave(&s.relay.only, a))
            .cloned()
            .collect(),
    };
    if s.relay.host.is_empty() {
        rustamp_core::logs::warn(
            "mail",
            "",
            "a site asked to send mail out, but no SMTP server is set on the Mail page: it was only kept in the inbox",
        );
        return Ok(());
    }
    if out.is_empty() {
        return Ok(());
    }
    match release(&s, &id, &out).await {
        Ok(()) => rustamp_core::logs::info(
            "mail",
            "",
            &format!("passed on to {} through {}", out.join(", "), s.relay.host),
        ),
        Err(e) => rustamp_core::logs::error(
            "mail",
            "",
            &format!(
                "kept in the inbox, but could not be sent to {} through {}:{}: {e}. Use “Test connection” on the Mail page to find out which setting is wrong",
                out.join(", "),
                s.relay.host,
                s.relay.port
            ),
        ),
    }
    Ok(())
}

/// A minimal SMTP server for one connection (what PHP's mail() speaks: no TLS, no login).
async fn serve(d: &Arc<Daemon>, sock: TcpStream, mode: &'static str) -> Result<(), String> {
    let mut r = BufReader::new(sock);
    say(&mut r, "220 rustamp mail door\r\n").await?;
    let (mut from, mut rcpt) = (String::new(), Vec::<String>::new());
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if r.read_until(b'\n', &mut buf)
            .await
            .map_err(|e| e.to_string())?
            == 0
        {
            return Ok(());
        }
        if buf.len() > 4096 {
            return say(&mut r, "500 line too long\r\n").await;
        }
        let l = String::from_utf8_lossy(&buf).trim().to_string();
        let u = l.to_ascii_uppercase();
        if u.starts_with("EHLO") {
            say(
                &mut r,
                "250-rustamp\r\n250-8BITMIME\r\n250 SIZE 26214400\r\n",
            )
            .await?;
        } else if u.starts_with("HELO") {
            say(&mut r, "250 rustamp\r\n").await?;
        } else if u.starts_with("MAIL FROM:") {
            from = angle(&l[10..]);
            rcpt.clear();
            say(&mut r, "250 ok\r\n").await?;
        } else if u.starts_with("RCPT TO:") {
            let a = angle(&l[8..]);
            if a.is_empty() || rcpt.len() >= 100 {
                say(&mut r, "550 bad recipient\r\n").await?;
            } else {
                rcpt.push(a);
                say(&mut r, "250 ok\r\n").await?;
            }
        } else if u == "DATA" {
            if rcpt.is_empty() {
                say(&mut r, "503 need RCPT first\r\n").await?;
                continue;
            }
            say(&mut r, "354 end with <CRLF>.<CRLF>\r\n").await?;
            let (mut data, mut big) = (Vec::new(), false);
            loop {
                buf.clear();
                if r.read_until(b'\n', &mut buf)
                    .await
                    .map_err(|e| e.to_string())?
                    == 0
                {
                    return Ok(());
                }
                if buf == b".\r\n" || buf == b".\n" {
                    break;
                }
                let line = if buf.starts_with(b"..") {
                    &buf[1..]
                } else {
                    &buf[..]
                };
                if data.len() + line.len() > MAX_MAIL {
                    big = true;
                } else if !big {
                    data.extend_from_slice(line);
                }
            }
            if big {
                say(&mut r, "552 message too big\r\n").await?;
            } else {
                match pass(d, &from, &rcpt, data, mode).await {
                    Ok(()) => say(&mut r, "250 queued\r\n").await?,
                    Err(e) => {
                        rustamp_core::logs::error(
                            "mail",
                            "",
                            &format!("could not keep a message: {e}"),
                        );
                        say(&mut r, "451 the mail inbox is not available\r\n").await?
                    }
                }
            }
            from.clear();
            rcpt.clear();
        } else if u == "RSET" {
            from.clear();
            rcpt.clear();
            say(&mut r, "250 ok\r\n").await?;
        } else if u == "NOOP" {
            say(&mut r, "250 ok\r\n").await?;
        } else if u == "QUIT" {
            return say(&mut r, "221 bye\r\n").await;
        } else {
            say(&mut r, "502 not supported\r\n").await?;
        }
    }
}

async fn open_doors(d: &Arc<Daemon>, s: &Settings) -> Result<(), String> {
    let mut handles = vec![];
    for (port, mode) in [(s.smtp_port + 1, "matching"), (s.smtp_port + 2, "all")] {
        let l = match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(e) => {
                for h in handles {
                    let h: tokio::task::JoinHandle<()> = h;
                    h.abort();
                    let _ = h.await;
                }
                return Err(format!("port {port} cannot be opened: {e}"));
            }
        };
        let d2 = d.clone();
        let h = tokio::spawn(async move {
            while let Ok((sock, _)) = l.accept().await {
                let d3 = d2.clone();
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(120), serve(&d3, sock, mode))
                        .await;
                });
            }
        });
        handles.push(h);
    }
    close_doors(d).await;
    *d.mail_doors.lock().unwrap() = handles;
    Ok(())
}

/// Stops the doors and waits until their ports are really free (an aborted task keeps its listener until it is dropped).
async fn close_doors(d: &Arc<Daemon>) {
    let old: Vec<_> = d.mail_doors.lock().unwrap().drain(..).collect();
    for h in old {
        h.abort();
        let _ = h.await;
    }
}

// ---------------------------------------------------------------- API

fn last_test() -> &'static Mutex<Option<Value>> {
    static L: std::sync::OnceLock<Mutex<Option<Value>>> = std::sync::OnceLock::new();
    L.get_or_init(|| Mutex::new(None))
}

/// Connects to the saved SMTP account and logs in (no message is sent); every step, and the reason when one fails, goes to the Logs page.
pub async fn test_relay(d: &Arc<Daemon>) -> Reply {
    let r = load(&d.dir).relay;
    let log = rustamp_core::logs::error;
    if r.host.is_empty() {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "enter the SMTP server and save first",
        ));
    }
    if r.auth != "none" && r.user.is_empty() {
        log(
            "mail",
            "",
            "SMTP test not run: this login needs a user name",
        );
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "this login needs a user name",
        ));
    }
    let pass = if r.auth == "none" {
        String::new()
    } else if r.pass.is_empty() {
        log("mail", "", "SMTP test not run: no password is saved");
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "no password is saved yet: type it and press Save first",
        ));
    } else {
        match secret::reveal(&r.pass) {
            Ok(p) => p,
            Err(e) => {
                log(
                    "mail",
                    "",
                    &format!(
                        "SMTP test not run: the saved password cannot be read ({e}). Type it again and save"
                    ),
                );
                return Err(fail(
                    StatusCode::CONFLICT,
                    format!(
                        "the saved password cannot be read ({e}): type it again and press Save"
                    ),
                ));
            }
        }
    };
    let at = format!("{}:{}", r.host, r.port);
    rustamp_core::logs::info(
        "mail",
        "",
        &format!(
            "testing the SMTP account {} on {at} ({}, login: {})",
            if r.user.is_empty() {
                "(no user)"
            } else {
                &r.user
            },
            r.security,
            r.auth
        ),
    );
    let rep = crate::smtpprobe::run(&r, &pass, &[]).await;
    for st in &rep.steps {
        let line = format!("SMTP test {at} · {}: {} ({} ms)", st.id, st.detail, st.ms);
        if st.ok {
            rustamp_core::logs::info("mail", "", &line)
        } else {
            rustamp_core::logs::error("mail", "", &line)
        }
    }
    if rep.ok {
        rustamp_core::logs::info(
            "mail",
            "",
            &format!("the SMTP account works: {at} accepted the connection and the login"),
        );
    } else {
        rustamp_core::logs::error(
            "mail",
            "",
            &format!("the SMTP account is not working: {}", rep.hint),
        );
    }
    let mut out = rep.json(&r);
    out["at"] = json!(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|t| t.as_secs())
            .unwrap_or(0)
    );
    *last_test().lock().unwrap() = Some(out.clone());
    Ok(out)
}

pub async fn status(d: &Arc<Daemon>) -> Value {
    let cfg = d.config().await;
    let s = load(&d.dir);
    let exe = exe_path(&cfg.bin_dir("mailpit"));
    let running = alive(d).await;
    let job = d.downloads.lock().unwrap().get(JOB).cloned();
    let counts = if running {
        local("GET", s.ui_port, "/api/v1/messages?limit=1", None)
            .await
            .ok()
    } else {
        None
    };
    let r = &s.relay;
    let bin = cfg.bin_dir("mailpit");
    let have = current_version(&bin);
    let latest = {
        let g = latest_cache().lock().unwrap();
        g.as_ref().map(|c| match &c.rel {
            Ok(rel) => json!({ "version": rel.version, "size": rel.size, "newer": have.as_deref().map(|h| phpman::version_key(h) < phpman::version_key(&rel.version)).unwrap_or(false), "checked": c.at, "error": null }),
            Err(e) => json!({ "version": null, "newer": false, "checked": c.at, "error": e }),
        })
    };
    json!({
        "installed": exe.is_some(),
        "version": have,
        "versions": versions(&bin),
        "latest": latest,
        "home": HOME,
        "can_download": cfg!(windows),
        "job": job,
        "enabled": s.enabled,
        "running": running,
        "smtp_port": s.smtp_port,
        "ui_port": s.ui_port,
        "ui_url": format!("http://127.0.0.1:{}/", s.ui_port),
        "total": counts.as_ref().and_then(|c| c["total"].as_u64()),
        "unread": counts.as_ref().and_then(|c| c["unread"].as_u64()),
        "relay_test": last_test().lock().unwrap().clone(),
        "relay_ready": !r.host.is_empty(),
        "matching_ready": !r.host.is_empty() && !only_list(&r.only).is_empty(),
        "relay": { "mode": r.mode, "host": r.host, "port": r.port, "security": r.security, "auth": r.auth, "user": r.user, "has_pass": !r.pass.is_empty(), "only": r.only },
    })
}

pub async fn turn_on(d: &Arc<Daemon>) -> Reply {
    let mut s = load(&d.dir);
    s.enabled = true;
    save(&d.dir, &s).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    start(d).await.map_err(|e| fail(StatusCode::CONFLICT, e))?;
    d.reconcile().await;
    Ok(status(d).await)
}

pub async fn turn_off(d: &Arc<Daemon>) -> Reply {
    let mut s = load(&d.dir);
    s.enabled = false;
    save(&d.dir, &s).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    stop(d).await;
    d.reconcile().await;
    Ok(status(d).await)
}

/// Body: any of `smtp_port`, `ui_port`, `relay{mode,host,port,security,auth,user,pass?,only}`. A missing or empty `pass`
/// keeps the saved one; `clear_pass: true` removes it. Restarts Mailpit when it is running so the change applies.
pub async fn update(d: &Arc<Daemon>, v: &Value) -> Reply {
    let mut s = load(&d.dir);
    let port = |k: &str| -> Result<Option<u16>, (StatusCode, String)> {
        match v.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(n) => n
                .as_u64()
                .filter(|p| (1024..=65535).contains(p))
                .map(|p| Some(p as u16))
                .ok_or_else(|| fail(StatusCode::BAD_REQUEST, format!("{k} must be 1024-65535"))),
        }
    };
    if let Some(p) = port("smtp_port")? {
        s.smtp_port = p;
    }
    if let Some(p) = port("ui_port")? {
        s.ui_port = p;
    }
    if s.smtp_port > 65533 {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "the SMTP port must be 1024-65533 (the next two ports are used by the RUSTAMP mail doors)",
        ));
    }
    if (s.smtp_port..=s.smtp_port + 2).contains(&s.ui_port) {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            format!(
                "the web port must not be {}-{}: those are the SMTP ports",
                s.smtp_port,
                s.smtp_port + 2
            ),
        ));
    }
    if let Some(r) = v.get("relay").filter(|r| r.is_object()) {
        let text = |k: &str, max: usize, cur: &str| -> Result<String, (StatusCode, String)> {
            r.get(k)
                .and_then(Value::as_str)
                .map(|x| clean(x, max, k))
                .transpose()
                .map_err(|e| fail(StatusCode::BAD_REQUEST, e))
                .map(|o| o.unwrap_or_else(|| cur.to_string()))
        };
        let cur = s.relay.clone();
        let mut n = Relay {
            mode: text("mode", 20, &cur.mode)?,
            host: text("host", 253, &cur.host)?,
            port: r
                .get("port")
                .and_then(Value::as_u64)
                .map(|p| p.min(65535) as u16)
                .unwrap_or(cur.port),
            security: text("security", 20, &cur.security)?,
            auth: text("auth", 20, &cur.auth)?,
            user: text("user", 200, &cur.user)?,
            pass: cur.pass.clone(),
            only: text("only", 2000, &cur.only)?,
        };
        if r.get("clear_pass").and_then(Value::as_bool) == Some(true) {
            n.pass = String::new();
        }
        if let Some(p) = r
            .get("pass")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
        {
            if p.chars().count() > 500 || p.chars().any(|c| c.is_control()) {
                return Err(fail(
                    StatusCode::BAD_REQUEST,
                    "the password is too long or has control characters",
                ));
            }
            n.pass = secret::protect(p).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        }
        check_relay(&n).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
        if n != s.relay {
            *last_test().lock().unwrap() = None;
            rustamp_core::logs::info(
                "mail",
                "",
                &format!(
                    "SMTP settings saved: {}:{} ({}, login: {}{}), default for new sites: {}",
                    if n.host.is_empty() { "(none)" } else { &n.host },
                    n.port,
                    n.security,
                    n.auth,
                    if n.user.is_empty() {
                        String::new()
                    } else {
                        format!(", user {}", n.user)
                    },
                    n.mode
                ),
            );
        }
        s.relay = n;
    }
    save(&d.dir, &s).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if alive(d).await {
        stop(d).await;
        start(d).await.map_err(|e| fail(StatusCode::CONFLICT, e))?;
    } else if s.enabled {
        configure_php(&d.config().await.bin_dir("php"), &s);
    }
    d.reconcile().await; // sites that follow the default (or whose door moved) restart their PHP on the new settings
    Ok(status(d).await)
}

/// Asks GitHub for the newest release (always a fresh answer).
pub async fn check(d: &Arc<Daemon>) -> Reply {
    let _ = latest(true).await;
    Ok(status(d).await)
}

/// Sends a short message through the local catcher, so the inbox (and the relay, if it is on) can be tried by hand.
pub async fn test(d: &Arc<Daemon>, v: &Value) -> Reply {
    if !alive(d).await {
        return Err(fail(StatusCode::CONFLICT, "Mail is not running"));
    }
    let to = v["to"]
        .as_str()
        .unwrap_or("test@example.com")
        .trim()
        .to_string();
    if to.len() > 254
        || !to.contains('@')
        || !to
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+' | b'@'))
    {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "enter a valid e-mail address",
        ));
    }
    let s = load(&d.dir);
    // `mode` sends it through the same door a site with that mode would use (default: keep only)
    let mode = v["mode"].as_str().unwrap_or("off");
    if !mode_ok(mode) {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "mode must be off, matching or all",
        ));
    }
    smtp_send(
        door_port(&s, effective_mode(&s, Some(mode))),
        "rustamp@localhost",
        &to,
        "RUSTAMP Server test mail",
        "If you can read this in the inbox, mail from your local sites works.",
    )
    .await
    .map_err(|e| fail(StatusCode::BAD_GATEWAY, e))?;
    Ok(
        json!({ "ok": true, "to": to, "left_computer": effective_mode(&s, Some(mode)) != "off" && (mode == "all" || may_leave(&s.relay.only, &to)) }),
    )
}

/// Deletes every caught message.
pub async fn clear(d: &Arc<Daemon>) -> Reply {
    if !alive(d).await {
        return Err(fail(StatusCode::CONFLICT, "Mail is not running"));
    }
    let s = load(&d.dir);
    local("DELETE", s.ui_port, "/api/v1/messages", None)
        .await
        .map_err(|e| fail(StatusCode::BAD_GATEWAY, e))?;
    Ok(status(d).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipients_become_a_regex() {
        let r = only_regex("me@shop.test, example.com ;  *@x.org").unwrap();
        assert_eq!(r, "(?i)^(?:me@shop\\.test|.*@example\\.com|.*@x\\.org)$");
        assert!(only_regex("").is_err());
        assert!(only_regex("a b@").is_err());
        assert!(only_regex("bad/char").is_err());
        assert!(only_regex("a@b@c").is_err());
    }

    #[test]
    fn release_answer_is_checked() {
        let sha = "6a562cb4d37d5806fa024e0614de7513e0b132934d47bd9b249bed1ff31eced3";
        let ok = |name: &str, url: &str, digest: &str| {
            format!(
                r#"{{"tag_name":"v1.40.2","assets":[{{"name":"{name}","browser_download_url":"{url}","size":1234,"digest":"{digest}"}}]}}"#
            )
        };
        let good = ok(
            asset_name(),
            &format!("{DOWNLOAD_PREFIX}v1.40.2/{}", asset_name()),
            &format!("sha256:{sha}"),
        );
        let r = parse_release(&good).unwrap();
        assert_eq!(
            (r.version.as_str(), r.size, r.sha256.as_str()),
            ("1.40.2", 1234, sha)
        );
        assert!(
            parse_release(&ok(
                asset_name(),
                "https://evil.example/mailpit.zip",
                &format!("sha256:{sha}")
            ))
            .is_err(),
            "foreign host"
        );
        assert!(
            parse_release(&ok(asset_name(), &format!("{DOWNLOAD_PREFIX}v1/x.zip"), "")).is_err(),
            "no digest"
        );
        assert!(
            parse_release(&ok(
                asset_name(),
                &format!("{DOWNLOAD_PREFIX}v1/x.zip"),
                "sha256:zz"
            ))
            .is_err(),
            "bad digest"
        );
        assert!(
            parse_release(&ok(
                "other.zip",
                &format!("{DOWNLOAD_PREFIX}v1/x.zip"),
                &format!("sha256:{sha}")
            ))
            .is_err(),
            "no windows build"
        );
        assert!(
            parse_release(&good.replace("v1.40.2", "latest")).is_err(),
            "bad tag"
        );
        assert!(parse_release("not json").is_err());
    }

    #[test]
    fn newest_folder_wins() {
        let bin = std::env::temp_dir().join("rustamp-mail-versions-test");
        let _ = std::fs::remove_dir_all(&bin);
        for v in ["1.9.0", "1.34.1", "1.10.2"] {
            let d = bin.join(format!("v{v}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(exe_name()), b"x").unwrap();
        }
        std::fs::create_dir_all(bin.join("v9.9.9")).unwrap(); // no program inside: ignored
        assert_eq!(versions(&bin), vec!["1.34.1", "1.10.2", "1.9.0"]);
        assert_eq!(current_version(&bin).as_deref(), Some("1.34.1"));
        prune(&bin);
        assert_eq!(versions(&bin), vec!["1.34.1", "1.10.2"]);
        let _ = std::fs::remove_dir_all(&bin);
    }

    #[test]
    fn who_may_leave() {
        assert!(may_leave("me@shop.test, example.com", "ME@shop.test"));
        assert!(may_leave("me@shop.test, example.com", "anyone@Example.com"));
        assert!(!may_leave("me@shop.test, example.com", "other@shop.test"));
        assert!(!may_leave("me@shop.test", "me@shop.test.evil.com"));
        assert!(
            may_leave("*@x.org", "a@x.org")
                && may_leave("x.*", "a@x.org")
                && !may_leave("x.org", "a@sub.x.org")
        );
        assert!(!may_leave("", "a@b.c") && !may_leave("b.c", "no-at-sign"));
    }

    #[test]
    fn a_site_gets_the_right_door() {
        let mut s = Settings::default();
        // nothing to send through: every site keeps its mail here
        s.relay.mode = "all".into();
        assert_eq!(effective_mode(&s, None), "off");
        s.relay.host = "smtp.example.com".into();
        assert_eq!(
            (effective_mode(&s, None), door_port(&s, "all")),
            ("all", 1027)
        );
        assert_eq!(effective_mode(&s, Some("off")), "off");
        assert_eq!(
            effective_mode(&s, Some("matching")),
            "off",
            "no recipients listed yet"
        );
        s.relay.only = "me@x.com".into();
        assert_eq!(
            (
                effective_mode(&s, Some("matching")),
                door_port(&s, "matching")
            ),
            ("matching", 1026)
        );
        assert_eq!(door_port(&s, "off"), 1025);
        assert_eq!(
            effective_mode(&s, Some("nonsense")),
            "all",
            "an unknown value falls back to the default"
        );
    }

    #[test]
    fn relay_rules() {
        let mut r = Relay::default();
        assert!(check_relay(&r).is_ok());
        r.mode = "all".into();
        assert!(check_relay(&r).is_err(), "all needs a host");
        r.host = "smtp.example.com".into();
        assert!(check_relay(&r).is_err(), "plain auth needs a user");
        r.user = "me".into();
        assert!(check_relay(&r).is_ok());
        r.mode = "matching".into();
        assert!(check_relay(&r).is_err(), "matching needs recipients");
        r.only = "me@x.com".into();
        assert!(check_relay(&r).is_ok());
        r.host = "bad host".into();
        assert!(check_relay(&r).is_err());
    }

    #[test]
    fn php_ini_gets_the_smtp_lines() {
        let dir = std::env::temp_dir().join("rustamp-mail-ini-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("php.ini"),
            "[mail function]\nSMTP = localhost\nsmtp_port = 25\n;sendmail_from = me@example.com\n",
        )
        .unwrap();
        assert!(configure_ini(&dir, 1025, None));
        let t = std::fs::read_to_string(dir.join("php.ini")).unwrap();
        assert_eq!(
            phpman::get_ini_value(&t, "SMTP").as_deref(),
            Some("127.0.0.1")
        );
        assert_eq!(
            phpman::get_ini_value(&t, "smtp_port").as_deref(),
            Some("1025")
        );
        assert_eq!(
            phpman::get_ini_value(&t, "sendmail_from").as_deref(),
            Some("rustamp@localhost")
        );
        assert!(
            !configure_ini(&dir, 1025, None),
            "second run changes nothing"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
