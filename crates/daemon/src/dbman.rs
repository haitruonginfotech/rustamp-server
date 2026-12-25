//! MySQL / MariaDB server run by RUSTAMP itself (port 3306 by default, 3307 when 3306 is taken, loopback only).
//! Programs live in `<root>/bin/<kind>/<build>`, database files in `<root>/data/<kind>-<series>`.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use rustamp_core::Config;
use tokio::process::{Child, Command};

use crate::stack::{self, Item};

pub struct Running {
    pub child: Child,
    pub engine: String,
    pub port: u16,
    pub data: PathBuf,
    pub client: Option<PathBuf>,
    /// Account used to talk to the server (RUSTAMP's own queries and the clean shutdown).
    pub user: String,
    pub pass: String,
}

pub struct Engine {
    pub kind: &'static str,
    pub item: Item,
}

impl Engine {
    pub fn key(&self) -> String {
        format!("{}/{}", self.kind, self.item.id)
    }
    /// `<kind>-<major.minor>`: one data folder per release series, so a newer series never opens old files.
    pub fn data_dir(&self, cfg: &Config) -> PathBuf {
        let series: Vec<&str> = self.item.version.split('.').take(2).collect();
        cfg.data_dir()
            .join(format!("{}-{}", self.kind, series.join(".")))
    }
    fn base(&self) -> PathBuf {
        // `<build>/bin/mysqld` -> `<build>`; the exe may also sit directly in the build folder.
        let exe = &self.item.exe;
        let dir = exe.parent().unwrap_or(Path::new("."));
        if dir
            .file_name()
            .map(|n| n.eq_ignore_ascii_case("bin"))
            .unwrap_or(false)
        {
            dir.parent().unwrap_or(dir).to_path_buf()
        } else {
            dir.to_path_buf()
        }
    }
}

pub fn engines(cfg: &Config) -> Vec<Engine> {
    let mut v = vec![];
    for kind in ["mariadb", "mysql"] {
        let k = stack::kind(kind).unwrap();
        let def = cfg.defaults.get(kind).map(|s| s.as_str());
        for item in stack::installed(&cfg.bin_dir(kind), k, def) {
            v.push(Engine {
                kind: if kind == "mariadb" {
                    "mariadb"
                } else {
                    "mysql"
                },
                item,
            });
        }
    }
    v
}

/// The engine to start: the requested one, else the last one used, else the default MySQL, else the default MariaDB.
pub fn pick(cfg: &Config, want: Option<&str>) -> Option<Engine> {
    let all = engines(cfg);
    let want = want
        .map(|s| s.to_string())
        .or_else(|| cfg.db_engine.clone());
    let mut idx = want.and_then(|w| all.iter().position(|e| e.key() == w));
    if idx.is_none() {
        idx = all
            .iter()
            .position(|e| e.kind == "mysql" && e.item.is_default)
            .or_else(|| all.iter().position(|e| e.item.is_default));
    }
    idx.map(|i| all.into_iter().nth(i).unwrap())
}

fn exe_in(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    for sub in ["bin", ""] {
        for n in names {
            let name = if cfg!(windows) {
                format!("{n}.exe")
            } else {
                n.to_string()
            };
            let p = if sub.is_empty() {
                dir.join(&name)
            } else {
                dir.join(sub).join(&name)
            };
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Look next to the server first, then on PATH (so tests on Linux can use the system client).
fn client_for(e: &Engine) -> Option<PathBuf> {
    exe_in(&e.base(), &["mariadb", "mysql"]).or_else(|| which(&["mariadb", "mysql"]))
}

fn which(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for n in names {
            let p = dir.join(if cfg!(windows) {
                format!("{n}.exe")
            } else {
                n.to_string()
            });
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn hide(c: &mut Command) {
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let _ = c;
}

/// First-run initialisation of the data folder (no root password; the server only listens on 127.0.0.1).
async fn initialize(e: &Engine, data: &Path) -> Result<(), String> {
    if data.join("mysql").is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(data).map_err(|x| format!("cannot create {}: {x}", data.display()))?;
    let base = e.base();
    let mut c;
    if e.kind == "mariadb" {
        let tool = exe_in(&base, &["mariadb-install-db", "mysql_install_db"])
            .or_else(|| which(&["mariadb-install-db", "mysql_install_db"]))
            .ok_or("mariadb-install-db not found in this build")?;
        c = Command::new(tool);
        #[cfg(windows)]
        {
            // The Windows build ships a different, much smaller mariadb-install-db.exe: it only knows --datadir (and
            // --password, --port, ...), finds mysqld next to itself and leaves root without a password.
            c.arg(format!("--datadir={}", data.display()));
        }
        #[cfg(not(windows))]
        {
            c.arg(format!("--datadir={}", data.display()))
                .arg(format!("--basedir={}", base.display()))
                .arg("--auth-root-authentication-method=normal")
                .arg("--skip-test-db");
        }
    } else {
        c = Command::new(&e.item.exe);
        c.arg("--no-defaults")
            .arg("--initialize-insecure")
            .arg(format!("--datadir={}", data.display()))
            .arg(format!("--basedir={}", base.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if std::fs::metadata("/proc/self")
            .map(|m| m.uid() == 0)
            .unwrap_or(false)
        {
            c.arg("--user=root");
        }
    }
    c.current_dir(&base)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide(&mut c);
    let out = tokio::time::timeout(Duration::from_secs(300), c.output())
        .await
        .map_err(|_| "initialising the data folder timed out".to_string())?
        .map_err(|x| format!("cannot run the initialiser: {x}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(data);
        return Err(format!(
            "initialising failed: {}",
            tail(&out.stderr, &out.stdout)
        ));
    }
    Ok(())
}

/// Where a client program connects. `tls`: `Some("mysql")` / `Some("mariadb")` = the kind of client, which decides the flag.
pub struct Link {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub tls: Option<&'static str>,
}

fn base_command(client: &Path, l: &Link) -> Command {
    let mut c = Command::new(client);
    c.args(["--no-defaults", "--default-character-set=utf8mb4"])
        .arg(format!("-h{}", l.host))
        .arg(format!("-u{}", l.user))
        .arg(format!("-P{}", l.port));
    match l.tls {
        Some("mysql") => {
            c.arg("--ssl-mode=REQUIRED");
        }
        Some(_) => {
            c.arg("--ssl");
        }
        None => {}
    }
    c.env("MYSQL_PWD", &l.pass);
    c
}

/// Runs SQL with the client program and returns columns and rows (at most `max_rows`; the client is stopped once there are
/// more). `readonly` makes the server itself refuse writes for the session. Cells longer than `max_cell` characters are clipped.
pub async fn run_table(
    client: &Path,
    link: &Link,
    db: Option<&str>,
    sql: &str,
    readonly: bool,
    max_rows: usize,
    max_cell: usize,
) -> Result<Table, String> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    let mut c = base_command(client, link);
    c.arg("--batch");
    if let Some(db) = db.filter(|d| !d.is_empty()) {
        valid_db_name(db)?;
        c.arg("-D").arg(db);
    }
    let sql = if readonly {
        format!("SET SESSION TRANSACTION READ ONLY;\n{sql}")
    } else {
        sql.to_string()
    };
    c.arg("-e")
        .arg(sql)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    hide(&mut c);
    let mut child = c.spawn().map_err(|x| x.to_string())?;
    let mut err_pipe = child.stderr.take().ok_or("no stderr")?;
    let err_task = tokio::spawn(async move {
        let mut b = Vec::new();
        let _ = (&mut err_pipe).take(64 * 1024).read_to_end(&mut b).await;
        b
    });
    let mut lines = BufReader::new(child.stdout.take().ok_or("no stdout")?).lines();
    let mut t = Table {
        columns: vec![],
        rows: vec![],
        truncated: false,
    };
    let read = async {
        let mut first = true;
        while let Some(line) = lines.next_line().await.map_err(|x| x.to_string())? {
            let cells: Vec<String> = line.split('\t').map(|c| clip_cell(c, max_cell)).collect();
            if first {
                t.columns = cells;
                first = false;
            } else if t.rows.len() >= max_rows {
                t.truncated = true;
                break;
            } else {
                t.rows.push(cells);
            }
        }
        Ok::<(), String>(())
    };
    match tokio::time::timeout(Duration::from_secs(30), read).await {
        Err(_) => {
            let _ = child.kill().await;
            return Err("query timed out after 30 seconds".into());
        }
        Ok(Err(e)) => return Err(e),
        Ok(Ok(())) => {}
    }
    if t.truncated {
        let _ = child.kill().await; // enough rows: do not let the server keep sending a huge result
    } else if let Ok(st) = child.wait().await
        && !st.success()
    {
        let e = err_task.await.unwrap_or_default();
        let msg = String::from_utf8_lossy(&e).trim().to_string();
        return Err(if msg.is_empty() {
            format!("the client exited with {st}")
        } else {
            msg.lines()
                .filter(|l| !l.starts_with("WARNING"))
                .collect::<Vec<_>>()
                .join("\n")
        });
    }
    Ok(t)
}

/// Streams a .sql file into `db` through the client: its text never passes through anybody's context.
pub async fn run_import(client: &Path, link: &Link, db: &str, file: &Path) -> Result<(), String> {
    run_import_with(client, link, db, file, None).await
}

/// Like `run_import`, but the file is fed to the client in chunks through a pipe, so `progress` counts the bytes the client
/// has taken so far (the pipe applies back-pressure, so this follows the real work closely).
pub async fn run_import_with(
    client: &Path,
    link: &Link,
    db: &str,
    file: &Path,
    progress: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
) -> Result<(), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    valid_db_name(db)?;
    let mut f = tokio::fs::File::open(file)
        .await
        .map_err(|e| format!("cannot open {}: {e}", file.display()))?;
    let mut c = base_command(client, link);
    c.arg("--max-allowed-packet=256M")
        .arg("-D")
        .arg(db)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    hide(&mut c);
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or("could not open the client's input")?;
    let writer = tokio::spawn(async move {
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = match f.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            if stdin.write_all(&buf[..n]).await.is_err() {
                break; // the client stopped reading (an error in the file): its message is read below
            }
            if let Some(p) = &progress {
                p.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
            }
        }
        // `stdin` is dropped here: the client sees the end of the file
    });
    let out = tokio::time::timeout(Duration::from_secs(30 * 60), child.wait_with_output())
        .await
        .map_err(|_| "the import took longer than 30 minutes and was stopped".to_string())?
        .map_err(|x| x.to_string())?;
    writer.abort();
    if out.status.success() {
        Ok(())
    } else {
        Err(tail(&out.stderr, &[]))
    }
}

/// The dump program that sits next to a client program (`mariadb-dump` / `mysqldump`).
pub fn dump_exe(client: &Path) -> Option<PathBuf> {
    let dir = client.parent()?;
    let exe = |n: &str| {
        dir.join(if cfg!(windows) {
            format!("{n}.exe")
        } else {
            n.to_string()
        })
    };
    ["mariadb-dump", "mysqldump"]
        .iter()
        .map(|n| exe(n))
        .find(|p| p.is_file())
}

/// Writes a consistent dump of `db` to `file` (single transaction, routines, triggers, events). The output is written to
/// `<file>.part`, checked for the dump's closing line, and only then renamed, so a half-written file never looks like a backup.
pub async fn run_dump(dump: &Path, link: &Link, db: &str, file: &Path) -> Result<u64, String> {
    valid_db_name(db)?;
    let part = file.with_extension("sql.part");
    let mut c = Command::new(dump);
    c.args([
        "--no-defaults",
        "--default-character-set=utf8mb4",
        "--single-transaction",
        "--quick",
        "--routines",
        "--triggers",
        "--events",
        "--max-allowed-packet=256M",
    ])
    .arg(format!("-h{}", link.host))
    .arg(format!("-u{}", link.user))
    .arg(format!("-P{}", link.port))
    .arg(format!("--result-file={}", part.display()))
    .arg(db)
    .env("MYSQL_PWD", &link.pass)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    hide(&mut c);
    let cleanup = |e: String| {
        let _ = std::fs::remove_file(&part);
        e
    };
    let out = match tokio::time::timeout(Duration::from_secs(30 * 60), c.output()).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return Err(cleanup(e.to_string())),
        Err(_) => {
            return Err(cleanup(
                "the backup took longer than 30 minutes and was stopped".into(),
            ));
        }
    };
    if !out.status.success() {
        return Err(cleanup(tail(&out.stderr, &[])));
    }
    if !dump_is_complete(&part) {
        return Err(cleanup(
            "the dump is incomplete (no closing line); nothing was kept".into(),
        ));
    }
    std::fs::rename(&part, file)
        .map_err(|e| cleanup(format!("cannot save {}: {e}", file.display())))?;
    std::fs::metadata(file)
        .map(|m| m.len())
        .map_err(|e| e.to_string())
}

/// mysqldump and mariadb-dump end with "-- Dump completed on <date>"; its absence means the dump was cut short.
pub fn dump_is_complete(file: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(file) else {
        return false;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len == 0 || f.seek(SeekFrom::Start(len.saturating_sub(512))).is_err() {
        return false;
    }
    let mut b = Vec::new();
    let _ = f.read_to_end(&mut b);
    String::from_utf8_lossy(&b).contains("-- Dump completed")
}

/// A client program from any installed engine, with its kind ("mysql" / "mariadb"). Used for databases that are not ours.
pub fn any_client(cfg: &Config) -> Option<(PathBuf, &'static str)> {
    engines(cfg)
        .iter()
        .find_map(|e| client_for(e).map(|c| (c, e.kind)))
}

/// Result of [`run_table`].
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// There were more rows than asked for.
    pub truncated: bool,
}

fn clip_cell(c: &str, max: usize) -> String {
    if max == 0 || c.chars().count() <= max {
        return c.to_string();
    }
    format!(
        "{}…(+{} chars)",
        c.chars().take(max).collect::<String>(),
        c.chars().count() - max
    )
}

/// A database name that is safe to hand to the client as `-D name`.
pub fn valid_db_name(n: &str) -> Result<(), String> {
    if n.is_empty()
        || n.len() > 64
        || n.chars()
            .any(|c| c.is_control() || c == '`' || c == '/' || c == '\\')
    {
        return Err("database name: 1-64 characters, no ` / \\ or control characters".into());
    }
    Ok(())
}

fn tail(a: &[u8], b: &[u8]) -> String {
    let s = format!(
        "{}{}",
        String::from_utf8_lossy(a),
        String::from_utf8_lossy(b)
    );
    let s = s.trim();
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(400)).collect()
}

pub async fn start(cfg: &Config, e: &Engine) -> Result<Running, String> {
    let data = e.data_dir(cfg);
    let port = cfg.db_port;
    if std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(300),
    )
    .is_ok()
    {
        return Err(format!("port {port} is already in use by another program"));
    }
    initialize(e, &data).await?;
    let base = e.base();
    let logs = cfg.logs_dir();
    let _ = std::fs::create_dir_all(&logs);
    let mut c = Command::new(&e.item.exe);
    c.arg("--no-defaults")
        .arg(format!("--basedir={}", base.display()))
        .arg(format!("--datadir={}", data.display()))
        .arg(format!("--port={port}"))
        .arg("--bind-address=127.0.0.1")
        .arg(format!(
            "--log-error={}",
            logs.join(format!("{}.err", e.kind)).display()
        ));
    if cfg!(windows) {
        c.arg("--console");
    } else {
        c.arg(format!("--socket={}", data.join("rustamp.sock").display()))
            .arg(format!("--pid-file={}", data.join("rustamp.pid").display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // The server refuses to run as root unless told so (only happens in containers / CI).
        if std::fs::metadata("/proc/self")
            .map(|m| m.uid() == 0)
            .unwrap_or(false)
        {
            c.arg("--user=root");
        }
    }
    c.current_dir(&base)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    hide(&mut c);
    let mut child = c
        .spawn()
        .map_err(|x| format!("cannot start {}: {x}", e.item.exe.display()))?;
    // Wait until it accepts connections.
    for _ in 0..120 {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!(
                "the server exited right away ({st}); see {}",
                logs.join(format!("{}.err", e.kind)).display()
            ));
        }
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            let mut r = Running {
                child,
                engine: e.key(),
                port,
                data,
                client: client_for(e),
                user: cfg.db_user.clone(),
                pass: cfg.db_pass.clone(),
            };
            // A brand new data folder only knows root with no password: bring it to the saved account.
            if r.sql("SELECT 1").await.is_err()
                && (cfg.db_user != "root" || !cfg.db_pass.is_empty())
            {
                let (u, p) = (r.user.clone(), r.pass.clone());
                r.user = "root".into();
                r.pass = String::new();
                if r.sql("SELECT 1").await.is_ok() {
                    r.change_account(&u, &p).await?;
                } else {
                    r.user = u;
                    r.pass = p;
                }
            }
            rustamp_core::logs::info(
                "database",
                "",
                &format!("{} is running on port {port}", e.key()),
            );
            return Ok(r);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let _ = child.kill().await;
    Err("the server did not accept connections within 30 seconds".into())
}

impl Running {
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Clean shutdown when the admin tool is there, kill otherwise.
    pub async fn stop(mut self) {
        rustamp_core::logs::info(
            "database",
            "",
            &format!("stopping {} on port {}", self.engine, self.port),
        );
        if let Some(cl) = &self.client {
            let admin = ["mariadb-admin", "mysqladmin"].iter().find_map(|n| {
                cl.parent()
                    .and_then(|d| exe_in(d, &[n]))
                    .or_else(|| which(&[n]))
            });
            if let Some(a) = admin {
                let mut c = Command::new(a);
                c.args(["-h127.0.0.1"])
                    .arg(format!("-u{}", self.user))
                    .arg(format!("-P{}", self.port))
                    .arg("shutdown")
                    .env("MYSQL_PWD", &self.pass)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                hide(&mut c);
                let _ = tokio::time::timeout(Duration::from_secs(15), c.status()).await;
            }
        }
        if tokio::time::timeout(Duration::from_secs(15), self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
        }
    }

    pub async fn sql(&self, sql: &str) -> Result<String, String> {
        let cl = self
            .client
            .as_ref()
            .ok_or("no mysql/mariadb client program found")?;
        let mut c = Command::new(cl);
        // The password goes through the environment, not the command line (other programs can read command lines).
        c.args(["--no-defaults", "-h127.0.0.1"])
            .arg(format!("-u{}", self.user))
            .args(["--batch", "--skip-column-names"])
            .arg(format!("-P{}", self.port))
            .arg("-e")
            .arg(sql)
            .env("MYSQL_PWD", &self.pass)
            .stdin(Stdio::null());
        hide(&mut c);
        let out = tokio::time::timeout(Duration::from_secs(30), c.output())
            .await
            .map_err(|_| "query timed out".to_string())?
            .map_err(|x| x.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(tail(&out.stderr, &[]))
        }
    }

    /// Runs SQL for the MCP server on this server (see [`run_table`]).
    pub async fn table(
        &self,
        db: Option<&str>,
        sql: &str,
        readonly: bool,
        max_rows: usize,
        max_cell: usize,
    ) -> Result<Table, String> {
        let cl = self
            .client
            .as_ref()
            .ok_or("no mysql/mariadb client program found")?;
        let link = Link {
            host: "127.0.0.1".into(),
            port: self.port,
            user: self.user.clone(),
            pass: self.pass.clone(),
            tls: None,
        };
        run_table(cl, &link, db, sql, readonly, max_rows, max_cell).await
    }

    /// Loads a .sql dump into `db` of this server (see [`run_import`]).
    pub async fn import_file(&self, db: &str, file: &Path) -> Result<(), String> {
        self.import_file_with(db, file, None).await
    }

    pub async fn import_file_with(
        &self,
        db: &str,
        file: &Path,
        progress: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    ) -> Result<(), String> {
        let cl = self
            .client
            .as_ref()
            .ok_or("no mysql/mariadb client program found")?;
        let link = Link {
            host: "127.0.0.1".into(),
            port: self.port,
            user: self.user.clone(),
            pass: self.pass.clone(),
            tls: None,
        };
        run_import_with(cl, &link, db, file, progress).await
    }

    /// Changes the account on the running server: every host entry of the current user gets the new password, then the
    /// new name. On success `self` signs in with the new account. Nothing is stored here; the caller saves the config.
    pub async fn change_account(&mut self, new_user: &str, new_pass: &str) -> Result<(), String> {
        valid_user(new_user)?;
        valid_pass(new_pass)?;
        let old = self.user.clone();
        let hosts: Vec<String> = self
            .sql(&format!(
                "SELECT Host FROM mysql.user WHERE User='{}'",
                sql_str(&old)
            ))
            .await?
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        if hosts.is_empty() {
            return Err(format!("the server has no account named {old}"));
        }
        let mut q = String::new();
        for h in &hosts {
            q.push_str(&format!(
                "ALTER USER '{}'@'{}' IDENTIFIED BY '{}';",
                sql_str(&old),
                sql_str(h),
                sql_str(new_pass)
            ));
        }
        if new_user != old {
            let taken = self
                .sql(&format!(
                    "SELECT COUNT(*) FROM mysql.user WHERE User='{}'",
                    sql_str(new_user)
                ))
                .await?;
            if taken.trim() != "0" {
                return Err(format!(
                    "an account named {new_user} already exists on the server"
                ));
            }
            for h in &hosts {
                q.push_str(&format!(
                    "RENAME USER '{}'@'{}' TO '{}'@'{}';",
                    sql_str(&old),
                    sql_str(h),
                    sql_str(new_user),
                    sql_str(h)
                ));
            }
        }
        q.push_str("FLUSH PRIVILEGES;");
        self.sql(&q).await?;
        self.user = new_user.to_string();
        self.pass = new_pass.to_string();
        Ok(())
    }

    pub async fn databases(&self) -> Result<Vec<String>, String> {
        let out = self.sql("SHOW DATABASES").await?;
        Ok(out
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty() && !SYSTEM_DBS.contains(&l.as_str()))
            .collect())
    }

    /// Every database except the server's own, with table count, size on disk and default collation.
    pub async fn database_details(&self) -> Result<Vec<serde_json::Value>, String> {
        let out = self.sql("SELECT s.SCHEMA_NAME, s.DEFAULT_CHARACTER_SET_NAME, s.DEFAULT_COLLATION_NAME, COUNT(t.TABLE_NAME), COALESCE(SUM(t.DATA_LENGTH + t.INDEX_LENGTH), 0) FROM information_schema.SCHEMATA s LEFT JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = s.SCHEMA_NAME GROUP BY s.SCHEMA_NAME, s.DEFAULT_CHARACTER_SET_NAME, s.DEFAULT_COLLATION_NAME ORDER BY s.SCHEMA_NAME").await?;
        Ok(out
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                if f.len() < 5 || SYSTEM_DBS.contains(&f[0]) {
                    return None;
                }
                Some(serde_json::json!({ "name": f[0], "charset": f[1], "collation": f[2], "tables": f[3].parse::<u64>().unwrap_or(0), "size": f[4].parse::<u64>().unwrap_or(0) }))
            })
            .collect())
    }

    pub async fn create_database(&self, name: &str, collation: Option<&str>) -> Result<(), String> {
        valid_name(name)?;
        let (cs, co) = charset_of(collation.unwrap_or("utf8mb4_unicode_ci"))?;
        self.sql(&format!(
            "CREATE DATABASE IF NOT EXISTS `{name}` CHARACTER SET {cs} COLLATE {co}"
        ))
        .await
        .map(|_| ())
    }

    pub async fn alter_database(&self, name: &str, collation: &str) -> Result<(), String> {
        valid_name(name)?;
        not_system(name)?;
        let (cs, co) = charset_of(collation)?;
        self.sql(&format!(
            "ALTER DATABASE `{name}` CHARACTER SET {cs} COLLATE {co}"
        ))
        .await
        .map(|_| ())
    }

    pub async fn drop_database(&self, name: &str) -> Result<(), String> {
        valid_name(name)?;
        not_system(name)?;
        self.sql(&format!("DROP DATABASE `{name}`"))
            .await
            .map(|_| ())
    }
}

const SYSTEM_DBS: [&str; 4] = ["information_schema", "mysql", "performance_schema", "sys"];

fn not_system(name: &str) -> Result<(), String> {
    if SYSTEM_DBS.contains(&name) {
        Err(format!(
            "{name} belongs to the server itself and cannot be changed here"
        ))
    } else {
        Ok(())
    }
}

/// `utf8mb4_unicode_ci` -> (`utf8mb4`, `utf8mb4_unicode_ci`); only letters, digits and `_` are accepted.
fn charset_of(collation: &str) -> Result<(&str, &str), String> {
    let ok = !collation.is_empty()
        && collation.len() <= 40
        && collation
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    match collation.split_once('_') {
        Some((cs, _)) if ok => Ok((cs, collation)),
        _ => Err("collation: something like utf8mb4_unicode_ci".into()),
    }
}

/// Quotes the inside of a single-quoted SQL string.
fn sql_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "''")
}

pub fn valid_user(u: &str) -> Result<(), String> {
    if u.is_empty() || u.len() > 32 || !u.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("user name: 1-32 letters, digits or _".into());
    }
    Ok(())
}

pub fn valid_pass(p: &str) -> Result<(), String> {
    if p.len() > 64 || p.chars().any(|c| c.is_control()) {
        return Err("password: at most 64 characters, no line breaks".into());
    }
    Ok(())
}

/// Database names are limited to letters, digits and `_` so they can never break out of the quoted identifier.
pub fn valid_name(n: &str) -> Result<(), String> {
    if n.is_empty() || n.len() > 48 || !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("database name: 1-48 characters, letters, digits and _ only".into());
    }
    Ok(())
}

/// `my_site` for `my-site.local`.
pub fn db_name_for(domain: &str) -> String {
    let base = rustamp_core::strip_tld(domain);
    let s: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    s.chars().take(48).collect()
}

/// Database name an installer creates for a site: `<app>_<site>`, e.g. `wp_shop`, `opc_shop`, `laravel_shop`.
/// `app` is the short prefix of the application (see `app_db_prefix`). Capped at 48 characters.
pub fn db_name_for_app(app: &str, domain: &str) -> String {
    let base = db_name_for(domain);
    format!("{app}_{base}").chars().take(48).collect()
}

/// Short database prefix per application installer.
pub fn app_db_prefix(app: &str) -> &'static str {
    match app {
        "wordpress" => "wp",
        "opencart" => "opc",
        "laravel" => "laravel",
        _ => "app",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_rules() {
        assert!(
            valid_user("root").is_ok()
                && valid_user("my_user1").is_ok()
                && valid_user("a b").is_err()
                && valid_user("").is_err()
                && valid_user("x'y").is_err()
        );
        assert!(
            valid_pass("").is_ok()
                && valid_pass("p@ss'w\\rd").is_ok()
                && valid_pass("a\nb").is_err()
        );
        assert_eq!(sql_str("a'b\\c"), "a''b\\\\c");
    }

    #[test]
    fn names() {
        assert_eq!(db_name_for("my-site.test"), "my_site");
        assert_eq!(
            db_name_for_app(app_db_prefix("wordpress"), "my-site.local"),
            "wp_my_site"
        );
        assert_eq!(
            db_name_for_app(app_db_prefix("opencart"), "shop.local"),
            "opc_shop"
        );
        assert_eq!(
            db_name_for_app(app_db_prefix("laravel"), "shop.local"),
            "laravel_shop"
        );
        assert!(
            valid_name("a`b").is_err() && valid_name("").is_err() && valid_name("shop_1").is_ok()
        );
    }
}
