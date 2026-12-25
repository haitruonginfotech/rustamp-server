//! Import a `.sql` file into the local database from the app. One job at a time, run in the background so the window
//! stays usable; the page polls `GET /api/db/import`. The `mysql`/`mariadb` client reads the file itself, so there is no
//! upload size and no PHP time limit involved.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use rustamp_core::logs;
use serde_json::{Value, json};

use crate::{Daemon, dbman};

struct Job {
    state: &'static str, // idle | running | done | error
    db: String,
    file: String,
    bytes: u64,
    started: Option<Instant>,
    secs: u64,
    error: String,
    phase: &'static str, // starting | converting | creating | backing_up | clearing | importing | restoring
    backup: String,
    sent: Arc<AtomicU64>,
}

fn job() -> &'static Mutex<Job> {
    static J: OnceLock<Mutex<Job>> = OnceLock::new();
    J.get_or_init(|| {
        Mutex::new(Job {
            state: "idle",
            db: String::new(),
            file: String::new(),
            bytes: 0,
            started: None,
            secs: 0,
            error: String::new(),
            phase: "starting",
            backup: String::new(),
            sent: Arc::new(AtomicU64::new(0)),
        })
    })
}

pub fn status() -> Value {
    let j = job().lock().unwrap();
    let secs = if j.state == "running" {
        j.started.map(|s| s.elapsed().as_secs()).unwrap_or(0)
    } else {
        j.secs
    };
    json!({ "state": j.state, "phase": j.phase, "database": j.db, "file": j.file, "bytes": j.bytes, "sent": j.sent.load(Ordering::Relaxed).min(j.bytes), "seconds": secs, "error": j.error, "backup": j.backup })
}

/// Validates the request and starts the background import. `Err` is a user-facing message (HTTP 400/409 by the caller).
pub async fn start(d: &Arc<Daemon>, v: &Value) -> Result<Value, (u16, String)> {
    let db = v["database"].as_str().unwrap_or("").trim().to_string();
    dbman::valid_db_name(&db).map_err(|e| (400, e))?;
    let file = PathBuf::from(v["file"].as_str().unwrap_or("").trim());
    let ok_ext = file
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("sql"));
    if !ok_ext || !file.is_file() {
        return Err((400, "choose an existing .sql file".into()));
    }
    let create = v["create"].as_bool().unwrap_or(false);
    // replace: empty the database first, so the result is exactly what the file holds. backup: dump it before that.
    let replace = v["replace"].as_bool().unwrap_or(false);
    let backup = v["backup"].as_bool().unwrap_or(true);
    {
        let mut j = job().lock().unwrap();
        if j.state == "running" {
            return Err((409, format!("an import into {} is still running", j.db)));
        }
        let bytes = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        *j = Job {
            state: "running",
            db: db.clone(),
            file: file.display().to_string(),
            bytes,
            started: Some(Instant::now()),
            secs: 0,
            error: String::new(),
            phase: "starting",
            backup: String::new(),
            sent: Arc::new(AtomicU64::new(0)),
        };
    }
    let sent = job().lock().unwrap().sent.clone();
    let d = d.clone();
    tokio::spawn(async move {
        let started = Instant::now();
        let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        logs::info(
            "database",
            "",
            &format!(
                "import of {} ({size} bytes) into {db} started",
                file.display()
            ),
        );
        let res = run(&d, &db, &file, create, replace, backup, sent).await;
        let secs = started.elapsed().as_secs();
        let mut j = job().lock().unwrap();
        j.secs = secs;
        match res {
            Ok(()) => {
                j.state = "done";
                logs::info(
                    "database",
                    "",
                    &format!("import into {db} finished in {secs} s"),
                );
            }
            Err(e) => {
                logs::error(
                    "database",
                    "",
                    &format!("import into {db} failed after {secs} s: {e}"),
                );
                j.state = "error";
                j.error = e;
            }
        }
    });
    Ok(json!({ "ok": true }))
}

fn phase(p: &'static str) {
    job().lock().unwrap().phase = p;
}

/// `Some(big_endian)` when the file starts with a UTF-16 byte order mark. PowerShell's `>` writes dumps this way and
/// the MySQL client cannot read them.
fn utf16_bom(file: &std::path::Path) -> Option<bool> {
    use std::io::Read;
    let mut b = [0u8; 2];
    std::fs::File::open(file).ok()?.read_exact(&mut b).ok()?;
    match b {
        [0xFF, 0xFE] => Some(false),
        [0xFE, 0xFF] => Some(true),
        _ => None,
    }
}

/// Streams a UTF-16 file into a UTF-8 one (the byte order mark is dropped).
pub fn utf16_to_utf8(
    src: &std::path::Path,
    dst: &std::path::Path,
    big_endian: bool,
) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut r = std::fs::File::open(src)?;
    let mut w = std::io::BufWriter::new(std::fs::File::create(dst)?);
    let mut buf = vec![0u8; 1 << 20];
    let (mut odd, mut hi): (Option<u8>, Option<u16>) = (None, None);
    let mut first = true;
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let mut bytes: Vec<u8> = Vec::with_capacity(n + 1);
        bytes.extend(odd.take());
        bytes.extend_from_slice(&buf[..n]);
        if bytes.len() % 2 == 1 {
            odd = bytes.pop();
        }
        let mut units: Vec<u16> = Vec::with_capacity(bytes.len() / 2 + 1);
        units.extend(hi.take());
        units.extend(bytes.chunks_exact(2).map(|c| {
            if big_endian {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                u16::from_le_bytes([c[0], c[1]])
            }
        }));
        if first {
            first = false;
            if units.first() == Some(&0xFEFF) {
                units.remove(0);
            }
        }
        if units.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
            hi = units.pop();
        }
        let text: String = char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect();
        w.write_all(text.as_bytes())?;
    }
    w.flush()
}

async fn run(
    d: &Arc<Daemon>,
    db: &str,
    file: &std::path::Path,
    create: bool,
    replace: bool,
    backup: bool,
    sent: Arc<AtomicU64>,
) -> Result<(), String> {
    let Some(be) = utf16_bom(file) else {
        return import_into(d, db, file, create, replace, backup, sent).await;
    };
    phase("converting");
    logs::info(
        "database",
        "",
        &format!(
            "{} is UTF-16 (PowerShell redirect); converting to UTF-8 first",
            file.display()
        ),
    );
    let tmp = std::env::temp_dir().join(format!(
        "rustamp-import-{}-{}.sql",
        std::process::id(),
        db.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
    ));
    let (src, dst) = (file.to_path_buf(), tmp.clone());
    tokio::task::spawn_blocking(move || utf16_to_utf8(&src, &dst, be))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("could not convert the UTF-16 file: {e}"))?;
    job().lock().unwrap().bytes = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
    let res = import_into(d, db, &tmp, create, replace, backup, sent).await;
    let _ = std::fs::remove_file(&tmp);
    res
}

async fn import_into(
    d: &Arc<Daemon>,
    db: &str,
    file: &std::path::Path,
    create: bool,
    replace: bool,
    backup: bool,
    sent: Arc<AtomicU64>,
) -> Result<(), String> {
    if d.db.lock().await.is_none() {
        crate::autostart_db(d).await;
    }
    let root = d.config().await.root();
    let g = d.db.lock().await;
    let r = g.as_ref().ok_or("the database server is not running: start it on the Databases page (or install MySQL/MariaDB on the Server page)")?;
    let details = r.database_details().await.unwrap_or_default();
    let cur = details.iter().find(|x| x["name"] == db);
    let mut saved: Option<PathBuf> = None;
    let mut link_client = None;
    if cur.is_none() {
        if !create {
            return Err(format!("no database named {db}"));
        }
        dbman::valid_name(db)?;
        phase("creating");
        r.create_database(db, None).await?;
        logs::info(
            "database",
            "",
            &format!("created database {db} for the import"),
        );
    } else if replace && cur.and_then(|x| x["tables"].as_u64()).unwrap_or(0) > 0 {
        let collation = cur
            .and_then(|x| x["collation"].as_str())
            .unwrap_or("utf8mb4_unicode_ci")
            .to_string();
        let client = r
            .client
            .clone()
            .ok_or("no mysql/mariadb client program found")?;
        let link = dbman::Link {
            host: "127.0.0.1".into(),
            port: r.port,
            user: r.user.clone(),
            pass: r.pass.clone(),
            tls: None,
        };
        if backup {
            let dump = dbman::dump_exe(&client).ok_or("no mysqldump/mariadb-dump program found next to the client: untick the backup option or install one")?;
            phase("backing_up");
            let stem: String = db
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let dir = root.join("backups").join("imports");
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            let out = dir.join(format!(
                "{stem}-{}-before-import.sql",
                crate::sqlbackup::stamp()
            ));
            let bytes = dbman::run_dump(&dump, &link, db, &out).await.map_err(|e| {
                format!("could not back up {db} before replacing it, nothing was changed: {e}")
            })?;
            if !dbman::dump_is_complete(&out) {
                return Err(format!(
                    "the backup of {db} looks incomplete, nothing was changed"
                ));
            }
            logs::info(
                "database",
                "",
                &format!(
                    "backup of {db} before the import saved: {} ({bytes} bytes)",
                    out.display()
                ),
            );
            job().lock().unwrap().backup = out.display().to_string();
            saved = Some(out);
        }
        phase("clearing");
        logs::info(
            "database",
            "",
            &format!("replacing {db}: dropping its old tables before the import"),
        );
        r.drop_database(db).await?;
        r.create_database(db, Some(&collation)).await?;
        link_client = Some((client, link));
    }
    phase("importing");
    let res = r.import_file_with(db, file, Some(sent)).await;
    match (res, saved, link_client) {
        (Err(e), Some(bk), Some((client, link))) => {
            // The old data is already gone: put it back so a bad file does not leave an empty database.
            phase("restoring");
            logs::error(
                "database",
                "",
                &format!("import into {db} failed ({e}); restoring {}", bk.display()),
            );
            let back = async {
                r.drop_database(db).await?;
                let c = details
                    .iter()
                    .find(|x| x["name"] == db)
                    .and_then(|x| x["collation"].as_str())
                    .unwrap_or("utf8mb4_unicode_ci")
                    .to_string();
                r.create_database(db, Some(&c)).await?;
                dbman::run_import(&client, &link, db, &bk).await
            }
            .await;
            match back {
                Ok(()) => Err(format!(
                    "{e}. The previous data of {db} was put back; nothing changed."
                )),
                Err(e2) => Err(format!(
                    "{e}. Putting the old data back also failed ({e2}); it is saved in {}",
                    bk.display()
                )),
            }
        }
        (res, _, _) => res,
    }
}

/// Forget a finished result (the page shows it once, then clears it).
pub fn clear() {
    let mut j = job().lock().unwrap();
    if j.state != "running" {
        j.state = "idle";
        j.error.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_dumps_are_converted() {
        let dir = std::env::temp_dir().join(format!("rustamp-u16-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text =
            "-- dump\nCREATE TABLE t (n varchar(9));\nINSERT INTO t VALUES ('Tiếng Việt 😀');\n"
                .repeat(40000);
        for be in [false, true] {
            let mut raw: Vec<u8> = if be {
                vec![0xFE, 0xFF]
            } else {
                vec![0xFF, 0xFE]
            };
            for u in text.encode_utf16() {
                raw.extend(if be { u.to_be_bytes() } else { u.to_le_bytes() });
            }
            let (a, b) = (dir.join("a.sql"), dir.join("b.sql"));
            std::fs::write(&a, &raw).unwrap();
            assert_eq!(utf16_bom(&a), Some(be));
            utf16_to_utf8(&a, &b, be).unwrap();
            assert_eq!(std::fs::read_to_string(&b).unwrap(), text, "be={be}");
        }
        std::fs::write(dir.join("c.sql"), "-- plain").unwrap();
        assert_eq!(utf16_bom(&dir.join("c.sql")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
