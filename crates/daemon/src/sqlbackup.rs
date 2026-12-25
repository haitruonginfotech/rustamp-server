//! Per-site database backups: plain `.sql` dumps in `<project>/backup/sql/<database>-YYYYMMDDhhmmss.sql`.
//! Restoring first saves the current state as a `-before-restore` dump, so a wrong restore can be undone.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

pub const SUBDIR: [&str; 2] = ["backup", "sql"];

pub fn dir_of(project: &Path) -> PathBuf {
    SUBDIR.iter().fold(project.to_path_buf(), |p, s| p.join(s))
}

/// Local time as "YYYYMMDDhhmmss" (UTC where the local clock cannot be read).
pub fn stamp() -> String {
    let (y, mo, d, h, mi, s) = local_parts();
    format!("{y:04}{mo:02}{d:02}{h:02}{mi:02}{s:02}")
}

#[cfg(windows)]
pub(crate) fn local_parts() -> (u32, u32, u32, u32, u32, u32) {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        dow: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        ms: u16,
    }
    unsafe extern "system" {
        fn GetLocalTime(t: *mut SystemTime);
    }
    let mut t = SystemTime::default();
    // SAFETY: GetLocalTime only fills the struct we pass.
    unsafe { GetLocalTime(&mut t) };
    (
        t.year as u32,
        t.month as u32,
        t.day as u32,
        t.hour as u32,
        t.minute as u32,
        t.second as u32,
    )
}

#[cfg(not(windows))]
pub(crate) fn local_parts() -> (u32, u32, u32, u32, u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    civil(secs)
}

/// Seconds since 1970 as UTC calendar parts (days-from-civil algorithm).
pub fn civil(secs: u64) -> (u32, u32, u32, u32, u32, u32) {
    let (days, rem) = ((secs / 86400) as i64, secs % 86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as u32;
    (
        y,
        m,
        d,
        (rem / 3600) as u32,
        (rem % 3600 / 60) as u32,
        (rem % 60) as u32,
    )
}

/// A file name that is safe to take from the UI: a plain `.sql` name, no folders.
pub fn valid_file(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 160
        && name.ends_with(".sql")
        && !name.contains(['/', '\\', ':'])
        && !name.starts_with('.')
        && !name.contains("..")
}

/// Creates the folder and a `.gitignore` so dumps (customer data) are not committed by accident.
pub fn ensure_dir(project: &Path) -> Result<PathBuf, String> {
    let dir = dir_of(project);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let ignore = project.join(SUBDIR[0]).join(".gitignore");
    if !ignore.exists() {
        let _ = std::fs::write(
            &ignore,
            "# Database dumps hold real data: keep them out of git.\n*\n!.gitignore\n",
        );
    }
    Ok(dir)
}

pub fn list(project: &Path) -> Vec<Value> {
    let mut v: Vec<(u64, Value)> = std::fs::read_dir(dir_of(project))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            if !valid_file(&name) {
                return None;
            }
            let ms = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            Some((ms, json!({ "name": name, "size": m.len(), "mtime": ms })))
        })
        .collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.0));
    v.into_iter().map(|x| x.1).collect()
}

pub fn file_path(project: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_file(name) {
        return Err("invalid backup file name".into());
    }
    let p = dir_of(project).join(name);
    if p.is_file() {
        Ok(p)
    } else {
        Err(format!("{name} does not exist"))
    }
}

pub fn remove(project: &Path, name: &str) -> Result<(), String> {
    std::fs::remove_file(file_path(project, name)?).map_err(|e| e.to_string())
}

// ---------- handlers (called from the API with the site's project folder and database) ----------

type Reply = Result<Value, (hyper::StatusCode, String)>;

fn fail(code: hyper::StatusCode, m: impl ToString) -> (hyper::StatusCode, String) {
    (code, m.to_string())
}

/// Programs and the sign-in of the running database server, copied out so the lock is not held during a long dump.
async fn tools(
    d: &std::sync::Arc<crate::Daemon>,
) -> Result<(PathBuf, PathBuf, crate::dbman::Link), (hyper::StatusCode, String)> {
    let g = d.db.lock().await;
    let r = g.as_ref().ok_or_else(|| {
        fail(
            hyper::StatusCode::CONFLICT,
            "the database server is not running: start it on the Databases page",
        )
    })?;
    let client = r.client.clone().ok_or_else(|| {
        fail(
            hyper::StatusCode::CONFLICT,
            "no mysql/mariadb client program found",
        )
    })?;
    let dump = crate::dbman::dump_exe(&client).ok_or_else(|| {
        fail(
            hyper::StatusCode::CONFLICT,
            "no mysqldump/mariadb-dump program found next to the client",
        )
    })?;
    Ok((
        dump,
        client,
        crate::dbman::Link {
            host: "127.0.0.1".into(),
            port: r.port,
            user: r.user.clone(),
            pass: r.pass.clone(),
            tls: None,
        },
    ))
}

fn file_stem(db: &str) -> String {
    db.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub async fn info(d: &std::sync::Arc<crate::Daemon>, project: &Path, db: Option<&str>) -> Value {
    let running = d.db.lock().await.is_some();
    let (mirror, enabled) = settings(project);
    json!({ "dir": dir_of(project), "database": db, "files": list(project), "db_running": running, "mirror": mirror, "mirror_enabled": enabled })
}

// ---- optional second copy in a folder the user picks (Google Drive for Desktop, OneDrive, Dropbox, a NAS...) ----
fn settings_file(project: &Path) -> PathBuf {
    project.join("backup").join("settings.json")
}

pub fn settings(project: &Path) -> (String, bool) {
    let v: Value = std::fs::read_to_string(settings_file(project))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    (
        v["mirror"].as_str().unwrap_or("").to_string(),
        v["enabled"].as_bool().unwrap_or(false),
    )
}

/// Saves the mirror folder. The folder has to exist already (so a typo is not silently created) and must not be the backup folder itself.
pub fn save_settings(project: &Path, mirror: &str, enabled: bool) -> Reply {
    let mirror = mirror.trim();
    if !mirror.is_empty() {
        let m = Path::new(mirror);
        if !m.is_absolute() {
            return Err(fail(
                hyper::StatusCode::BAD_REQUEST,
                "the folder must be an absolute path, for example G:\\My Drive\\rustamp-backup",
            ));
        }
        if !m.is_dir() {
            return Err(fail(
                hyper::StatusCode::BAD_REQUEST,
                format!("{mirror} is not an existing folder"),
            ));
        }
        let own = dir_of(project);
        let (a, b) = (
            m.canonicalize().unwrap_or(m.to_path_buf()),
            own.canonicalize().unwrap_or(own),
        );
        if a.starts_with(&b) {
            return Err(fail(
                hyper::StatusCode::BAD_REQUEST,
                "pick a folder other than the backup folder itself",
            ));
        }
    }
    let enabled = enabled && !mirror.is_empty();
    ensure_dir(project).map_err(|e| fail(hyper::StatusCode::INTERNAL_SERVER_ERROR, e))?;
    std::fs::write(
        settings_file(project),
        serde_json::to_string_pretty(&json!({ "mirror": mirror, "enabled": enabled }))
            .unwrap_or_default(),
    )
    .map_err(|e| fail(hyper::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(json!({ "mirror": mirror, "mirror_enabled": enabled }))
}

/// Copies one backup file to `<mirror>/<domain>/`, through a `.part` file so a sync client never uploads half of it.
fn mirror_copy(project: &Path, domain: &str, name: &str) -> Result<PathBuf, String> {
    let (mirror, _) = settings(project);
    if mirror.is_empty() {
        return Err("no mirror folder set".into());
    }
    let to = Path::new(&mirror).join(file_stem(domain));
    std::fs::create_dir_all(&to).map_err(|e| format!("cannot use {}: {e}", to.display()))?;
    let src = file_path(project, name)?;
    let part = to.join(format!("{name}.part"));
    std::fs::copy(&src, &part).map_err(|e| format!("copy to {} failed: {e}", to.display()))?;
    let dst = to.join(name);
    std::fs::rename(&part, &dst).map_err(|e| format!("copy to {} failed: {e}", to.display()))?;
    Ok(dst)
}

fn mirror_result(project: &Path, domain: &str, name: &str) -> Value {
    match mirror_copy(project, domain, name) {
        Ok(p) => {
            rustamp_core::logs::info(
                "database",
                domain,
                &format!("backup {name} copied to {}", p.display()),
            );
            json!({ "ok": true, "path": p })
        }
        Err(e) => {
            rustamp_core::logs::error(
                "database",
                domain,
                &format!("mirror copy of {name} failed: {e}"),
            );
            json!({ "ok": false, "error": e })
        }
    }
}

/// Copies every backup that is not in the mirror folder yet.
pub fn sync(domain: &str, project: &Path) -> Reply {
    let (mirror, _) = settings(project);
    if mirror.is_empty() {
        return Err(fail(
            hyper::StatusCode::BAD_REQUEST,
            "set a mirror folder first",
        ));
    }
    let to = Path::new(&mirror).join(file_stem(domain));
    let (mut copied, mut failed) = (0u32, Vec::<String>::new());
    for f in list(project) {
        let name = f["name"].as_str().unwrap_or("");
        if name.contains("-before-restore") || to.join(name).is_file() {
            continue;
        }
        match mirror_copy(project, domain, name) {
            Ok(_) => copied += 1,
            Err(e) => failed.push(e),
        }
    }
    if let Some(e) = failed.first() {
        return Err(fail(
            hyper::StatusCode::BAD_GATEWAY,
            format!("{} file(s) not copied: {e}", failed.len()),
        ));
    }
    Ok(json!({ "copied": copied }))
}

pub async fn create(
    d: &std::sync::Arc<crate::Daemon>,
    domain: &str,
    project: &Path,
    db: Option<&str>,
    suffix: &str,
) -> Reply {
    let db = db.ok_or_else(|| {
        fail(
            hyper::StatusCode::BAD_REQUEST,
            "this site has no database to back up",
        )
    })?;
    crate::dbman::valid_db_name(db).map_err(|e| fail(hyper::StatusCode::BAD_REQUEST, e))?;
    let (dump, _, link) = tools(d).await?;
    let dir = ensure_dir(project).map_err(|e| fail(hyper::StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let name = format!("{}-{}{suffix}.sql", file_stem(db), stamp());
    let file = dir.join(&name);
    match crate::dbman::run_dump(&dump, &link, db, &file).await {
        Ok(bytes) => {
            rustamp_core::logs::info(
                "database",
                domain,
                &format!("backup of {db} saved: {name} ({bytes} bytes)"),
            );
            let (_, on) = settings(project);
            let mirror = if on && suffix.is_empty() {
                mirror_result(project, domain, &name)
            } else {
                Value::Null
            };
            Ok(json!({ "name": name, "size": bytes, "path": file, "mirror": mirror }))
        }
        Err(e) => {
            rustamp_core::logs::error("database", domain, &format!("backup of {db} failed: {e}"));
            Err(fail(
                hyper::StatusCode::BAD_GATEWAY,
                format!("backup of {db} failed: {e}"),
            ))
        }
    }
}

/// Loads a backup into the site's database. The current state is dumped first (`-before-restore`), and the restore stops if that fails.
pub async fn restore(
    d: &std::sync::Arc<crate::Daemon>,
    domain: &str,
    project: &Path,
    db: Option<&str>,
    name: &str,
) -> Reply {
    let db = db.ok_or_else(|| fail(hyper::StatusCode::BAD_REQUEST, "this site has no database"))?;
    let file = file_path(project, name).map_err(|e| fail(hyper::StatusCode::NOT_FOUND, e))?;
    if !crate::dbman::dump_is_complete(&file) {
        return Err(fail(
            hyper::StatusCode::UNPROCESSABLE_ENTITY,
            format!("{name} looks incomplete (no closing line of the dump); it was not loaded"),
        ));
    }
    let (_, client, link) = tools(d).await?;
    let safety = create(d, domain, project, Some(db), "-before-restore").await?;
    crate::dbman::run_import(&client, &link, db, &file)
        .await
        .map_err(|e| {
            rustamp_core::logs::error(
                "database",
                domain,
                &format!("restore of {name} into {db} failed: {e}"),
            );
            fail(
                hyper::StatusCode::BAD_GATEWAY,
                format!(
                    "restore failed: {e}. The state before it is saved as {}",
                    safety["name"].as_str().unwrap_or("?")
                ),
            )
        })?;
    rustamp_core::logs::info("database", domain, &format!("restored {name} into {db}"));
    Ok(json!({ "restored": name, "database": db, "safety": safety["name"] }))
}

pub fn delete(domain: &str, project: &Path, name: &str) -> Reply {
    remove(project, name).map_err(|e| fail(hyper::StatusCode::NOT_FOUND, e))?;
    rustamp_core::logs::info("database", domain, &format!("backup {name} deleted"));
    Ok(json!({ "deleted": name }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stamps_and_listing() {
        assert!(valid_file("shop-20261210153000.sql"));
        for bad in [
            "",
            "a.txt",
            "../x.sql",
            "a/b.sql",
            "a\\b.sql",
            "C:x.sql",
            ".hidden.sql",
            "a..b.sql",
        ] {
            assert!(!valid_file(bad), "{bad}");
        }
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(1_796_888_092), (2026, 12, 10, 7, 34, 52));
        assert_eq!(stamp().len(), 14);
        let dir = std::env::temp_dir().join(format!("rustamp-bk-{}", std::process::id()));
        let d = ensure_dir(&dir).unwrap();
        assert!(d.ends_with("backup/sql") || d.ends_with("backup\\sql"));
        assert!(dir.join("backup").join(".gitignore").is_file());
        std::fs::write(d.join("a-20260101000000.sql"), "x").unwrap();
        std::fs::write(d.join("note.txt"), "x").unwrap();
        let l = list(&dir);
        assert_eq!(l.len(), 1);
        assert!(file_path(&dir, "../a.sql").is_err());
        let m = std::env::temp_dir().join(format!("rustamp-mir-{}", std::process::id()));
        std::fs::create_dir_all(&m).unwrap();
        assert!(save_settings(&dir, "relative/x", true).is_err());
        assert!(save_settings(&dir, m.join("nope").to_str().unwrap(), true).is_err());
        assert!(save_settings(&dir, d.to_str().unwrap(), true).is_err());
        assert_eq!(
            save_settings(&dir, m.to_str().unwrap(), true).unwrap()["mirror_enabled"],
            true
        );
        assert_eq!(settings(&dir), (m.to_string_lossy().to_string(), true));
        assert_eq!(sync("a.test", &dir).unwrap()["copied"], 1);
        assert_eq!(sync("a.test", &dir).unwrap()["copied"], 0);
        assert!(
            m.join("a_test").join("a-20260101000000.sql").is_file()
                && !m.join("a_test").join("a-20260101000000.sql.part").exists()
        );
        assert_eq!(
            save_settings(&dir, "", true).unwrap()["mirror_enabled"],
            false
        );
        let _ = std::fs::remove_dir_all(&m);
        remove(&dir, "a-20260101000000.sql").unwrap();
        assert!(list(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
