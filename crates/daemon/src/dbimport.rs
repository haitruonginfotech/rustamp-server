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
    phase: &'static str, // starting | creating | importing
    sent: Arc<AtomicU64>,
}

fn job() -> &'static Mutex<Job> {
    static J: OnceLock<Mutex<Job>> = OnceLock::new();
    J.get_or_init(|| Mutex::new(Job { state: "idle", db: String::new(), file: String::new(), bytes: 0, started: None, secs: 0, error: String::new(), phase: "starting", sent: Arc::new(AtomicU64::new(0)) }))
}

pub fn status() -> Value {
    let j = job().lock().unwrap();
    let secs = if j.state == "running" { j.started.map(|s| s.elapsed().as_secs()).unwrap_or(0) } else { j.secs };
    json!({ "state": j.state, "phase": j.phase, "database": j.db, "file": j.file, "bytes": j.bytes, "sent": j.sent.load(Ordering::Relaxed).min(j.bytes), "seconds": secs, "error": j.error })
}

/// Validates the request and starts the background import. `Err` is a user-facing message (HTTP 400/409 by the caller).
pub async fn start(d: &Arc<Daemon>, v: &Value) -> Result<Value, (u16, String)> {
    let db = v["database"].as_str().unwrap_or("").trim().to_string();
    dbman::valid_db_name(&db).map_err(|e| (400, e))?;
    let file = PathBuf::from(v["file"].as_str().unwrap_or("").trim());
    let ok_ext = file.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("sql"));
    if !ok_ext || !file.is_file() {
        return Err((400, "choose an existing .sql file".into()));
    }
    let create = v["create"].as_bool().unwrap_or(false);
    {
        let mut j = job().lock().unwrap();
        if j.state == "running" {
            return Err((409, format!("an import into {} is still running", j.db)));
        }
        let bytes = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        *j = Job { state: "running", db: db.clone(), file: file.display().to_string(), bytes, started: Some(Instant::now()), secs: 0, error: String::new(), phase: "starting", sent: Arc::new(AtomicU64::new(0)) };
    }
    let sent = job().lock().unwrap().sent.clone();
    let d = d.clone();
    tokio::spawn(async move {
        let started = Instant::now();
        let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        logs::info("database", "", &format!("import of {} ({size} bytes) into {db} started", file.display()));
        let res = run(&d, &db, &file, create, sent).await;
        let secs = started.elapsed().as_secs();
        let mut j = job().lock().unwrap();
        j.secs = secs;
        match res {
            Ok(()) => {
                j.state = "done";
                logs::info("database", "", &format!("import into {db} finished in {secs} s"));
            }
            Err(e) => {
                logs::error("database", "", &format!("import into {db} failed after {secs} s: {e}"));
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

async fn run(d: &Arc<Daemon>, db: &str, file: &std::path::Path, create: bool, sent: Arc<AtomicU64>) -> Result<(), String> {
    if d.db.lock().await.is_none() {
        crate::autostart_db(d).await;
    }
    let g = d.db.lock().await;
    let r = g.as_ref().ok_or("the database server is not running: start it on the Databases page (or install MySQL/MariaDB on the Server page)")?;
    let exists = r.databases().await.unwrap_or_default().iter().any(|n| n == db);
    if !exists {
        if !create {
            return Err(format!("no database named {db}"));
        }
        dbman::valid_name(db)?;
        phase("creating");
        r.create_database(db, None).await?;
        logs::info("database", "", &format!("created database {db} for the import"));
    }
    phase("importing");
    r.import_file_with(db, file, Some(sent)).await
}

/// Forget a finished result (the page shows it once, then clears it).
pub fn clear() {
    let mut j = job().lock().unwrap();
    if j.state != "running" {
        j.state = "idle";
        j.error.clear();
    }
}
