//! `rustamp mcp`: a Model Context Protocol server over stdio. AI assistants use it to look into the databases and sites
//! RUSTAMP runs without reading whole .sql dumps: schema first, then small, limited queries.
//!
//! All SQL goes through the daemon (`/api/mcp/query`), which holds the credentials and enforces read-only mode.

use std::io::{BufRead, Write};

use rustamp_core::control;
use serde_json::{Value, json};

const INSTRUCTIONS: &str = "RUSTAMP Server local databases and sites. Do not read .sql dump files to learn a database: \
call list_databases, list_tables, describe_table or find_in_schema, then run small queries with query (use WHERE, LIMIT and COUNT(*); \
results are capped). Besides the local database there may be remote ones: call list_connections, then pass `connection` to the other tools. Writing needs the user to allow it per connection in RUSTAMP Server (MCP page); until then everything is read-only. \
import_sql loads a .sql file into a database on the machine without its text passing through you.";

/// Calls the daemon, starting it first when the app is not open (the assistant should not need the app).
fn call(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let dir = rustamp_core::data_dir();
    let mut start_err = None;
    STARTED.call_once(|| {
        if !control::is_up(&dir) {
            start_err = start_daemon(&dir).err();
        }
    });
    match control::call_with(&dir, method, path, body.clone()) {
        Err(e) if start_err.is_some() => Err(format!("{e}; {}", start_err.unwrap())),
        r => r,
    }
}

/// Starts rustampd (next to this program) detached from the assistant, so it keeps running when the assistant closes.
fn start_daemon(dir: &std::path::Path) -> Result<(), String> {
    let name = if cfg!(windows) {
        "rustampd.exe"
    } else {
        "rustampd"
    };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let here = exe.parent().ok_or("no folder")?;
    // Next to this program, or where the daemon last said it lives (this CLI may sit inside an AI app extension).
    let recorded = std::fs::read_to_string(dir.join("rustampd.path"))
        .ok()
        .map(|t| std::path::PathBuf::from(t.trim()));
    let bin = [
        Some(here.join(name)),
        Some(here.join("resources").join(name)),
        recorded,
    ]
    .into_iter()
    .flatten()
    .find(|p| p.is_file())
    .ok_or_else(|| format!("{name} not found next to rustamp: open RUSTAMP Server once"))?;
    let spawn = |flags: u32| {
        let mut c = std::process::Command::new(&bin);
        c.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(flags);
        }
        let _ = flags;
        c.spawn()
    };
    // DETACHED_PROCESS | CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB: leaves the assistant's job object when that is allowed.
    spawn(0x0000_0008 | 0x0800_0000 | 0x0100_0000)
        .or_else(|_| spawn(0x0000_0008 | 0x0800_0000))
        .map_err(|e| format!("cannot start {}: {e}", bin.display()))?;
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if control::is_up(dir) {
            return Ok(());
        }
    }
    Err("RUSTAMP Server was started but did not answer in 25 seconds".into())
}

/// Who is on the other end of this stdio pipe (`clientInfo` of `initialize`), reported to the daemon for the MCP page.
static CLIENT: std::sync::Mutex<(String, String)> =
    std::sync::Mutex::new((String::new(), String::new()));
static HELLO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn client_name() -> String {
    let n = CLIENT.lock().map(|c| c.0.clone()).unwrap_or_default();
    if n.is_empty() {
        "Unknown app".into()
    } else {
        n
    }
}

fn hello_body() -> Value {
    let (name, version) = CLIENT.lock().map(|c| c.clone()).unwrap_or_default();
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    json!({ "name": if name.is_empty() { "Unknown app".to_string() } else { name }, "version": version, "user": if host.is_empty() { user } else { format!("{user}@{host}") } })
}

/// Tell the daemon this app is here, without starting the daemon (a heartbeat must not bring it back up).
fn ping() {
    let dir = rustamp_core::data_dir();
    if control::is_up(&dir) {
        let _ = control::call_with(&dir, "POST", "/api/mcp/clients/hello", Some(hello_body()));
    }
}

/// The first hello may start the daemon (the app is about to use it anyway); then a 30 s heartbeat keeps "Connected" true.
fn start_heartbeat() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(30));
                ping();
            }
        });
    });
}

/// One short line saying what a call was about, for the Activity tab.
fn detail_of(name: &str, a: &Value) -> String {
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    let mut p: Vec<String> = vec![];
    if !s("connection").is_empty() {
        p.push(format!("@{}", s("connection")));
    }
    if !s("database").is_empty() {
        p.push(s("database"));
    }
    for k in ["table", "pattern", "like", "site", "q", "file"] {
        if !s(k).is_empty() {
            p.push(s(k));
        }
    }
    if name == "query" && !s("sql").is_empty() {
        p.push(s("sql"));
    }
    p.join(" · ")
}

fn tools_off() -> Vec<String> {
    let dir = rustamp_core::data_dir();
    if !control::is_up(&dir) {
        return vec![];
    }
    control::call_with(&dir, "GET", "/api/mcp/tools", None)
        .ok()
        .and_then(|v| {
            v["disabled"].as_array().map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn lit(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''"))
}

fn arg<'a>(a: &'a Value, k: &str) -> &'a str {
    a[k].as_str().unwrap_or("").trim()
}

fn need<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> {
    let v = arg(a, k);
    if v.is_empty() {
        Err(format!("`{k}` is required"))
    } else {
        Ok(v)
    }
}

/// Rows as a compact text table.
fn render(r: &Value) -> String {
    let cols: Vec<&str> = r["columns"]
        .as_array()
        .map(|c| c.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let rows = r["rows"].as_array().cloned().unwrap_or_default();
    if cols.is_empty() {
        return "OK (the statement returned no result set)".into();
    }
    let mut out = cols.join(" | ");
    for row in &rows {
        out.push('\n');
        out.push_str(
            &row.as_array()
                .map(|c| {
                    c.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" | ")
                })
                .unwrap_or_default(),
        );
    }
    out.push_str(&format!(
        "\n({} row{}",
        rows.len(),
        if rows.len() == 1 { "" } else { "s" }
    ));
    if r["truncated"] == json!(true) {
        out.push_str(&format!(
            ", cut at {} — narrow the query with WHERE / LIMIT / COUNT(*)",
            r["max_rows"]
        ));
    }
    out.push(')');
    out
}

fn sql(conn: &str, db: &str, q: &str, max_rows: Option<u64>) -> Result<Value, String> {
    let mut body = json!({ "database": db, "sql": q, "connection": conn });
    if let Some(n) = max_rows {
        body["max_rows"] = json!(n);
    }
    call("POST", "/api/mcp/query", Some(body))
}

fn sql_text(conn: &str, db: &str, q: &str, max_rows: Option<u64>) -> Result<String, String> {
    sql(conn, db, q, max_rows).map(|r| render(&r))
}

fn clock(ts: u64) -> String {
    let s = ts / 1000;
    format!("{:02}:{:02}:{:02}Z", (s / 3600) % 24, (s / 60) % 60, s % 60)
}

fn tool_list() -> Value {
    let s = |props: Value, req: &[&str]| json!({ "type": "object", "properties": props, "required": req });
    let db = json!({ "type": "string", "description": "database name (see list_databases)" });
    let cn = json!({ "type": "string", "description": "saved connection from list_connections; leave out for the database on this computer" });
    json!([
        { "name": "list_sites", "description": "The websites RUSTAMP serves: domain, type, folder, PHP, database, state.", "inputSchema": s(json!({}), &[]) },
        { "name": "list_connections", "description": "Databases that can be used: \"local\" (the MySQL/MariaDB RUSTAMP runs) and remote ones the user saved, with whether changes are allowed.", "inputSchema": s(json!({}), &[]) },
        { "name": "list_databases", "description": "Databases on the server with table count and size.", "inputSchema": s(json!({ "connection": cn }), &[]) },
        { "name": "list_tables", "description": "Tables of a database with engine, estimated rows and size. Optional LIKE filter, e.g. 'oc_product%'.",
          "inputSchema": s(json!({ "connection": cn, "database": db, "like": { "type": "string", "description": "SQL LIKE pattern for table names" } }), &["database"]) },
        { "name": "describe_table", "description": "Columns (type, null, key, default, comment), indexes and foreign keys of one table. Use this instead of reading a dump.",
          "inputSchema": s(json!({ "connection": cn, "database": db, "table": { "type": "string" } }), &["database", "table"]) },
        { "name": "find_in_schema", "description": "Find tables or columns whose name contains a word, e.g. 'price' or 'customer'.",
          "inputSchema": s(json!({ "connection": cn, "database": db, "pattern": { "type": "string", "description": "part of a table or column name" } }), &["database", "pattern"]) },
        { "name": "query", "description": "Run one SQL statement. Read-only unless the user allowed writes in RUSTAMP Server. Results are capped, so filter with WHERE and LIMIT, or count with COUNT(*).",
          "inputSchema": s(json!({ "connection": cn, "database": db, "sql": { "type": "string" }, "max_rows": { "type": "integer", "description": "fewer rows than the cap" } }), &["database", "sql"]) },
        { "name": "import_sql", "description": "Load a .sql file (full path on this computer) into an existing database. Needs write access; the file's text never goes through the conversation.",
          "inputSchema": s(json!({ "connection": cn, "database": db, "file": { "type": "string", "description": "full path of the .sql file" } }), &["database", "file"]) },
        { "name": "site_logs", "description": "Recent activity log: requests, PHP errors, database and server events. Filter by site, source (gateway, php, database, webserver, app, system), level (info, warn, error) or text.",
          "inputSchema": s(json!({ "site": { "type": "string" }, "source": { "type": "string" }, "level": { "type": "string", "enum": ["info", "warn", "error"], "description": "lowest level to show" }, "q": { "type": "string" }, "limit": { "type": "integer", "description": "newest lines to return (default 60)" } }), &[]) }
    ])
}

fn run_tool(name: &str, a: &Value) -> Result<String, String> {
    let cn = arg(a, "connection");
    match name {
        "list_connections" => {
            let i = call("GET", "/api/mcp", None)?;
            let mut out = vec![
                "name | where | changes".to_string(),
                format!(
                    "local | this computer (RUSTAMP's MySQL/MariaDB) | {}",
                    if i["write"] == json!(true) {
                        "allowed"
                    } else {
                        "read-only"
                    }
                ),
            ];
            for c in i["connections"].as_array().cloned().unwrap_or_default() {
                out.push(format!(
                    "{} | {}:{} as {}{} | {}",
                    c["name"].as_str().unwrap_or(""),
                    c["host"].as_str().unwrap_or(""),
                    c["port"],
                    c["user"].as_str().unwrap_or(""),
                    if c["tls"] == json!(true) {
                        " (TLS)"
                    } else {
                        ""
                    },
                    if c["write"] == json!(true) {
                        "allowed"
                    } else {
                        "read-only"
                    }
                ));
            }
            Ok(out.join("\n"))
        }
        "list_sites" => {
            let st = call("GET", "/api/status", None)?;
            let mut out = vec!["domain | type | state | php | database | folder".to_string()];
            for s in st["sites"].as_array().cloned().unwrap_or_default() {
                let state = if s["error"].is_string() {
                    "error".to_string()
                } else if s["stopped"] == json!(true) {
                    "off".into()
                } else if s["running"] == json!(true) {
                    "running".into()
                } else {
                    "stopped".into()
                };
                let t = |k: &str| s[k].as_str().unwrap_or("").to_string();
                let app = if s["app"].is_string() {
                    t("app")
                } else {
                    t("kind")
                };
                let php = std::path::Path::new(&t("php_dir"))
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                out.push(format!(
                    "{} | {} | {} | {} | {} | {}",
                    t("domain"),
                    app,
                    state,
                    php,
                    t("database"),
                    t("root")
                ));
            }
            Ok(out.join("\n"))
        }
        "list_databases" => sql_text(
            cn,
            "",
            "SELECT s.SCHEMA_NAME AS name, COUNT(t.TABLE_NAME) AS tables, ROUND(COALESCE(SUM(t.DATA_LENGTH + t.INDEX_LENGTH), 0) / 1048576, 1) AS size_mb FROM information_schema.SCHEMATA s LEFT JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = s.SCHEMA_NAME WHERE s.SCHEMA_NAME NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') GROUP BY s.SCHEMA_NAME ORDER BY s.SCHEMA_NAME",
            None,
        ),
        "list_tables" => {
            let db = need(a, "database")?;
            let like = arg(a, "like");
            let filter = if like.is_empty() {
                String::new()
            } else {
                format!(" AND TABLE_NAME LIKE {}", lit(like))
            };
            sql_text(
                cn,
                "",
                &format!(
                    "SELECT TABLE_NAME AS name, ENGINE AS engine, TABLE_ROWS AS est_rows, ROUND((DATA_LENGTH + INDEX_LENGTH) / 1024) AS size_kb, TABLE_COMMENT AS comment FROM information_schema.TABLES WHERE TABLE_SCHEMA = {}{filter} ORDER BY TABLE_NAME",
                    lit(db)
                ),
                None,
            )
        }
        "describe_table" => {
            let (db, t) = (need(a, "database")?, need(a, "table")?);
            let w = format!("TABLE_SCHEMA = {} AND TABLE_NAME = {}", lit(db), lit(t));
            let cols = sql(
                cn,
                "",
                &format!(
                    "SELECT COLUMN_NAME AS col, COLUMN_TYPE AS type, IS_NULLABLE AS nullable, COLUMN_KEY AS `key`, COLUMN_DEFAULT AS `default`, EXTRA AS extra, COLUMN_COMMENT AS comment FROM information_schema.COLUMNS WHERE {w} ORDER BY ORDINAL_POSITION"
                ),
                None,
            )?;
            if cols["rows"].as_array().is_none_or(|r| r.is_empty()) {
                return Err(format!(
                    "no table {db}.{t}: try find_in_schema or list_tables"
                ));
            }
            let idx = sql(
                cn,
                "",
                &format!(
                    "SELECT INDEX_NAME AS `index`, IF(NON_UNIQUE = 0, 'unique', '') AS uniq, GROUP_CONCAT(COLUMN_NAME ORDER BY SEQ_IN_INDEX) AS columns FROM information_schema.STATISTICS WHERE {w} GROUP BY INDEX_NAME, NON_UNIQUE ORDER BY INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME"
                ),
                None,
            )?;
            let fk = sql(
                cn,
                "",
                &format!(
                    "SELECT COLUMN_NAME AS col, CONCAT(REFERENCED_TABLE_NAME, '.', REFERENCED_COLUMN_NAME) AS references_to FROM information_schema.KEY_COLUMN_USAGE WHERE {w} AND REFERENCED_TABLE_NAME IS NOT NULL"
                ),
                None,
            )?;
            let rows = sql(
                cn,
                "",
                &format!(
                    "SELECT TABLE_ROWS AS est_rows, ENGINE AS engine, TABLE_COLLATION AS collation FROM information_schema.TABLES WHERE {w}"
                ),
                None,
            )?;
            let mut out = format!(
                "Table {db}.{t}\n{}\n\nColumns\n{}\n\nIndexes\n{}",
                render(&rows),
                render(&cols),
                render(&idx)
            );
            if fk["rows"].as_array().is_some_and(|r| !r.is_empty()) {
                out.push_str(&format!("\n\nForeign keys\n{}", render(&fk)));
            }
            Ok(out)
        }
        "find_in_schema" => {
            let (db, p) = (need(a, "database")?, need(a, "pattern")?);
            let like = lit(&format!("%{}%", p.replace('%', "").replace('_', "\\_")));
            sql_text(
                cn,
                "",
                &format!(
                    "SELECT TABLE_NAME AS tbl, COLUMN_NAME AS col, COLUMN_TYPE AS type FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = {} AND (TABLE_NAME LIKE {like} OR COLUMN_NAME LIKE {like}) ORDER BY TABLE_NAME, ORDINAL_POSITION",
                    lit(db)
                ),
                None,
            )
        }
        "query" => sql_text(
            cn,
            arg(a, "database"),
            need(a, "sql")?,
            a["max_rows"].as_u64(),
        ),
        "import_sql" => {
            let r = call(
                "POST",
                "/api/mcp/import",
                Some(
                    json!({ "connection": cn, "database": need(a, "database")?, "file": need(a, "file")? }),
                ),
            )?;
            Ok(format!(
                "Imported {} bytes in {} s.",
                r["bytes"], r["seconds"]
            ))
        }
        "site_logs" => {
            let limit = a["limit"].as_u64().unwrap_or(60).clamp(1, 500);
            let enc = |s: &str| {
                s.bytes()
                    .map(|b| {
                        if b.is_ascii_alphanumeric() || b"-_.".contains(&b) {
                            (b as char).to_string()
                        } else {
                            format!("%{b:02X}")
                        }
                    })
                    .collect::<String>()
            };
            let r = call(
                "GET",
                &format!(
                    "/api/logs?limit={limit}&source={}&site={}&level={}&q={}",
                    enc(arg(a, "source")),
                    enc(arg(a, "site")),
                    enc(arg(a, "level")),
                    enc(arg(a, "q"))
                ),
                None,
            )?;
            let rows = r["entries"].as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                return Ok("(no matching log lines)".into());
            }
            Ok(rows
                .iter()
                .map(|e| {
                    format!(
                        "{} {} {}{} {}",
                        clock(e["ts"].as_u64().unwrap_or(0)),
                        e["level"].as_str().unwrap_or("").to_uppercase(),
                        e["source"].as_str().unwrap_or(""),
                        e["site"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(|s| format!(" [{s}]"))
                            .unwrap_or_default(),
                        e["msg"].as_str().unwrap_or("")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        other => Err(format!("unknown tool {other}")),
    }
}

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn fail(id: &Value, code: i64, msg: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } })
}

/// One incoming JSON-RPC message → the reply to send (none for notifications).
pub fn handle(m: &Value) -> Option<Value> {
    let id = m.get("id")?.clone();
    let method = m["method"].as_str().unwrap_or("");
    Some(match method {
        "initialize" => {
            if let Ok(mut c) = CLIENT.lock() {
                *c = (
                    m["params"]["clientInfo"]["name"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    m["params"]["clientInfo"]["version"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                );
            }
            start_heartbeat();
            std::thread::spawn(ping);
            reply(
                &id,
                json!({
                    "protocolVersion": m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "rustamp", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => reply(&id, json!({})),
        "tools/list" => {
            let off = tools_off();
            let all = tool_list();
            let shown: Vec<Value> = all
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|t| !off.iter().any(|o| t["name"].as_str() == Some(o)))
                .collect();
            reply(&id, json!({ "tools": shown }))
        }
        "tools/call" => {
            let name = m["params"]["name"].as_str().unwrap_or("");
            let args = m["params"].get("arguments").cloned().unwrap_or(json!({}));
            let client = client_name();
            if !HELLO.swap(true, std::sync::atomic::Ordering::Relaxed) {
                let _ = call("POST", "/api/mcp/clients/hello", Some(hello_body()));
            }
            // The daemon says whether this app was signed out or the tool switched off; when it cannot be asked, the tool fails on its own.
            if let Ok(g) = call(
                "POST",
                "/api/mcp/gate",
                Some(json!({ "client": client, "tool": name })),
            ) && g["allowed"] == json!(false)
            {
                let why = g["reason"].as_str().unwrap_or("not allowed").to_string();
                let _ = call(
                    "POST",
                    "/api/mcp/activity",
                    Some(
                        json!({ "client": client, "tool": name, "ok": false, "ms": 0, "detail": detail_of(name, &args), "error": why }),
                    ),
                );
                return Some(reply(
                    &id,
                    json!({ "content": [{ "type": "text", "text": why }], "isError": true }),
                ));
            }
            let t0 = std::time::Instant::now();
            let r = run_tool(name, &args);
            let (ok, err) = match &r {
                Ok(_) => (true, String::new()),
                Err(e) => (false, e.clone()),
            };
            let _ = call(
                "POST",
                "/api/mcp/activity",
                Some(
                    json!({ "client": client, "tool": name, "ok": ok, "ms": t0.elapsed().as_millis() as u64, "detail": detail_of(name, &args), "error": err }),
                ),
            );
            match r {
                Ok(t) => reply(&id, json!({ "content": [{ "type": "text", "text": t }] })),
                Err(e) => reply(
                    &id,
                    json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
                ),
            }
        }
        "resources/list" => reply(&id, json!({ "resources": [] })),
        "prompts/list" => reply(&id, json!({ "prompts": [] })),
        _ => fail(&id, -32601, &format!("method not found: {method}")),
    })
}

pub fn serve() -> Result<(), String> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(m) => handle(&m),
            Err(e) => Some(fail(&Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = resp {
            writeln!(out, "{r}").map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_basics() {
        let r = handle(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } })).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "rustamp");
        assert!(
            handle(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none()
        );
        let l = handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        let names: Vec<&str> = l["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(
            names.contains(&"query")
                && names.contains(&"describe_table")
                && names.contains(&"import_sql")
        );
        assert_eq!(
            handle(&json!({ "jsonrpc": "2.0", "id": 3, "method": "nope" })).unwrap()["error"]["code"],
            -32601
        );
        let bad = handle(&json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "describe_table", "arguments": { "database": "x" } } })).unwrap();
        assert_eq!(bad["result"]["isError"], true);
    }

    #[test]
    fn literals_and_tables() {
        assert_eq!(lit("o'brien\\"), "'o''brien\\\\'");
        let t = render(
            &json!({ "columns": ["a", "b"], "rows": [["1", "x"], ["2", "y"]], "truncated": true, "max_rows": 2 }),
        );
        assert!(t.starts_with("a | b\n1 | x") && t.contains("(2 rows, cut at 2"));
        assert_eq!(clock(3_661_000), "01:01:01Z");
    }
}
