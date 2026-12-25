//! `/api/mcp…`: what the MCP server (`rustamp mcp`, in the CLI) needs from the daemon: settings, SQL, .sql import and the
//! list of remote databases. SQL always runs here, so passwords never leave the daemon and the read-only rule cannot be skipped.

use std::{path::PathBuf, sync::Arc};

use hyper::StatusCode;
use rustamp_core::{McpConn, logs};
use serde_json::{Value, json};

use crate::{Daemon, dbman, secret};

pub const DEFAULT_ROWS: usize = 200;
const MAX_ROWS: usize = 2000;
const MAX_CELL: usize = 300;

type Reply = Result<Value, (StatusCode, String)>;

fn bad(msg: impl ToString) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, msg.to_string())
}

/// Where the CLI sits: next to this daemon, which is how both are installed and built.
pub fn cli_path() -> (PathBuf, bool) {
    let name = if cfg!(windows) {
        "rustamp.exe"
    } else {
        "rustamp"
    };
    let p = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join(name)))
        .unwrap_or_else(|| PathBuf::from(name));
    let found = p.is_file();
    (p, found)
}

fn conn_view(c: &McpConn) -> Value {
    json!({ "name": c.name, "host": c.host, "port": c.port, "user": c.user, "tls": c.tls, "write": c.write, "pass_set": !c.pass.is_empty() })
}

pub async fn info(d: &Arc<Daemon>) -> Value {
    let cfg = d.config().await;
    let (cli, found) = cli_path();
    let running = d.db.lock().await.is_some();
    json!({ "write": cfg.mcp_write, "rows": if cfg.mcp_rows == 0 { DEFAULT_ROWS } else { cfg.mcp_rows as usize }, "cli": cli, "cli_found": found, "db_running": running, "data_dir": rustamp_core::data_dir(), "connections": cfg.mcp_conns.iter().map(conn_view).collect::<Vec<_>>() })
}

pub async fn set(d: &Arc<Daemon>, v: &Value) -> Reply {
    let (write, rows) = (v["write"].as_bool(), v["rows"].as_u64());
    if let Some(r) = rows
        && !(10..=MAX_ROWS as u64).contains(&r)
    {
        return Err(bad(format!("rows: between 10 and {MAX_ROWS}")));
    }
    d.mutate(|c| {
        if let Some(w) = write {
            c.mcp_write = w;
        }
        if let Some(r) = rows {
            c.mcp_rows = r as u32;
        }
        Ok(())
    })
    .await
    .map_err(bad)?;
    if let Some(w) = write {
        logs::info(
            "system",
            "",
            if w {
                "MCP: write access to the local database switched ON (queries may change data, .sql files can be imported)"
            } else {
                "MCP: write access to the local database switched off (read-only)"
            },
        );
    }
    Ok(info(d).await)
}

/// Checks the fields of a remote connection. The password may be empty (kept as it is, or none).
fn parse_conn(v: &Value) -> Result<McpConn, (StatusCode, String)> {
    let name = v["name"].as_str().unwrap_or("").trim().to_ascii_lowercase();
    if name.is_empty()
        || name.len() > 32
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || name == "local"
    {
        return Err(bad(
            "name: 1-32 letters, digits, - or _ (\"local\" is the database on this computer)",
        ));
    }
    let host = v["host"].as_str().unwrap_or("").trim().to_string();
    if host.is_empty()
        || host.len() > 253
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
    {
        return Err(bad("host: a name or IP address, like db.example.com"));
    }
    let port = v["port"].as_u64().unwrap_or(3306);
    if !(1..=65535).contains(&port) {
        return Err(bad("port: 1-65535"));
    }
    let user = v["user"].as_str().unwrap_or("").trim().to_string();
    if user.is_empty() || user.len() > 64 || user.chars().any(|c| c.is_control()) {
        return Err(bad("user: required"));
    }
    Ok(McpConn {
        name,
        host,
        port: port as u16,
        user,
        pass: v["password"].as_str().unwrap_or("").to_string(),
        tls: v["tls"].as_bool().unwrap_or(false),
        write: v["write"].as_bool().unwrap_or(false),
    })
}

/// Something to connect to: the local server or a saved remote one.
struct Target {
    link: dbman::Link,
    readonly: bool,
    label: String,
    local: bool,
}

async fn remote_target(
    cfg: &rustamp_core::Config,
    c: &McpConn,
) -> Result<(PathBuf, Target), (StatusCode, String)> {
    let Some((client, kind)) = dbman::any_client(cfg) else {
        return Err((StatusCode::CONFLICT, "no mysql/mariadb client program is installed: add MySQL or MariaDB on the Server page (it also provides the client used for remote databases)".into()));
    };
    let pass = secret::reveal(&c.pass).map_err(bad)?;
    let link = dbman::Link {
        host: c.host.clone(),
        port: c.port,
        user: c.user.clone(),
        pass,
        tls: c.tls.then_some(kind),
    };
    Ok((
        client,
        Target {
            link,
            readonly: !c.write,
            label: c.name.clone(),
            local: false,
        },
    ))
}

/// Brings the local database server up if it is not running (the AI client should not need the app open).
async fn ensure_local_db(d: &Arc<Daemon>) -> Result<(), (StatusCode, String)> {
    if d.db.lock().await.is_some() {
        return Ok(());
    }
    crate::autostart_db(d).await;
    if d.db.lock().await.is_some() {
        Ok(())
    } else {
        Err((StatusCode::CONFLICT, "the local database server could not be started: install MySQL or MariaDB on the Server page, or see the Logs page".into()))
    }
}

pub async fn add_conn(d: &Arc<Daemon>, v: &Value) -> Reply {
    let mut c = parse_conn(v)?;
    let old = d
        .config()
        .await
        .mcp_conns
        .into_iter()
        .find(|x| x.name == c.name);
    c.pass = if c.pass.is_empty() {
        old.map(|o| o.pass).unwrap_or_default()
    } else {
        secret::protect(&c.pass).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    };
    let name = c.name.clone();
    d.mutate(|cfg| {
        match cfg.mcp_conns.iter_mut().find(|x| x.name == c.name) {
            Some(x) => *x = c.clone(),
            None => cfg.mcp_conns.push(c.clone()),
        }
        Ok(())
    })
    .await
    .map_err(bad)?;
    logs::info("database", "", &format!("MCP: connection {name} saved"));
    Ok(info(d).await)
}

pub async fn remove_conn(d: &Arc<Daemon>, name: &str) -> Reply {
    let name = name.to_ascii_lowercase();
    if !d.config().await.mcp_conns.iter().any(|c| c.name == name) {
        return Err((StatusCode::NOT_FOUND, format!("no connection named {name}")));
    }
    d.mutate(|cfg| {
        cfg.mcp_conns.retain(|c| c.name != name);
        Ok(())
    })
    .await
    .map_err(bad)?;
    logs::info("database", "", &format!("MCP: connection {name} removed"));
    Ok(info(d).await)
}

/// `SELECT VERSION()` on a saved connection (`name`) or on the fields of the form (`host`…), before saving.
pub async fn test_conn(d: &Arc<Daemon>, v: &Value) -> Reply {
    let cfg = d.config().await;
    let conn = if v["host"].is_string() {
        let mut c = parse_conn(&{
            let mut x = v.clone();
            if x["name"].as_str().unwrap_or("").is_empty() {
                x["name"] = json!("test");
            }
            x
        })?;
        if c.pass.is_empty() {
            if let Some(o) = cfg
                .mcp_conns
                .iter()
                .find(|o| o.name == v["name"].as_str().unwrap_or("").to_ascii_lowercase())
            {
                c.pass = o.pass.clone(); // an edit that leaves the password blank keeps the saved one
            }
        } else {
            c.pass =
                secret::protect(&c.pass).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        }
        c
    } else {
        let name = v["name"].as_str().unwrap_or("").to_ascii_lowercase();
        cfg.mcp_conns
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .ok_or((StatusCode::NOT_FOUND, format!("no connection named {name}")))?
    };
    let (client, t) = remote_target(&cfg, &conn).await?;
    let started = std::time::Instant::now();
    let r = dbman::run_table(&client, &t.link, None, "SELECT VERSION()", true, 1, 100)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    Ok(
        json!({ "ok": true, "version": r.rows.first().and_then(|r| r.first()).cloned().unwrap_or_default(), "ms": started.elapsed().as_millis() as u64 }),
    )
}

/// Strips comments and string literals so keywords can be looked for in what is really code.
fn code_only(sql: &str) -> String {
    let b: Vec<char> = sql.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    while i < b.len() {
        let c = b[i];
        if c == '-' && b.get(i + 1) == Some(&'-') || c == '#' {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if c == '\'' || c == '"' || c == '`' {
            let q = c;
            i += 1;
            while i < b.len() && b[i] != q {
                if b[i] == '\\' && q != '`' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            out.push(' ');
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// A single SELECT / SHOW / DESCRIBE / EXPLAIN that cannot write files. `Err` says why not.
pub fn read_only_check(sql: &str) -> Result<(), String> {
    let code = code_only(sql).to_ascii_lowercase();
    let code = code.trim().trim_end_matches(';').trim();
    if code.is_empty() {
        return Err("empty statement".into());
    }
    if code.contains(';') {
        return Err("one statement at a time".into());
    }
    let first = code
        .split(|c: char| !c.is_ascii_alphabetic())
        .find(|w| !w.is_empty())
        .unwrap_or("");
    if !matches!(
        first,
        "select" | "show" | "describe" | "desc" | "explain" | "with" | "table" | "values"
    ) {
        return Err(format!("`{first}` changes data"));
    }
    let words: Vec<&str> = code
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .collect();
    for w in ["outfile", "dumpfile", "load_file", "load_data"] {
        if words.contains(&w) {
            return Err(format!("`{w}` touches files"));
        }
    }
    Ok(())
}

pub async fn query(d: &Arc<Daemon>, v: &Value) -> Reply {
    let cfg = d.config().await;
    let sql = v["sql"].as_str().unwrap_or("").trim();
    if sql.is_empty() {
        return Err(bad("sql is required"));
    }
    let db = v["database"].as_str().unwrap_or("");
    let conn = v["connection"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    // The setting is the ceiling (it protects the model's context); a caller may ask for fewer.
    let default_rows = if cfg.mcp_rows == 0 {
        DEFAULT_ROWS
    } else {
        cfg.mcp_rows as usize
    };
    let rows = v["max_rows"]
        .as_u64()
        .map(|n| n as usize)
        .unwrap_or(default_rows)
        .clamp(1, default_rows);
    let (client, t) = if conn.is_empty() || conn == "local" {
        ensure_local_db(d).await?;
        (
            None,
            Target {
                link: dbman::Link {
                    host: String::new(),
                    port: 0,
                    user: String::new(),
                    pass: String::new(),
                    tls: None,
                },
                readonly: !cfg.mcp_write,
                label: "local".into(),
                local: true,
            },
        )
    } else {
        let Some(c) = cfg.mcp_conns.iter().find(|c| c.name == conn) else {
            return Err((
                StatusCode::NOT_FOUND,
                format!("no connection named {conn}: see list_connections"),
            ));
        };
        let (cl, t) = remote_target(&cfg, c).await?;
        (Some(cl), t)
    };
    if t.readonly
        && let Err(why) = read_only_check(sql)
    {
        return Err((
            StatusCode::FORBIDDEN,
            format!(
                "read-only mode ({}): {why}. Allow changes for it on the MCP page of RUSTAMP Server to run this.",
                t.label
            ),
        ));
    }
    let table = if t.local {
        let g = d.db.lock().await;
        let Some(r) = g.as_ref() else {
            return Err((
                StatusCode::CONFLICT,
                "the local database server is not running".into(),
            ));
        };
        r.table(Some(db), sql, t.readonly, rows, MAX_CELL).await
    } else {
        dbman::run_table(
            client.as_ref().unwrap(),
            &t.link,
            Some(db),
            sql,
            t.readonly,
            rows,
            MAX_CELL,
        )
        .await
    }
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    logs::info(
        "database",
        "",
        &format!(
            "MCP {} [{}]{}: {}",
            if t.readonly { "read" } else { "query" },
            t.label,
            if db.is_empty() {
                String::new()
            } else {
                format!(" on {db}")
            },
            sql.chars().take(300).collect::<String>().replace('\n', " ")
        ),
    );
    Ok(
        json!({ "columns": table.columns, "rows": table.rows, "truncated": table.truncated, "max_rows": rows, "connection": t.label }),
    )
}

pub async fn import(d: &Arc<Daemon>, v: &Value) -> Reply {
    let cfg = d.config().await;
    let conn = v["connection"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let local = conn.is_empty() || conn == "local";
    let allowed = if local {
        cfg.mcp_write
    } else {
        cfg.mcp_conns
            .iter()
            .find(|c| c.name == conn)
            .is_some_and(|c| c.write)
    };
    if !allowed {
        return Err((StatusCode::FORBIDDEN, "importing changes data: allow changes for this connection on the MCP page of RUSTAMP Server first".into()));
    }
    let db = v["database"].as_str().unwrap_or("");
    dbman::valid_db_name(db).map_err(bad)?;
    let file = PathBuf::from(v["file"].as_str().unwrap_or(""));
    let ok_ext = file
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("sql"));
    if !ok_ext || !file.is_file() {
        return Err(bad("file: the full path of an existing .sql file"));
    }
    let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    let started = std::time::Instant::now();
    let label = if local {
        "local".to_string()
    } else {
        conn.clone()
    };
    logs::info(
        "database",
        "",
        &format!(
            "MCP import of {} ({} bytes) into {db} [{label}] started",
            file.display(),
            size
        ),
    );
    let res = if local {
        ensure_local_db(d).await?;
        let g = d.db.lock().await;
        let Some(r) = g.as_ref() else {
            return Err((
                StatusCode::CONFLICT,
                "the local database server is not running".into(),
            ));
        };
        if !r
            .databases()
            .await
            .unwrap_or_default()
            .iter()
            .any(|n| n == db)
        {
            return Err(bad(format!("no database named {db}: create it first")));
        }
        r.import_file(db, &file).await
    } else {
        let c = cfg.mcp_conns.iter().find(|c| c.name == conn).unwrap();
        let (client, t) = remote_target(&cfg, c).await?;
        dbman::run_import(&client, &t.link, db, &file).await
    };
    match res {
        Ok(()) => {
            logs::info(
                "database",
                "",
                &format!(
                    "MCP import into {db} [{label}] finished in {} s",
                    started.elapsed().as_secs()
                ),
            );
            Ok(json!({ "ok": true, "bytes": size, "seconds": started.elapsed().as_secs() }))
        }
        Err(e) => {
            logs::error(
                "database",
                "",
                &format!("MCP import into {db} [{label}] failed: {e}"),
            );
            Err((StatusCode::BAD_REQUEST, e))
        }
    }
}

/// State of the one-click installs (Claude Desktop config, Claude Code, the .mcpb file).
pub async fn install_status() -> Value {
    let (cli, found) = cli_path();
    let bundle = rustamp_core::data_dir().join("mcp").join("rustamp.mcpb");
    json!({ "cli": cli, "cli_found": found, "desktop": crate::mcpinstall::desktop_status(&cli), "code": crate::mcpinstall::code_status(&cli).await, "bundle": if bundle.is_file() { json!(bundle) } else { Value::Null } })
}

/// body: { client: "desktop" | "code", remove?: bool }
pub async fn install(v: &Value) -> Reply {
    let (cli, found) = cli_path();
    let remove = v["remove"].as_bool().unwrap_or(false);
    if !found && !remove {
        return Err(bad(format!(
            "{} not found: reinstall RUSTAMP Server",
            cli.display()
        )));
    }
    match v["client"].as_str().unwrap_or("") {
        "desktop" => {
            let files = crate::mcpinstall::desktop_apply(&cli, remove).map_err(bad)?;
            logs::info(
                "mcp",
                "",
                &format!(
                    "MCP {} Claude Desktop config: {}",
                    if remove { "removed from" } else { "added to" },
                    files.join(", ")
                ),
            );
            Ok(json!({ "files": files, "restart": "Restart Claude Desktop to load it." }))
        }
        "code" => {
            crate::mcpinstall::code_apply(&cli, remove)
                .await
                .map_err(bad)?;
            logs::info(
                "mcp",
                "",
                &format!(
                    "MCP {} Claude Code",
                    if remove { "removed from" } else { "added to" }
                ),
            );
            Ok(json!({ "restart": "Start a new Claude Code session to load it." }))
        }
        other => Err(bad(format!("unknown client '{other}'"))),
    }
}

/// body: { open?: bool }
pub async fn bundle(v: &Value) -> Reply {
    let (cli, found) = cli_path();
    if !found {
        return Err(bad(format!(
            "{} not found: reinstall RUSTAMP Server",
            cli.display()
        )));
    }
    let (file, bytes) =
        crate::mcpinstall::build_bundle(&cli, &rustamp_core::data_dir()).map_err(bad)?;
    if v["open"].as_bool().unwrap_or(false) {
        crate::mcpinstall::open_file(&file).map_err(bad)?;
    }
    Ok(json!({ "path": file, "bytes": bytes }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_rules() {
        for ok in [
            "SELECT 1",
            "  select * from t where a = 'x; drop table t';",
            "SHOW TABLES",
            "describe oc_product",
            "-- note\nSELECT 1 /* x */",
            "WITH a AS (SELECT 1) SELECT * FROM a",
            "explain select 1",
        ] {
            assert!(read_only_check(ok).is_ok(), "{ok}");
        }
        for bad in [
            "DROP TABLE t",
            "select 1; drop table t",
            "update t set a=1",
            "SELECT * FROM t INTO OUTFILE '/tmp/x'",
            "select load_file('/etc/passwd')",
            "",
            "  ;",
            "insert into t values (1)",
            "/* select */ delete from t",
            "SET GLOBAL x=1",
        ] {
            assert!(read_only_check(bad).is_err(), "{bad}");
        }
    }
}
