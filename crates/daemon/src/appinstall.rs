//! One-click installers for Laravel (via Composer, which RUSTAMP keeps under `<root>/apps/composer`) and OpenCart.
//! Both install into the site's project folder `<project>/website`; Laravel is then served from `website/public`.
use crate::phpman::{self, Job, Jobs};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;

const COMPOSER_URL: &str = "https://getcomposer.org/download/latest-stable/composer.phar";
const COMPOSER_SUM: &str = "https://getcomposer.org/download/latest-stable/composer.phar.sha256sum";
const OPENCART_API: &str = "https://api.github.com/repos/opencart/opencart/releases/latest";

#[derive(Clone)]
pub struct Opts {
    /// `laravel` | `opencart`
    pub app: &'static str,
    pub domain: String,
    /// The folder the site is served from before the install (`<project>/website`).
    pub root: PathBuf,
    pub tmp: PathBuf,
    pub php_dir: PathBuf,
    pub composer_dir: PathBuf,
    pub composer_home: PathBuf,
    pub site_url: String,
    pub db_name: String,
    pub db_host: String,
    pub db_port: u16,
    pub db_user: String,
    pub db_pass: String,
    pub admin_user: String,
    pub admin_pass: String,
    pub admin_email: String,
}

pub fn job_id(app: &str, domain: &str) -> String {
    format!("app:{app}:{domain}")
}

fn php_exe(dir: &Path) -> Option<PathBuf> {
    let p = dir.join(if cfg!(windows) { "php.exe" } else { "php" });
    p.is_file().then_some(p)
}

/// Fine for an installer when it is empty or holds only the placeholder RUSTAMP wrote.
pub fn folder_ready(root: &Path, app: &str) -> Result<(), String> {
    if root.join("artisan").exists()
        || root.join("system").join("startup.php").exists()
        || root.join("wp-config.php").exists()
    {
        return Err("an application is already in this folder".into());
    }
    for e in std::fs::read_dir(root)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let n = e.file_name().to_string_lossy().into_owned();
        if n == "index.php" {
            let t = std::fs::read_to_string(e.path()).unwrap_or_default();
            if !t.contains("is running on RUSTAMP Server") {
                return Err(
                    "the folder already has an index.php of your own; use an empty site".into(),
                );
            }
        } else if !n.starts_with('.') {
            return Err(format!(
                "the folder is not empty ({n}); {app} needs an empty site"
            ));
        }
    }
    Ok(())
}

fn step(jobs: &Jobs, id: &str, state: &'static str) {
    phpman::set(jobs, id, |j| j.state = state);
}

pub fn quiet(mut c: Command) -> Command {
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    c
}

fn tail(out: &std::process::Output) -> String {
    let t = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let t = t.trim();
    let n = t.chars().count();
    if n <= 700 {
        return t.to_string();
    }
    format!(
        "{} … {}",
        t.chars().take(300).collect::<String>(),
        t.chars().skip(n - 350).collect::<String>()
    )
}

/// Where Composer lives: `composer.phar` in `<root>/apps/composer` (next to phpMyAdmin), its cache and credentials
/// (`COMPOSER_HOME`) in `<bin>/composer/home`, which the web server never serves. A phar from the older
/// `<bin>/composer` location is moved over once.
pub fn composer_dirs(cfg: &rustamp_core::Config) -> (PathBuf, PathBuf) {
    let bin = cfg
        .bin_dir("php")
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| cfg.bin_dir("php"));
    let old = bin.join("composer");
    let dir = cfg.root().join("apps").join("composer");
    let (new_phar, old_phar) = (dir.join("composer.phar"), old.join("composer.phar"));
    if !new_phar.is_file()
        && old_phar.is_file()
        && std::fs::create_dir_all(&dir).is_ok()
        && std::fs::rename(&old_phar, &new_phar).is_err()
        && std::fs::copy(&old_phar, &new_phar).is_ok()
    {
        let _ = std::fs::remove_file(&old_phar);
    }
    (dir, old.join("home"))
}

/// composer.phar kept in RUSTAMP's own folder and verified against the checksum getcomposer.org publishes.
pub async fn ensure_composer(dir: &Path) -> Result<PathBuf, String> {
    let phar = dir.join("composer.phar");
    if std::fs::metadata(&phar)
        .map(|m| m.len() > 500_000)
        .unwrap_or(false)
    {
        return Ok(phar);
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let part = dir.join("composer.phar.part");
    let ok = phpman::curl()
        .args(["-fsSL", "--max-time", "300", "-o"])
        .arg(&part)
        .arg(COMPOSER_URL)
        .status()
        .await
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if !ok.success() {
        return Err(rustamp_core::diag::diag(
            "Composer could not be downloaded",
            "getcomposer.org did not answer",
            "check your internet connection, proxy or firewall, then try again",
        ));
    }
    let want = phpman::curl()
        .args(["-fsSL", "--max-time", "30", COMPOSER_SUM])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    let want = String::from_utf8_lossy(&want.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let got = phpman::sha256_file(&part).map_err(|e| e.to_string())?;
    if want.len() != 64 || want != got {
        let _ = std::fs::remove_file(&part);
        return Err(rustamp_core::diag::diag(
            "The Composer download was rejected",
            "it does not match its published SHA-256",
            "try again; if it repeats, the connection may be altering the file (proxy or antivirus)",
        ));
    }
    std::fs::rename(&part, &phar).map_err(|e| e.to_string())?;
    Ok(phar)
}

/// Set `KEY=value` in a .env text: replaces the line (also a commented one) or appends it.
pub fn set_env(text: &str, key: &str, val: &str) -> String {
    let line = format!("{key}={val}");
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            let body = l.trim_start().trim_start_matches('#').trim_start();
            if !found && body.starts_with(&format!("{key}=")) {
                found = true;
                line.clone()
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        out.push(line);
    }
    out.join("\n") + "\n"
}

fn env_quote(v: &str) -> String {
    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Runs the install and returns the folder the site must be served from afterwards. The caller marks the job done.
pub async fn run(jobs: &Jobs, id: &str, o: &Opts) -> Result<PathBuf, String> {
    let php = php_exe(&o.php_dir)
        .ok_or_else(|| format!("php CLI not found in {}", o.php_dir.display()))?;
    folder_ready(&o.root, o.app)?;
    let _ = phpman::ensure_ini(&o.php_dir);
    std::fs::create_dir_all(&o.tmp).map_err(|e| e.to_string())?;
    match o.app {
        "laravel" => laravel(jobs, id, o, &php).await,
        "opencart" => opencart(jobs, id, o, &php).await,
        _ => Err("unknown application".into()),
    }
}

async fn laravel(jobs: &Jobs, id: &str, o: &Opts, php: &Path) -> Result<PathBuf, String> {
    step(jobs, id, "downloading");
    let phar = ensure_composer(&o.composer_dir).await?;
    // placeholder page out: composer needs an empty folder
    let _ = std::fs::remove_file(o.root.join("index.php"));
    step(jobs, id, "installing");
    let mut c = Command::new(php);
    c.arg(&phar)
        .args([
            "create-project",
            "--no-interaction",
            "--prefer-dist",
            "--no-ansi",
            "laravel/laravel",
        ])
        .arg(&o.root)
        .current_dir(&o.tmp)
        .env("COMPOSER_HOME", &o.composer_home)
        .env("COMPOSER_ALLOW_SUPERUSER", "1")
        .env("COMPOSER_NO_INTERACTION", "1");
    let out = tokio::time::timeout(Duration::from_secs(1500), quiet(c).output())
        .await
        .map_err(|_| {
            rustamp_core::diag::diag(
                "Composer took too long",
                "it did not finish within 25 minutes",
                "try again with a faster connection, or run the install by hand in the site folder",
            )
        })?
        .map_err(|e| e.to_string())?;
    if !out.status.success() || !o.root.join("artisan").is_file() {
        return Err(format!(
            "Composer could not create the Laravel project: {}",
            tail(&out)
        ));
    }
    step(jobs, id, "configuring");
    let env_path = o.root.join(".env");
    let mut env = std::fs::read_to_string(&env_path).unwrap_or_default();
    for (k, v) in [
        ("APP_URL", o.site_url.clone()),
        ("DB_CONNECTION", "mysql".into()),
        ("DB_HOST", o.db_host.clone()),
        ("DB_PORT", o.db_port.to_string()),
        ("DB_DATABASE", o.db_name.clone()),
        ("DB_USERNAME", env_quote(&o.db_user)),
        ("DB_PASSWORD", env_quote(&o.db_pass)),
    ] {
        env = set_env(&env, k, &v);
    }
    std::fs::write(&env_path, env).map_err(|e| e.to_string())?;
    let mut c = Command::new(php);
    c.args(["artisan", "migrate", "--force", "--no-interaction"])
        .current_dir(&o.root);
    let out = tokio::time::timeout(Duration::from_secs(300), quiet(c).output())
        .await
        .map_err(|_| "the Laravel migration timed out".to_string())?
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "Laravel was installed, but its database tables could not be created: {}",
            tail(&out)
        ));
    }
    Ok(o.root.join("public"))
}

/// The newest release zip of OpenCart from GitHub.
async fn opencart_url() -> Result<String, String> {
    let out = phpman::curl()
        .args([
            "-fsSL",
            "--max-time",
            "30",
            "-H",
            "User-Agent: rustamp",
            OPENCART_API,
        ])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(rustamp_core::diag::diag(
            "Cannot find the latest OpenCart",
            "api.github.com did not answer",
            "check your internet connection, proxy or firewall, then try again",
        ));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let asset = v["assets"].as_array().and_then(|a| {
        a.iter().find(|x| {
            x["name"]
                .as_str()
                .map(|n| n.ends_with(".zip"))
                .unwrap_or(false)
        })
    });
    asset
        .and_then(|a| a["browser_download_url"].as_str())
        .or_else(|| v["zipball_url"].as_str())
        .map(String::from)
        .ok_or_else(|| "no OpenCart download found".into())
}

/// The folder holding install/ + system/ inside an unpacked OpenCart archive (`upload/`, possibly one level down).
fn find_upload(stage: &Path) -> Option<PathBuf> {
    let ok =
        |d: &Path| d.join("install").join("cli_install.php").is_file() && d.join("system").is_dir();
    if ok(stage) {
        return Some(stage.to_path_buf());
    }
    for e in std::fs::read_dir(stage).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if ok(&p.join("upload")) {
                return Some(p.join("upload"));
            }
            if ok(&p) {
                return Some(p);
            }
            if let Some(f) =
                find_upload(&p).filter(|_| p.file_name().map(|n| n != "install").unwrap_or(true))
            {
                return Some(f);
            }
        }
    }
    None
}

async fn opencart(jobs: &Jobs, id: &str, o: &Opts, php: &Path) -> Result<PathBuf, String> {
    step(jobs, id, "downloading");
    let zip = o.tmp.join("opencart.zip");
    // RUSTAMP_OPENCART_ZIP: use a zip you already have (offline installs, tests)
    if let Some(local) = std::env::var_os("RUSTAMP_OPENCART_ZIP")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        std::fs::copy(&local, &zip).map_err(|e| e.to_string())?;
    } else {
        let url = opencart_url().await?;
        let ok = phpman::curl()
            .args(["-fsSL", "--max-time", "900", "-o"])
            .arg(&zip)
            .arg(&url)
            .status()
            .await
            .map_err(|e| format!("cannot run curl: {e}"))?;
        if !ok.success() {
            return Err(rustamp_core::diag::diag(
                "OpenCart could not be downloaded",
                "GitHub did not answer",
                "check your internet connection, proxy or firewall, then try again",
            ));
        }
    }
    step(jobs, id, "extracting");
    let stage = o.tmp.join("oc-stage");
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    phpman::extract(&zip, &stage).await?;
    let src = find_upload(&stage).ok_or("unexpected OpenCart archive layout")?;
    let _ = std::fs::remove_file(o.root.join("index.php"));
    crate::wpman::move_all(&src, &o.root)
        .map_err(|e| format!("cannot place the OpenCart files: {e}"))?;
    let _ = std::fs::remove_dir_all(&stage);
    let _ = std::fs::remove_file(&zip);

    step(jobs, id, "configuring");
    // the installer writes these two files and wants them to exist already
    for f in ["config.php", "admin/config.php"] {
        let p = o.root.join(f);
        if !p.exists() {
            std::fs::write(&p, "").map_err(|e| e.to_string())?;
        }
    }
    let server = format!("{}/", o.site_url);
    let mut c = Command::new(php);
    c.arg("cli_install.php")
        .arg("install")
        .args([
            "--db_hostname",
            &o.db_host,
            "--db_username",
            &o.db_user,
            "--db_password",
            &o.db_pass,
            "--db_database",
            &o.db_name,
        ])
        .args(["--db_driver", "mysqli", "--db_port", &o.db_port.to_string()])
        .args([
            "--username",
            &o.admin_user,
            "--password",
            &o.admin_pass,
            "--email",
            &o.admin_email,
            "--http_server",
            &server,
        ])
        .current_dir(o.root.join("install"));
    let out = tokio::time::timeout(Duration::from_secs(300), quiet(c).output())
        .await
        .map_err(|_| "the OpenCart install timed out".to_string())?
        .map_err(|e| e.to_string())?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let configured = std::fs::metadata(o.root.join("config.php"))
        .map(|m| m.len() > 50)
        .unwrap_or(false);
    if !out.status.success()
        || !configured
        || text.to_ascii_lowercase().contains("error") && !configured
    {
        return Err(format!("OpenCart install failed: {}", tail(&out)));
    }
    let _ = std::fs::remove_dir_all(o.root.join("install")); // OpenCart refuses to run while it is there
    Ok(o.root.clone())
}

/// Spawned by the API: run, then let `finish` switch the site's folder before the job is shown as done.
pub async fn install<F, Fut>(jobs: Arc<Jobs>, o: Opts, finish: F)
where
    F: FnOnce(PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    let id = job_id(o.app, &o.domain);
    {
        let mut g = jobs.lock().unwrap();
        if matches!(g.get(&id), Some(j) if !matches!(j.state, "done" | "error")) {
            return;
        }
        let label = if o.app == "laravel" {
            "Laravel"
        } else {
            "OpenCart"
        };
        g.insert(
            id.clone(),
            Job {
                id: id.clone(),
                version: label.into(),
                state: "downloading",
                received: 0,
                total: 0,
                error: None,
            },
        );
    }
    let res = match run(&jobs, &id, &o).await {
        Ok(docroot) => finish(docroot).await,
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_dir_all(&o.tmp);
    match res {
        Ok(()) => step(&jobs, &id, "done"),
        Err(e) => phpman::set(&jobs, &id, |j| {
            j.state = "error";
            j.error = Some(e);
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_lines_are_replaced_or_added() {
        let t = "APP_NAME=Laravel\n# DB_HOST=127.0.0.1\nDB_DATABASE=laravel\n";
        let r = set_env(t, "DB_HOST", "10.0.0.1");
        assert!(r.contains("\nDB_HOST=10.0.0.1\n") && !r.contains('#'));
        let r = set_env(&r, "DB_PORT", "3307");
        assert!(r.ends_with("DB_PORT=3307\n"));
        assert_eq!(
            set_env(&r, "DB_DATABASE", "x")
                .matches("DB_DATABASE")
                .count(),
            1
        );
    }
}
