//! Composer as an app in `<root>/apps/composer`, like phpMyAdmin: RUSTAMP keeps `composer.phar` there, shows its version,
//! looks for a newer one on getcomposer.org and updates it. Running Composer commands is left to Composer itself
//! (RUSTAMP's Laravel installer already uses this same copy with the site's own PHP).

use std::{path::PathBuf, sync::Arc, time::Duration};

use rustamp_core::SiteKind;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::{Daemon, appinstall, phpman};

/// "Composer version 2.8.12 2025-09-19 ..." -> "2.8.12".
pub fn parse_version(line: &str) -> String {
    let mut it = line.split_whitespace();
    while let Some(w) = it.next() {
        if w.eq_ignore_ascii_case("version") {
            return it.next().unwrap_or("").to_string();
        }
    }
    String::new()
}

/// The PHP CLI to run composer.phar with: the version asked for (a folder name under bin/php), else the default one, else the
/// PHP of the first PHP site. Returns its id too, so the page can show what is in use.
fn php_cli(cfg: &rustamp_core::Config, want: &str) -> Option<(String, PathBuf)> {
    let exe = if cfg!(windows) { "php.exe" } else { "php" };
    let list = phpman::installed(&cfg.bin_dir("php"), cfg.default_php.as_deref());
    let pick = list
        .iter()
        .find(|i| !want.is_empty() && i.id == want)
        .or_else(|| phpman::preferred(&list));
    if let Some(i) = pick {
        let p = i.dir.join(exe);
        if p.is_file() {
            return Some((i.id.clone(), p));
        }
    }
    cfg.sites
        .iter()
        .find_map(|s| match &s.kind {
            SiteKind::Php { php_dir, .. } => Some(php_dir.join(exe)).filter(|p| p.is_file()),
            _ => None,
        })
        .map(|p| (String::new(), p))
}

pub async fn info(d: &Arc<Daemon>, want: &str) -> Value {
    let cfg = d.config().await;
    let (cdir, chome) = appinstall::composer_dirs(&cfg);
    let phar = cdir.join("composer.phar");
    let size = std::fs::metadata(&phar).map(|m| m.len()).unwrap_or(0);
    let cli = php_cli(&cfg, want);
    let mut version = String::new();
    if size > 500_000
        && let Some((_, php)) = &cli
    {
        let mut c = Command::new(php);
        c.arg(&phar)
            .args(["--version", "--no-ansi"])
            .env("COMPOSER_HOME", &chome)
            .env("COMPOSER_ALLOW_SUPERUSER", "1");
        if let Ok(Ok(o)) =
            tokio::time::timeout(Duration::from_secs(20), appinstall::quiet(c).output()).await
        {
            version = parse_version(
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .unwrap_or(""),
            );
        }
    }
    let phps: Vec<Value> = phpman::installed(&cfg.bin_dir("php"), cfg.default_php.as_deref())
        .into_iter()
        .map(|i| json!({ "id": i.id, "version": i.version, "is_default": i.is_default }))
        .collect();
    json!({ "installed": size > 500_000, "path": phar.display().to_string(), "folder": cdir.display().to_string(), "size": size, "version": version, "home": chome.display().to_string(), "has_php": cli.is_some(), "php": cli.map(|c| c.0).unwrap_or_default(), "phps": phps })
}

/// Newest stable Composer according to getcomposer.org, and whether the installed one is older.
pub async fn latest(d: &Arc<Daemon>, want: &str) -> Value {
    let cur = info(d, want).await["version"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let out = phpman::curl()
        .args([
            "-fsSL",
            "--max-time",
            "20",
            "https://getcomposer.org/versions",
        ])
        .output()
        .await;
    let Ok(out) = out.map_err(|e| e.to_string()).and_then(|o| {
        if o.status.success() {
            Ok(o)
        } else {
            Err(rustamp_core::diag::diag(
                "Cannot reach getcomposer.org",
                "the download failed",
                "check your internet connection, proxy or firewall, then try again",
            ))
        }
    }) else {
        return json!({ "ok": false, "error": "cannot reach getcomposer.org", "current": cur });
    };
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let newest = v["stable"][0]["version"].as_str().unwrap_or("").to_string();
    if newest.is_empty() {
        return json!({ "ok": false, "error": "unexpected answer from getcomposer.org", "current": cur });
    }
    let update = !cur.is_empty() && phpman::version_key(&cur) < phpman::version_key(&newest);
    json!({ "ok": true, "current": cur, "latest": newest, "update": update })
}

/// Downloads composer.phar into `<root>/apps/composer` now (otherwise it is fetched the first time Laravel is installed).
pub async fn install(d: &Arc<Daemon>, want: &str) -> Result<Value, String> {
    let cfg = d.config().await;
    let (cdir, _) = appinstall::composer_dirs(&cfg);
    appinstall::ensure_composer(&cdir).await?;
    Ok(info(d, want).await)
}

/// `composer self-update` on RUSTAMP's own copy (Composer checks the signature itself and keeps the old version for a rollback).
pub async fn update(d: &Arc<Daemon>, want: &str) -> Result<Value, String> {
    let cfg = d.config().await;
    let (cdir, chome) = appinstall::composer_dirs(&cfg);
    let phar = appinstall::ensure_composer(&cdir).await?;
    let (_, php) = php_cli(&cfg, want)
        .ok_or_else(|| "no PHP is installed yet: add a PHP version first".to_string())?;
    let mut c = Command::new(php);
    c.arg(&phar)
        .args(["self-update", "--no-interaction", "--no-ansi"])
        .env("COMPOSER_HOME", &chome)
        .env("COMPOSER_ALLOW_SUPERUSER", "1")
        .env("COMPOSER_NO_INTERACTION", "1")
        .current_dir(&cdir);
    let out = tokio::time::timeout(Duration::from_secs(180), appinstall::quiet(c).output())
        .await
        .map_err(|_| rustamp_core::diag::diag("The Composer update took too long", "it did not finish within 3 minutes", "try again; if it repeats, run `composer update` in the site folder to see the output"))?
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let last: Vec<&str> = text
            .lines()
            .rev()
            .filter(|l| !l.trim().is_empty())
            .take(3)
            .collect();
        return Err(format!(
            "Composer could not update: {}",
            last.into_iter().rev().collect::<Vec<_>>().join(" ")
        ));
    }
    Ok(info(d, want).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_line_is_read() {
        assert_eq!(
            parse_version("Composer version 2.8.12 2025-09-19 13:41:59"),
            "2.8.12"
        );
        assert_eq!(parse_version("nothing"), "");
    }
}
