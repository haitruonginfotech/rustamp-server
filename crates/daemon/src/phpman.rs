//! PHP manager: installed builds under `<root>/bin/php`, the official Windows release list, downloads,
//! php.ini editing and extension toggling. Everything here is scoped to RUSTAMP's own folder.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::process::Command;

use crate::php::php_cgi_name;

const RELEASES_URL: &str = "https://downloads.php.net/~windows/releases/releases.json";
const DOWNLOAD_BASES: [&str; 2] = [
    "https://downloads.php.net/~windows/releases/",
    "https://downloads.php.net/~windows/releases/archives/",
];

// ---------------------------------------------------------------- installed builds

#[derive(Debug, Serialize, Clone)]
pub struct Installed {
    /// Folder name under `bin/php`, e.g. `php-8.4.28-nts-Win32-vs17-x64`.
    pub id: String,
    /// Directory that contains php-cgi (the folder itself or one level below it).
    pub dir: PathBuf,
    pub version: String,
    pub is_default: bool,
    pub has_ini: bool,
}

/// First `\d+.\d+.\d+` found in a folder name, else the name itself.
pub fn version_of(name: &str) -> String {
    let b = name.as_bytes();
    for i in 0..b.len() {
        if b[i].is_ascii_digit() && (i == 0 || !b[i - 1].is_ascii_digit()) {
            let rest = &name[i..];
            let end = rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(rest.len());
            let v = rest[..end].trim_end_matches('.');
            if v.matches('.').count() >= 1 {
                return v.to_string();
            }
        }
    }
    name.to_string()
}

pub fn version_key(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Valid folder/ids: letters, digits, `.`, `_`, `-` only (no path separators, no `..`).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && !id.starts_with('.')
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Folder holding php-cgi: the build folder itself, `bin\win32` / `bin` below it (LocalWP layout), or one level down.
fn find_cgi_dir(p: &Path) -> Option<PathBuf> {
    let has = |d: &Path| d.join(php_cgi_name()).is_file();
    for c in [p.to_path_buf(), p.join("bin").join("win32"), p.join("bin")] {
        if has(&c) {
            return Some(c);
        }
    }
    std::fs::read_dir(p)
        .ok()?
        .flatten()
        .map(|x| x.path())
        .find(|x| x.is_dir() && has(x))
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Move a PHP build folder into `bin_php` (rename; copy + remove when it is on another drive).
/// Returns the new folder name and an optional warning (e.g. the original could not be removed).
pub fn move_build(build: &Path, bin_php: &Path) -> Result<(String, Option<String>), String> {
    import_build(build, bin_php, false)
}

/// Bring a build into `bin_php`. `keep_original` copies and leaves the source untouched (the app it came from keeps working);
/// otherwise it is moved (rename; copy + remove when it is on another drive).
pub fn import_build(
    build: &Path,
    bin_php: &Path,
    keep_original: bool,
) -> Result<(String, Option<String>), String> {
    let raw = build
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("bad folder")?;
    // LocalWP names builds like `php-8.2.10+1`: keep letters, digits and . _ - only.
    let name: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if !valid_id(&name) {
        return Err(format!("folder name `{raw}` cannot be used"));
    }
    let dest = bin_php.join(&name);
    if dest.exists() {
        return Err(format!("{} already exists", dest.display()));
    }
    std::fs::create_dir_all(bin_php).map_err(|e| e.to_string())?;
    if !keep_original && std::fs::rename(build, &dest).is_ok() {
        return Ok((name, None));
    }
    // Different drive, or a file is in use. Copy first so nothing is lost, then try to remove the original.
    let staging = bin_php.join(format!("{name}.installing"));
    let _ = std::fs::remove_dir_all(&staging);
    if let Err(e) = copy_dir(build, &staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("copy failed: {e}"));
    }
    std::fs::rename(&staging, &dest).map_err(|e| e.to_string())?;
    if keep_original {
        return Ok((name, None));
    }
    let warn = std::fs::remove_dir_all(build).err().map(|e| format!("copied, but the original could not be fully removed ({e}). Close the app that uses it and delete {} yourself.", build.display()));
    Ok((name, warn))
}

/// List builds in `bin_php` (newest first). A build is any folder holding php-cgi, directly or one level down.
pub fn installed(bin_php: &Path, default: Option<&str>) -> Vec<Installed> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(bin_php) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Some(id) = p.file_name().and_then(|n| n.to_str()).map(String::from) else {
            continue;
        };
        if !p.is_dir() || id.starts_with('.') || id.ends_with(".installing") {
            continue;
        }
        let Some(dir) = find_cgi_dir(&p) else {
            continue;
        };
        out.push(Installed {
            version: version_of(&id),
            has_ini: dir.join("php.ini").is_file(),
            is_default: false,
            dir,
            id,
        });
    }
    out.sort_by(|a, b| {
        version_key(&b.version)
            .cmp(&version_key(&a.version))
            .then(a.id.cmp(&b.id))
    });
    // Default: the configured one if it still exists, else none is marked (callers fall back to the first).
    if let Some(d) = default {
        for i in out.iter_mut() {
            i.is_default = i.id == d;
        }
    }
    out
}

/// The build "Preferred" sites should use: the configured default, else the newest.
pub fn preferred(list: &[Installed]) -> Option<&Installed> {
    list.iter().find(|i| i.is_default).or_else(|| list.first())
}

// ---------------------------------------------------------------- release list

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub branch: String,
    /// Install folder name = zip file stem.
    pub id: String,
    pub file: String,
    pub sha256: String,
    pub size: String,
}

/// Parse windows.php.net `releases.json`: newest NTS x64 zip per branch (php-cgi/FastCGI needs NTS).
pub fn parse_releases(json: &str) -> Result<Vec<Release>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("bad release list: {e}"))?;
    let obj = v.as_object().ok_or("bad release list")?;
    let mut out = vec![];
    for (branch, rel) in obj {
        let Some(version) = rel.get("version").and_then(Value::as_str) else {
            continue;
        };
        let Some(build) = rel.as_object().and_then(|o| {
            o.iter()
                .find(|(k, _)| k.starts_with("nts-") && k.ends_with("-x64"))
                .map(|(_, b)| b)
        }) else {
            continue;
        };
        let Some(zip) = build.get("zip") else {
            continue;
        };
        let (Some(file), Some(sha)) = (
            zip.get("path").and_then(Value::as_str),
            zip.get("sha256").and_then(Value::as_str),
        ) else {
            continue;
        };
        let id = file.trim_end_matches(".zip").to_string();
        if !valid_id(&id) || !file.ends_with(".zip") {
            continue;
        }
        out.push(Release {
            version: version.to_string(),
            branch: branch.clone(),
            id,
            file: file.to_string(),
            sha256: sha.to_ascii_lowercase(),
            size: zip
                .get("size")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        });
    }
    out.sort_by_key(|a| std::cmp::Reverse(version_key(&a.version)));
    Ok(out)
}

pub(crate) fn curl() -> Command {
    let mut c = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    c.stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    c
}

pub async fn fetch_releases() -> Result<Vec<Release>, String> {
    let out = curl()
        .args(["-fsSL", "--max-time", "30", RELEASES_URL])
        .output()
        .await
        .map_err(|e| format!("cannot run curl ({e}). Windows 10+ ships curl.exe; otherwise drop a PHP build into bin\\php by hand."))?;
    if !out.status.success() {
        return Err(format!(
            "cannot reach downloads.php.net: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    parse_releases(&String::from_utf8_lossy(&out.stdout))
}

// ---------------------------------------------------------------- downloads

#[derive(Debug, Serialize, Clone)]
pub struct Job {
    pub id: String,
    pub version: String,
    /// downloading | verifying | extracting | done | error
    pub state: &'static str,
    pub received: u64,
    pub total: u64,
    pub error: Option<String>,
}

pub type Jobs = std::sync::Mutex<HashMap<String, Job>>;

fn approx_bytes(size: &str) -> u64 {
    let n: f64 = size
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .trim()
        .parse()
        .unwrap_or(0.0);
    let unit = if size.to_ascii_uppercase().ends_with("KB") {
        1e3
    } else if size.to_ascii_uppercase().ends_with("GB") {
        1e9
    } else {
        1e6
    };
    (n * unit) as u64
}

pub(crate) fn set(jobs: &Jobs, id: &str, f: impl FnOnce(&mut Job)) {
    if let Some(j) = jobs.lock().unwrap().get_mut(id) {
        f(j);
    }
}

pub(crate) fn sha256_file(p: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) async fn extract(zip: &Path, to: &Path) -> Result<(), String> {
    let mut c = if cfg!(windows) {
        let mut c = Command::new("tar"); // bsdtar ships with Windows 10 1803+ and reads zip
        c.arg("-xf").arg(zip).arg("-C").arg(to);
        c
    } else {
        let mut c = Command::new("unzip");
        c.arg("-q").arg("-o").arg(zip).arg("-d").arg(to);
        c
    };
    c.stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let out = c
        .output()
        .await
        .map_err(|e| format!("cannot extract zip: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "extract failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Download, verify (SHA-256 from the official list) and unpack one release into `bin_php/<id>`.
/// Progress and errors land in `jobs[id]`. Safe to call once per id: a second call while running is ignored.
pub async fn install(jobs: std::sync::Arc<Jobs>, bin_php: PathBuf, rel: Release) {
    {
        let mut g = jobs.lock().unwrap();
        if matches!(g.get(&rel.id), Some(j) if !matches!(j.state, "done" | "error")) {
            return;
        }
        g.insert(
            rel.id.clone(),
            Job {
                id: rel.id.clone(),
                version: rel.version.clone(),
                state: "downloading",
                received: 0,
                total: approx_bytes(&rel.size),
                error: None,
            },
        );
    }
    let res = install_inner(&jobs, &bin_php, &rel).await;
    match res {
        Ok(()) => set(&jobs, &rel.id, |j| j.state = "done"),
        Err(e) => set(&jobs, &rel.id, |j| {
            j.state = "error";
            j.error = Some(e);
        }),
    }
}

async fn install_inner(jobs: &Jobs, bin_php: &Path, rel: &Release) -> Result<(), String> {
    let final_dir = bin_php.join(&rel.id);
    if final_dir.exists() {
        return Err(format!("{} already exists", final_dir.display()));
    }
    let tmp = bin_php.parent().unwrap_or(bin_php).join(".downloads");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(bin_php).map_err(|e| e.to_string())?;
    let part = tmp.join(format!("{}.zip.part", rel.id));
    let _ = std::fs::remove_file(&part);

    let mut last_err = String::new();
    let mut ok = false;
    for base in DOWNLOAD_BASES {
        let url = format!("{base}{}", rel.file);
        let mut child = curl()
            .args(["-fL", "--retry", "2", "--connect-timeout", "15", "-o"])
            .arg(&part)
            .arg(&url)
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run curl: {e}"))?;
        let status = loop {
            tokio::select! {
                st = child.wait() => break st.map_err(|e| e.to_string())?,
                _ = tokio::time::sleep(Duration::from_millis(300)) => {
                    let n = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                    set(jobs, &rel.id, |j| { j.received = n; if j.total < n { j.total = n; } });
                }
            }
        };
        if status.success() {
            ok = true;
            break;
        }
        last_err = format!("download failed from {url}");
        let _ = std::fs::remove_file(&part);
    }
    if !ok {
        return Err(last_err);
    }

    set(jobs, &rel.id, |j| j.state = "verifying");
    let (p2, want) = (part.clone(), rel.sha256.clone());
    let got = tokio::task::spawn_blocking(move || sha256_file(&p2))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    if got != want {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "SHA-256 mismatch (expected {want}, got {got}); file discarded"
        ));
    }

    set(jobs, &rel.id, |j| j.state = "extracting");
    let staging = bin_php.join(format!("{}.installing", rel.id));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    if let Err(e) = extract(&part, &staging).await {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    if !staging.join(php_cgi_name()).is_file() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err("archive does not contain php-cgi".into());
    }
    std::fs::rename(&staging, &final_dir).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&part);
    ensure_ini(&final_dir).map_err(|e| format!("installed, but php.ini setup failed: {e}"))?;
    crate::mailman::configure_new_php(&final_dir, &rustamp_core::data_dir(), bin_php);
    Ok(())
}

// ---------------------------------------------------------------- php.ini

/// Extensions enabled on a fresh ini: what WordPress, Laravel and OpenCart need.
const DEFAULT_EXTS: [&str; 14] = [
    "curl",
    "fileinfo",
    "gd",
    "intl",
    "mbstring",
    "exif",
    "mysqli",
    "openssl",
    "pdo_mysql",
    "pdo_sqlite",
    "sqlite3",
    "zip",
    "sodium",
    "opcache",
];

/// Settings every new php.ini starts with (the user can change them: PHP page, "Defaults").
pub const BUILT_IN_DEFAULTS: [(&str, &str); 7] = [
    ("memory_limit", "1024M"),
    ("upload_max_filesize", "128M"),
    ("post_max_size", "128M"),
    ("max_execution_time", "300"),
    ("display_errors", "On"),
    ("error_reporting", "E_ALL"),
    ("date.timezone", "UTC"),
];

fn defaults_file() -> PathBuf {
    rustamp_core::data_dir().join("php-defaults.json")
}

/// The defaults applied to a fresh php.ini: the built-in list, overridden by what the user saved.
pub fn load_defaults() -> std::collections::BTreeMap<String, String> {
    let mut m: std::collections::BTreeMap<String, String> = BUILT_IN_DEFAULTS
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    if let Some(saved) = std::fs::read_to_string(defaults_file())
        .ok()
        .and_then(|t| serde_json::from_str::<std::collections::BTreeMap<String, String>>(&t).ok())
    {
        for (k, v) in saved {
            if QUICK_KEYS.contains(&k.as_str()) && safe_ini_value(&v) {
                m.insert(k, v);
            }
        }
    }
    m
}

/// Validate and store the defaults. Unknown keys and unsafe values are rejected.
pub fn save_defaults(vals: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
    for (k, v) in vals {
        if !QUICK_KEYS.contains(&k.as_str()) {
            return Err(format!("unknown setting {k}"));
        }
        if !safe_ini_value(v) {
            return Err(format!("invalid value for {k}"));
        }
    }
    let f = defaults_file();
    if let Some(p) = f.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        &f,
        serde_json::to_string_pretty(vals).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

/// Create `php.ini` from `php.ini-development` if missing, with the saved defaults. Never overwrites an existing file.
pub fn ensure_ini(dir: &Path) -> std::io::Result<PathBuf> {
    ensure_ini_with(dir, &load_defaults())
}

pub fn ensure_ini_with(
    dir: &Path,
    defaults: &std::collections::BTreeMap<String, String>,
) -> std::io::Result<PathBuf> {
    let ini = dir.join("php.ini");
    if ini.is_file() {
        ensure_ca(dir);
        return Ok(ini);
    }
    let src = ["php.ini-development", "php.ini-production"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file());
    let mut text = match src {
        Some(p) => std::fs::read_to_string(p)?,
        None => String::new(),
    };
    text = set_ini_key(&text, "extension_dir", "\"ext\"");
    for (k, v) in defaults {
        text = set_ini_key(&text, k, v);
    }
    for e in DEFAULT_EXTS {
        if dir.join("ext").join(format!("php_{e}.dll")).is_file() || !cfg!(windows) {
            text = set_extension(&text, e, true);
        }
    }
    std::fs::write(&ini, text)?;
    ensure_ca(dir);
    Ok(ini)
}

/// Mozilla's CA bundle (curl.se/ca/cacert.pem). PHP on Windows ships without one, so cURL and openssl fail with
/// "unable to get local issuer certificate" on every https:// call (updates, licence checks, payment and API calls).
const CA_BUNDLE: &[u8] = include_bytes!("../assets/cacert.pem");

/// `<root>` of a PHP folder `<root>/bin/php/<build>`.
fn root_of(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "bin"))
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Write `<root>/conf/cacert.pem` once and point `curl.cainfo` and `openssl.cafile` at it, unless the ini already names
/// a bundle that exists. Returns true when php.ini changed.
pub fn ensure_ca(dir: &Path) -> bool {
    let Some(root) = root_of(dir) else {
        return false;
    };
    let ca = root.join("conf").join("cacert.pem");
    if !ca.is_file() {
        let _ = std::fs::create_dir_all(root.join("conf"));
        if std::fs::write(&ca, CA_BUNDLE).is_err() {
            return false;
        }
    }
    let ini = dir.join("php.ini");
    let Ok(text) = std::fs::read_to_string(&ini) else {
        return false;
    };
    let want = ca.to_string_lossy().replace('\\', "/");
    let mut t = text.clone();
    for key in ["curl.cainfo", "openssl.cafile"] {
        let cur = get_ini_value(&t, key).unwrap_or_default();
        if cur.is_empty() || !Path::new(&cur).is_file() {
            t = set_ini_key(&t, key, &format!("\"{want}\""));
        }
    }
    t != text && std::fs::write(&ini, t).is_ok()
}

fn key_of(line: &str) -> Option<(&str, &str, bool)> {
    // returns (key, value, commented)
    let t = line.trim_start();
    let (body, commented) = match t.strip_prefix(';') {
        Some(r) => (r.trim_start(), true),
        None => (t, false),
    };
    let (k, v) = body.split_once('=')?;
    let k = k.trim();
    if k.is_empty()
        || !k
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return None;
    }
    Some((k, v.trim(), commented))
}

/// Value of an active (uncommented) key, unquoted.
pub fn get_ini_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(key_of)
        .find(|(k, _, c)| !c && k.eq_ignore_ascii_case(key))
        .map(|(_, v, _)| v.trim_matches('"').to_string())
}

/// Set `key = value`: edits the first active line, else uncomments the first commented template line, else appends.
pub fn set_ini_key(text: &str, key: &str, value: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let pick = lines
        .iter()
        .position(|l| matches!(key_of(l), Some((k, _, false)) if k.eq_ignore_ascii_case(key)))
        .or_else(|| {
            lines.iter().position(
                |l| matches!(key_of(l), Some((k, _, true)) if k.eq_ignore_ascii_case(key)),
            )
        });
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    match pick {
        Some(i) => out[i] = format!("{key} = {value}"),
        None => out.push(format!("{key} = {value}")),
    }
    let mut s = out.join(nl);
    s.push_str(nl);
    s
}

fn ext_key(name: &str) -> &'static str {
    if name == "opcache" {
        "zend_extension"
    } else {
        "extension"
    }
}

fn ext_matches(value: &str, name: &str) -> bool {
    let v = value.trim_matches('"').trim_matches('\'');
    let v = v.rsplit(['/', '\\']).next().unwrap_or(v);
    let v = v
        .strip_suffix(".dll")
        .or_else(|| v.strip_suffix(".so"))
        .unwrap_or(v);
    let v = v.strip_prefix("php_").unwrap_or(v);
    v.eq_ignore_ascii_case(name)
}

pub fn extension_enabled(text: &str, name: &str) -> bool {
    text.lines()
        .filter_map(key_of)
        .any(|(k, v, c)| !c && (k == "extension" || k == "zend_extension") && ext_matches(v, name))
}

pub fn set_extension(text: &str, name: &str, enabled: bool) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = vec![];
    let mut done = false;
    for l in text.lines() {
        match key_of(l) {
            Some((k, v, commented))
                if (k == "extension" || k == "zend_extension") && ext_matches(v, name) =>
            {
                if done {
                    // keep at most one active line for this extension
                    out.push(if commented || !enabled {
                        l.to_string()
                    } else {
                        format!(";{l}")
                    });
                    continue;
                }
                done = true;
                out.push(if enabled {
                    format!("{k}={v}")
                } else {
                    format!(";{k}={v}")
                });
            }
            _ => out.push(l.to_string()),
        }
    }
    if !done && enabled {
        out.push(format!("{}={}", ext_key(name), name));
    }
    let mut s = out.join(nl);
    s.push_str(nl);
    s
}

#[derive(Debug, Serialize)]
pub struct Ext {
    pub name: String,
    pub enabled: bool,
}

/// DLLs found in `ext/` plus anything the ini already references (so Linux dev boxes and odd layouts still show something).
pub fn list_extensions(dir: &Path, ini_text: &str) -> Vec<Ext> {
    let mut names: Vec<String> = vec![];
    if let Ok(rd) = std::fs::read_dir(dir.join("ext")) {
        for e in rd.flatten() {
            let f = e.file_name().to_string_lossy().to_string();
            if let Some(n) = f.strip_prefix("php_").and_then(|r| r.strip_suffix(".dll")) {
                names.push(n.to_string());
            }
        }
    }
    for (k, v, _) in ini_text.lines().filter_map(key_of) {
        if k == "extension" || k == "zend_extension" {
            let n = v
                .trim_matches('"')
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(v)
                .trim_end_matches(".dll")
                .trim_start_matches("php_")
                .to_string();
            if !n.is_empty() {
                names.push(n);
            }
        }
    }
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|n| Ext {
            enabled: extension_enabled(ini_text, &n),
            name: n,
        })
        .collect()
}

/// Keys exposed by the "Quick settings" tab.
pub const QUICK_KEYS: [&str; 7] = [
    "memory_limit",
    "upload_max_filesize",
    "post_max_size",
    "max_execution_time",
    "display_errors",
    "error_reporting",
    "date.timezone",
];

/// Values allowed for quick settings: short, no quotes/newlines/semicolons that could break the ini.
pub fn safe_ini_value(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 80
        && v.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'.' | b'/' | b'-' | b'+' | b' ' | b'&' | b'~' | b'|' | b'^' | b'!'
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "; comment\n;extension_dir = \"ext\"\n;extension=curl\nextension=mbstring\n;zend_extension=opcache\nmemory_limit = 128M\n; display_errors\n;   Default Value: Off\ndisplay_errors = On\n";

    #[test]
    fn version_parsing() {
        assert_eq!(version_of("php-8.4.28-nts-Win32-vs17-x64"), "8.4.28");
        assert_eq!(version_of("php-7.4.33"), "7.4.33");
        assert_eq!(version_of("custom"), "custom");
        assert!(version_key("8.10.1") > version_key("8.9.9"));
    }

    #[test]
    fn id_rules() {
        assert!(valid_id("php-8.4.28-nts-Win32-vs17-x64"));
        assert!(
            !valid_id("../x")
                && !valid_id("a/b")
                && !valid_id("a\\b")
                && !valid_id("")
                && !valid_id(".hidden")
        );
    }

    #[test]
    fn ini_keys() {
        assert_eq!(get_ini_value(INI, "memory_limit").as_deref(), Some("128M"));
        assert_eq!(get_ini_value(INI, "extension_dir"), None);
        let t = set_ini_key(INI, "memory_limit", "512M");
        assert_eq!(get_ini_value(&t, "memory_limit").as_deref(), Some("512M"));
        let t = set_ini_key(&t, "extension_dir", "\"ext\"");
        assert_eq!(get_ini_value(&t, "extension_dir").as_deref(), Some("ext"));
        let t = set_ini_key(&t, "max_execution_time", "120");
        assert_eq!(
            get_ini_value(&t, "max_execution_time").as_deref(),
            Some("120")
        );
        assert_eq!(
            t.matches("display_errors").count(),
            INI.matches("display_errors").count()
        );
    }

    #[test]
    fn extensions() {
        assert!(extension_enabled(INI, "mbstring"));
        assert!(!extension_enabled(INI, "curl"));
        let t = set_extension(INI, "curl", true);
        assert!(extension_enabled(&t, "curl"));
        let t = set_extension(&t, "mbstring", false);
        assert!(!extension_enabled(&t, "mbstring"));
        let t = set_extension(&t, "opcache", true);
        assert!(extension_enabled(&t, "opcache") && t.contains("zend_extension=opcache"));
        let t = set_extension(&t, "gd", true); // not in file: appended
        assert!(extension_enabled(&t, "gd"));
        assert!(ext_matches("php_curl.dll", "curl") && ext_matches("\"ext/php_curl.dll\"", "curl"));
        let l = list_extensions(Path::new("/nonexistent"), &t);
        assert!(l.iter().any(|e| e.name == "curl" && e.enabled));
        assert!(l.iter().any(|e| e.name == "mbstring" && !e.enabled));
    }

    #[test]
    fn crlf_preserved() {
        let t = set_ini_key("a = 1\r\nb = 2\r\n", "a", "9");
        assert_eq!(t, "a = 9\r\nb = 2\r\n");
    }

    #[test]
    fn release_list() {
        let j = r#"{"8.4":{"version":"8.4.28","source":{},"nts-vs17-x64":{"mtime":"x","zip":{"path":"php-8.4.28-nts-Win32-vs17-x64.zip","size":"31.5MB","sha256":"AB"}},"ts-vs17-x64":{"zip":{"path":"php-8.4.28-Win32-vs17-x64.zip","size":"1MB","sha256":"cd"}}},
                    "7.4":{"version":"7.4.33","nts-vc15-x64":{"zip":{"path":"php-7.4.33-nts-Win32-vc15-x64.zip","size":"24.92MB","sha256":"ef"}}},
                    "bad":{"version":"1.0.0","nts-vs17-x64":{"zip":{"path":"../evil.zip","size":"1MB","sha256":"00"}}}}"#;
        let r = parse_releases(j).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].version, "8.4.28");
        assert_eq!(r[0].id, "php-8.4.28-nts-Win32-vs17-x64");
        assert_eq!(r[0].sha256, "ab");
        assert_eq!(r[1].version, "7.4.33");
        assert!(parse_releases("nope").is_err());
        assert_eq!(approx_bytes("24.92MB"), 24_920_000);
    }

    #[test]
    fn scan_and_default() {
        let root = std::env::temp_dir().join(format!("rustamp-phpman-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (d, nested) in [("php-8.2.1", false), ("php-8.4.2", true), ("junk", false)] {
            let base = root.join(d);
            let real = if nested {
                base.join("inner")
            } else {
                base.clone()
            };
            std::fs::create_dir_all(&real).unwrap();
            if d != "junk" {
                std::fs::write(real.join(php_cgi_name()), "").unwrap();
            }
        }
        let l = installed(&root, Some("php-8.2.1"));
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].version, "8.4.2");
        assert!(l[0].dir.ends_with("inner"));
        assert_eq!(preferred(&l).unwrap().id, "php-8.2.1");
        let l = installed(&root, None);
        assert_eq!(preferred(&l).unwrap().id, "php-8.4.2");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn move_build_nested_layout() {
        let root = std::env::temp_dir().join(format!("rustamp-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let b = root.join("src").join("php-8.1.0-Win32");
        std::fs::create_dir_all(b.join("bin").join("win32")).unwrap();
        std::fs::write(b.join("bin").join("win32").join(php_cgi_name()), "x").unwrap();
        let dst = root.join("bin").join("php");
        let (name, warn) = move_build(&b, &dst).unwrap();
        assert_eq!(name, "php-8.1.0-Win32");
        assert!(warn.is_none() && !b.exists());
        let l = installed(&dst, None);
        assert_eq!(l.len(), 1);
        assert!(l[0].dir.ends_with("win32"));
        assert!(move_build(&b, &dst).is_err());
        // Copy mode leaves the source in place.
        let c = root.join("src").join("php-8.2.0-Win32");
        std::fs::create_dir_all(c.join("bin").join("win32")).unwrap();
        std::fs::write(c.join("bin").join("win32").join(php_cgi_name()), "x").unwrap();
        let (n2, w2) = import_build(&c, &dst, true).unwrap();
        assert!(n2 == "php-8.2.0-Win32" && w2.is_none() && c.exists() && dst.join(&n2).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn new_ini_gets_the_defaults() {
        let d = std::env::temp_dir().join(format!("rustamp-ini-def-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("php.ini-development"), INI).unwrap();
        let mut m: std::collections::BTreeMap<String, String> = BUILT_IN_DEFAULTS
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let t = std::fs::read_to_string(ensure_ini_with(&d, &m).unwrap()).unwrap();
        assert_eq!(get_ini_value(&t, "memory_limit").as_deref(), Some("1024M"));
        assert_eq!(get_ini_value(&t, "date.timezone").as_deref(), Some("UTC"));
        std::fs::remove_file(d.join("php.ini")).unwrap();
        m.insert("memory_limit".into(), "2G".into());
        let t = std::fs::read_to_string(ensure_ini_with(&d, &m).unwrap()).unwrap();
        assert_eq!(get_ini_value(&t, "memory_limit").as_deref(), Some("2G"));
        assert!(
            save_defaults(&std::iter::once(("evil".to_string(), "1".to_string())).collect())
                .is_err()
        );
        assert!(
            save_defaults(
                &std::iter::once(("memory_limit".to_string(), "1;x".to_string())).collect()
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ensure_ini_creates_once() {
        let d = std::env::temp_dir().join(format!("rustamp-ini-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("php.ini-development"), INI).unwrap();
        let p = ensure_ini(&d).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert_eq!(get_ini_value(&t, "extension_dir").as_deref(), Some("ext"));
        std::fs::write(&p, "mine=1\n").unwrap();
        ensure_ini(&d).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "mine=1\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ca_bundle_is_written_and_wired_into_php_ini() {
        let root = std::env::temp_dir().join(format!("rustamp-ca-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let php = root.join("bin").join("php").join("php-8.2.0");
        std::fs::create_dir_all(&php).unwrap();
        std::fs::write(
            php.join("php.ini"),
            ";curl.cainfo =\n;openssl.cafile=\nmemory_limit = 128M\n",
        )
        .unwrap();
        assert!(ensure_ca(&php));
        let t = std::fs::read_to_string(php.join("php.ini")).unwrap();
        let ca = get_ini_value(&t, "curl.cainfo").unwrap();
        assert!(ca.ends_with("conf/cacert.pem") && Path::new(&ca).is_file());
        assert_eq!(
            get_ini_value(&t, "openssl.cafile").as_deref(),
            Some(ca.as_str())
        );
        assert!(!ensure_ca(&php), "second run changes nothing");
        // a bundle the user already points at (and that exists) is left alone
        let mine = root.join("mine.pem");
        std::fs::write(&mine, "x").unwrap();
        std::fs::write(
            php.join("php.ini"),
            format!("curl.cainfo=\"{}\"\n", mine.display()),
        )
        .unwrap();
        ensure_ca(&php);
        assert_eq!(
            get_ini_value(
                &std::fs::read_to_string(php.join("php.ini")).unwrap(),
                "curl.cainfo"
            )
            .unwrap(),
            mine.display().to_string()
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
