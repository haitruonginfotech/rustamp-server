//! phpMyAdmin, Adminer and AdminNeo in `<root>/apps`: install, check for a newer version on the official sites,
//! update, and roll back. Before anything is replaced the current files are moved to `<root>/apps/.versions/<tool>/<version>`,
//! so a rollback is a rename, not a download.

use std::path::{Path, PathBuf};

use crate::{
    dbtools::{self, Tool},
    phpman::{self, Job, Jobs},
    wpman,
};

pub const KINDS: [&str; 3] = ["phpmyadmin", "adminer", "adminneo"];
const KEEP: usize = 5;

pub fn job_id(name: &str) -> String {
    format!("tool:{name}")
}

pub fn label(kind: &str) -> &'static str {
    match kind {
        "phpmyadmin" => "phpMyAdmin",
        "adminer" => "Adminer",
        "adminneo" => "AdminNeo",
        _ => "tool",
    }
}

pub fn home(kind: &str) -> &'static str {
    match kind {
        "phpmyadmin" => "https://www.phpmyadmin.net/",
        "adminer" => "https://www.adminer.org/",
        "adminneo" => "https://www.adminneo.org/",
        _ => "",
    }
}

/// Registers the job; false when one is already running for this tool.
pub fn begin(jobs: &Jobs, name: &str, kind: &str) -> bool {
    let id = job_id(name);
    let mut g = jobs.lock().unwrap();
    if matches!(g.get(&id), Some(j) if !matches!(j.state, "done" | "error")) {
        return false;
    }
    g.insert(
        id.clone(),
        Job {
            id,
            version: label(kind).into(),
            state: "downloading",
            received: 0,
            total: 0,
            error: None,
        },
    );
    true
}

pub fn finish(jobs: &Jobs, name: &str, r: Result<(), String>) {
    phpman::set(jobs, &job_id(name), |j| match r {
        Ok(()) => j.state = "done",
        Err(e) => {
            j.state = "error";
            j.error = Some(e);
        }
    });
}

pub fn version_ok(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 12
        && v.split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && v.contains('.')
}

pub fn older(a: &str, b: &str) -> bool {
    phpman::version_key(a) < phpman::version_key(b)
}

/// First `<prefix>X.Y.Z.php` in the text, e.g. `adminer-6.3.2.php` → 6.3.2.
fn find_version(text: &str, prefix: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = text[from..].find(prefix) {
        let s = from + i + prefix.len();
        let v: String = text[s..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let v = v.trim_end_matches('.').to_string();
        if version_ok(&v) && text[s + v.len()..].starts_with(".php") {
            return Some(v);
        }
        from = s;
    }
    None
}

async fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let out = phpman::curl()
        .args(["-fsSL", "--max-time", "30", url])
        .output()
        .await
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if !out.status.success() {
        let host = url.split('/').nth(2).unwrap_or(url);
        return Err(format!("cannot reach {host}"));
    }
    Ok(out.stdout)
}

/// Newest version, read from the tool's own site.
pub async fn latest(kind: &str) -> Result<String, String> {
    match kind {
        "phpmyadmin" => {
            let b = fetch("https://www.phpmyadmin.net/home_page/version.json").await?;
            let v: serde_json::Value = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
            let ver = v["version"].as_str().unwrap_or("").to_string();
            if version_ok(&ver) {
                Ok(ver)
            } else {
                Err("unexpected answer from phpmyadmin.net".into())
            }
        }
        "adminer" => find_version(
            &String::from_utf8_lossy(&fetch("https://www.adminer.org/en/").await?),
            "adminer-",
        )
        .ok_or_else(|| "adminer.org did not name a version".to_string()),
        "adminneo" => find_version(
            &String::from_utf8_lossy(&fetch("https://www.adminneo.org/download-url").await?),
            "adminneo-",
        )
        .ok_or_else(|| "adminneo.org did not name a version".to_string()),
        _ => Err("unknown tool".into()),
    }
}

// ------------------------------------------------------------------ snapshots

fn versions_dir(root: &Path, name: &str) -> PathBuf {
    root.join("apps").join(".versions").join(name)
}

/// Saved older versions, newest first.
pub fn snapshots(root: &Path, name: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(versions_dir(root, name)) else {
        return vec![];
    };
    let mut v: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort_by(|a, b| {
        phpman::version_key(b)
            .cmp(&phpman::version_key(a))
            .then(b.cmp(a))
    });
    v
}

fn snap_name_ok(n: &str) -> bool {
    phpman::valid_id(n)
}

/// Moves what is in `dest` to `.versions/<name>/<ver>` and keeps only the newest few.
fn save_current(root: &Path, name: &str, dest: &Path, ver: &str) -> Result<(), String> {
    let vd = versions_dir(root, name);
    let mut target = vd.join(ver);
    let mut n = 2;
    while target.exists() {
        target = vd.join(format!("{ver}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    wpman::move_all(dest, &target).map_err(|e| format!("cannot save the current version: {e}"))?;
    for old in snapshots(root, name).into_iter().skip(KEEP) {
        let _ = std::fs::remove_dir_all(vd.join(old));
    }
    Ok(())
}

fn current(root: &Path, name: &str) -> Option<Tool> {
    dbtools::scan(root).into_iter().find(|t| t.name == name)
}

fn is_empty_dir(d: &Path) -> bool {
    !d.is_dir()
        || std::fs::read_dir(d)
            .map(|mut i| i.next().is_none())
            .unwrap_or(true)
}

pub struct Account<'a> {
    pub port: u16,
    pub user: &'a str,
    pub pass: &'a str,
}

fn finish_place(root: &Path, name: &str, acc: &Account) {
    if let Some(t) = current(root, name) {
        dbtools::prepare(&t, acc.port, acc.user, acc.pass);
    }
}

// ------------------------------------------------------------------ install / update

/// Installs `kind` into `apps/<kind>` (or updates it in place, keeping the old version for rollback).
/// `version` None = the newest one.
pub async fn install(
    jobs: &Jobs,
    root: &Path,
    kind: &str,
    version: Option<&str>,
    acc: &Account<'_>,
) -> Result<String, String> {
    if !KINDS.contains(&kind) {
        return Err("unknown tool".into());
    }
    let ver = match version {
        Some(v) if version_ok(v) => v.to_string(),
        Some(_) => return Err("unusable version".into()),
        None => latest(kind).await?,
    };
    let apps = root.join("apps");
    let dl = apps.join(".downloads");
    std::fs::create_dir_all(&dl).map_err(|e| e.to_string())?;
    let name = kind.to_string();
    let dest = apps.join(&name);
    let old = current(root, &name);
    if old.is_none() && !is_empty_dir(&dest) {
        return Err(format!(
            "{} already has files that RUSTAMP does not recognise as {}; empty or delete that folder first",
            dest.display(),
            label(kind)
        ));
    }
    if let Some(t) = &old
        && dbtools::version_of(t).as_deref() == Some(ver.as_str())
    {
        return Ok(ver);
    }
    let id = job_id(&name);
    phpman::set(jobs, &id, |j| j.version = format!("{} {ver}", label(kind)));

    // 1. download and check
    enum Payload {
        Dir(PathBuf),
        File(PathBuf, &'static str),
    }
    let stage = dl.join(format!("{kind}-stage"));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    let payload = if kind == "phpmyadmin" {
        let zname = format!("phpMyAdmin-{ver}-all-languages");
        let url = format!("https://files.phpmyadmin.net/phpMyAdmin/{ver}/{zname}.zip");
        let zip = dl.join(format!("{zname}.zip"));
        let ok = phpman::curl()
            .args(["-fsSL", "--max-time", "900", "-o"])
            .arg(&zip)
            .arg(&url)
            .status()
            .await
            .map_err(|e| format!("cannot run curl: {e}"))?;
        if !ok.success() {
            return Err(format!(
                "download of phpMyAdmin {ver} from files.phpmyadmin.net failed"
            ));
        }
        phpman::set(jobs, &id, |j| j.state = "verifying");
        let want = phpman::curl()
            .args(["-fsSL", "--max-time", "30", &format!("{url}.sha256")])
            .output()
            .await
            .map_err(|e| e.to_string())?;
        let want = String::from_utf8_lossy(&want.stdout)
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let z2 = zip.clone();
        let got = tokio::task::spawn_blocking(move || phpman::sha256_file(&z2))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        if want.len() != 64 || got != want {
            let _ = std::fs::remove_file(&zip);
            return Err("the phpMyAdmin download does not match its published SHA-256".into());
        }
        phpman::set(jobs, &id, |j| j.state = "extracting");
        phpman::extract(&zip, &stage).await?;
        let _ = std::fs::remove_file(&zip);
        let src = stage.join(&zname);
        if !src.join("index.php").is_file() || !src.join("libraries").is_dir() {
            return Err("unexpected phpMyAdmin archive layout".into());
        }
        Payload::Dir(src)
    } else {
        let (url, file, marker) = if kind == "adminer" {
            (
                format!("https://www.adminer.org/static/download/{ver}/adminer-{ver}.php"),
                "adminer.php",
                "Adminer",
            )
        } else {
            (
                format!("https://www.adminneo.org/files/{ver}/__/adminneo-{ver}.php"),
                "adminneo.php",
                "AdminNeo",
            )
        };
        let f = stage.join(file);
        let ok = phpman::curl()
            .args(["-fsSL", "--max-time", "300", "-o"])
            .arg(&f)
            .arg(&url)
            .status()
            .await
            .map_err(|e| format!("cannot run curl: {e}"))?;
        if !ok.success() {
            return Err(format!(
                "download of {} {ver} from {} failed",
                label(kind),
                url.split('/').nth(2).unwrap_or("")
            ));
        }
        phpman::set(jobs, &id, |j| j.state = "verifying");
        // Neither site publishes checksums, so at least make sure it is the PHP file we asked for.
        let head = std::fs::read(&f)
            .map(|b| String::from_utf8_lossy(&b[..b.len().min(1500)]).into_owned())
            .unwrap_or_default();
        let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
        if !head.starts_with("<?php") || !head.contains(marker) || size < 100_000 {
            let _ = std::fs::remove_file(&f);
            return Err(format!("what came back is not {} {ver}", label(kind)));
        }
        Payload::File(f, file)
    };

    // 2. keep the old version, put the new one in
    phpman::set(jobs, &id, |j| j.state = "configuring");
    let mut own_config: Option<String> = None;
    if let Some(t) = &old {
        if kind == "phpmyadmin" {
            own_config = std::fs::read_to_string(t.root.join("config.inc.php"))
                .ok()
                .filter(|c| !c.contains("// Written by RUSTAMP Server."));
        }
        let oldv = dbtools::version_of(t).unwrap_or_else(|| {
            format!(
                "old-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
            )
        });
        save_current(root, &name, &dest, &oldv)?;
    }
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    match payload {
        Payload::Dir(src) => {
            wpman::move_all(&src, &dest).map_err(|e| format!("cannot place the files: {e}"))?;
            std::fs::create_dir_all(dest.join("tmp")).map_err(|e| e.to_string())?;
            if let Some(c) = own_config {
                let _ = std::fs::write(dest.join("config.inc.php"), c);
            }
        }
        Payload::File(f, file) => {
            std::fs::copy(&f, dest.join(file))
                .map_err(|e| format!("cannot place the file: {e}"))?;
        }
    }
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::write(dest.join(".rustamp-version"), &ver).map_err(|e| e.to_string())?;
    finish_place(root, &name, acc);
    Ok(ver)
}

/// Brings back a saved version; the current one is saved in its place, so you can go forward again.
pub fn rollback(root: &Path, name: &str, version: &str, acc: &Account) -> Result<(), String> {
    if !snap_name_ok(version) {
        return Err("unusable version".into());
    }
    let snap = versions_dir(root, name).join(version);
    if !snap.is_dir() {
        return Err(format!("no saved version {version}"));
    }
    let t = current(root, name).ok_or("the tool is not installed")?;
    let dest = root.join("apps").join(name);
    let cur = dbtools::version_of(&t).unwrap_or_else(|| "current".into());
    // `snap` may be named like `cur`; save_current picks a free name.
    save_current(root, name, &dest, &cur)?;
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    wpman::move_all(&snap, &dest).map_err(|e| format!("cannot restore: {e}"))?;
    let _ = std::fs::remove_dir_all(&snap);
    finish_place(root, name, acc);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_found_in_pages() {
        assert_eq!(
            find_version(
                "<a href=\"/static/download/6.3.2/adminer-6.3.2.php\">",
                "adminer-"
            )
            .as_deref(),
            Some("6.3.2")
        );
        assert_eq!(
            find_version("see adminneo-5.9.1.php and adminneo-5.9.0.php", "adminneo-").as_deref(),
            Some("5.9.1")
        );
        assert_eq!(find_version("adminer-latest.php", "adminer-"), None);
        assert!(
            version_ok("5.2.3")
                && !version_ok("5")
                && !version_ok("a.b")
                && !version_ok("1.2.3.4.5.6.7.8.9")
        );
        assert!(older("5.9.1", "5.10.0") && !older("6.3.2", "6.3.2"));
    }

    #[test]
    fn rollback_swaps_versions() {
        let r = std::env::temp_dir().join(format!("tm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        let apps = r.join("apps/adminer");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join("adminer.php"),
            "<?php /* Adminer */ VERSION=\"1.0.0\"",
        )
        .unwrap();
        std::fs::write(apps.join(".rustamp-version"), "1.0.0").unwrap();
        let acc = Account {
            port: 3307,
            user: "root",
            pass: "",
        };
        // pretend 2.0.0 was installed over 1.0.0
        save_current(&r, "adminer", &apps, "1.0.0").unwrap();
        std::fs::write(
            apps.join("adminer.php"),
            "<?php /* Adminer */ VERSION=\"2.0.0\"",
        )
        .unwrap();
        std::fs::write(apps.join(".rustamp-version"), "2.0.0").unwrap();
        assert_eq!(snapshots(&r, "adminer"), vec!["1.0.0"]);
        rollback(&r, "adminer", "1.0.0", &acc).unwrap();
        assert_eq!(
            std::fs::read_to_string(apps.join(".rustamp-version")).unwrap(),
            "1.0.0"
        );
        assert_eq!(snapshots(&r, "adminer"), vec!["2.0.0"]);
        assert!(apps.join(dbtools::WRAPPER).is_file());
        // and forward again
        rollback(&r, "adminer", "2.0.0", &acc).unwrap();
        assert_eq!(
            std::fs::read_to_string(apps.join(".rustamp-version")).unwrap(),
            "2.0.0"
        );
        assert!(rollback(&r, "adminer", "../x", &acc).is_err());
        assert!(rollback(&r, "adminer", "9.9.9", &acc).is_err());
        let _ = std::fs::remove_dir_all(&r);
    }
}
