//! What the MCP page remembers: which tools are switched off, which AI apps connected (and whether they were signed out)
//! and a short log of every tool call. It lives in `mcp-state.json` next to the other RUSTAMP data and never leaves this
//! computer. `rustamp mcp` (one process per AI app session) reports into it through `/api/mcp/…`.

use std::{path::PathBuf, sync::Mutex};

use hyper::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

type Reply = Result<Value, (StatusCode, String)>;

/// Every tool `rustamp mcp` offers. Only these names can be switched.
pub const TOOLS: &[&str] = &[
    "list_connections",
    "list_sites",
    "list_databases",
    "list_tables",
    "describe_table",
    "find_in_schema",
    "query",
    "import_sql",
    "site_logs",
];

const MAX_ACTIVITY: usize = 500;
/// A running `rustamp mcp` pings every 30 s; two missed pings and the app counts as gone.
const ALIVE_MS: u64 = 75_000;

#[derive(Default, Serialize, Deserialize, Clone)]
struct Client {
    id: String,
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    user: String,
    registered: u64,
    last_seen: u64,
    #[serde(default)]
    signed_out: bool,
    #[serde(default)]
    calls: u64,
}

#[derive(Default, Serialize, Deserialize, Clone)]
struct Entry {
    ts: u64,
    client: String,
    tool: String,
    ok: bool,
    ms: u64,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    error: String,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    disabled: Vec<String>,
    #[serde(default)]
    clients: Vec<Client>,
    #[serde(default)]
    activity: Vec<Entry>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn file() -> PathBuf {
    rustamp_core::data_dir().join("mcp-state.json")
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(|| {
        if cfg!(test) {
            State::default()
        } else {
            std::fs::read_to_string(file())
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default()
        }
    });
    f(s)
}

fn save(s: &State) {
    if cfg!(test) {
        return;
    }
    if let Ok(t) = serde_json::to_string(s) {
        let _ = std::fs::create_dir_all(file().parent().unwrap_or(std::path::Path::new(".")));
        let _ = std::fs::write(file(), t);
    }
}

fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "unknown".into() } else { s }
}

fn clip(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        one
    } else {
        format!("{}…", one.chars().take(n).collect::<String>())
    }
}

fn bad(m: &str) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, m.into())
}

pub fn tools() -> Value {
    with(
        |s| json!({ "tools": TOOLS.iter().map(|t| json!({ "name": t, "enabled": !s.disabled.iter().any(|d| d == t) })).collect::<Vec<_>>(), "disabled": s.disabled }),
    )
}

pub fn set_tool(b: &Value) -> Reply {
    let name = b["name"].as_str().unwrap_or("");
    if !TOOLS.contains(&name) {
        return Err(bad("unknown tool"));
    }
    let on = b["enabled"].as_bool().unwrap_or(true);
    with(|s| {
        s.disabled.retain(|d| d != name);
        if !on {
            s.disabled.push(name.to_string());
        }
        save(s);
    });
    Ok(tools())
}

/// An app says hello (when it starts and every 30 s). Returns whether it may keep working.
pub fn hello(b: &Value) -> Value {
    let name = clip(b["name"].as_str().unwrap_or("unknown"), 60);
    let id = slug(&name);
    let now = now_ms();
    with(|s| {
        let signed_out = match s.clients.iter_mut().find(|c| c.id == id) {
            Some(c) => {
                c.last_seen = now;
                c.version = clip(b["version"].as_str().unwrap_or(&c.version), 30);
                c.user = clip(b["user"].as_str().unwrap_or(&c.user), 60);
                c.signed_out
            }
            None => {
                s.clients.push(Client {
                    id: id.clone(),
                    name,
                    version: clip(b["version"].as_str().unwrap_or(""), 30),
                    user: clip(b["user"].as_str().unwrap_or(""), 60),
                    registered: now,
                    last_seen: now,
                    ..Default::default()
                });
                false
            }
        };
        save(s);
        json!({ "id": id, "allowed": !signed_out })
    })
}

/// Asked before every tool call: is this app signed out, is the tool switched off?
pub fn gate(b: &Value) -> Value {
    let id = slug(b["client"].as_str().unwrap_or("unknown"));
    let tool = b["tool"].as_str().unwrap_or("");
    with(|s| {
        if s.clients.iter().any(|c| c.id == id && c.signed_out) {
            return json!({ "allowed": false, "reason": "This app was signed out in RUSTAMP Server (MCP page, Connection tab). Use \"Allow again\" there to let it work." });
        }
        if s.disabled.iter().any(|d| d == tool) {
            return json!({ "allowed": false, "reason": format!("The tool {tool} is switched off in RUSTAMP Server (MCP page, Tools tab). Ask the user to switch it on.") });
        }
        json!({ "allowed": true })
    })
}

pub fn record(b: &Value) -> Value {
    let name = clip(b["client"].as_str().unwrap_or("unknown"), 60);
    let id = slug(&name);
    let now = now_ms();
    with(|s| {
        if let Some(c) = s.clients.iter_mut().find(|c| c.id == id) {
            c.last_seen = now;
            c.calls += 1;
        }
        s.activity.push(Entry {
            ts: now,
            client: name,
            tool: clip(b["tool"].as_str().unwrap_or(""), 40),
            ok: b["ok"].as_bool().unwrap_or(false),
            ms: b["ms"].as_u64().unwrap_or(0),
            detail: clip(b["detail"].as_str().unwrap_or(""), 160),
            error: clip(b["error"].as_str().unwrap_or(""), 200),
        });
        let n = s.activity.len();
        if n > MAX_ACTIVITY {
            s.activity.drain(..n - MAX_ACTIVITY);
        }
        save(s);
    });
    json!({ "ok": true })
}

pub fn clients(write: bool) -> Value {
    let now = now_ms();
    with(|s| {
        let mut v: Vec<&Client> = s.clients.iter().collect();
        v.sort_by_key(|c| std::cmp::Reverse(c.last_seen));
        json!({ "clients": v.iter().map(|c| {
            let alive = now.saturating_sub(c.last_seen) < ALIVE_MS;
            json!({ "id": c.id, "name": c.name, "version": c.version, "user": c.user, "registered": c.registered, "last_seen": c.last_seen, "calls": c.calls,
                "status": if c.signed_out { "signed_out" } else if alive { "connected" } else { "idle" },
                "access": if write { "write" } else { "read" } })
        }).collect::<Vec<_>>() })
    })
}

/// `signout` / `allow` / `remove` for one app.
pub fn client_action(id: &str, action: &str) -> Reply {
    with(|s| {
        let Some(i) = s.clients.iter().position(|c| c.id == id) else {
            return Err((StatusCode::NOT_FOUND, "no such app".into()));
        };
        match action {
            "signout" => s.clients[i].signed_out = true,
            "allow" => s.clients[i].signed_out = false,
            "remove" => {
                s.clients.remove(i);
            }
            _ => return Err(bad("unknown action")),
        }
        save(s);
        Ok(json!({ "ok": true }))
    })
}

pub fn activity(limit: usize, client: &str, tool: &str, only_errors: bool) -> Value {
    with(|s| {
        let rows: Vec<&Entry> = s
            .activity
            .iter()
            .rev()
            .filter(|e| {
                (client.is_empty() || e.client == client)
                    && (tool.is_empty() || e.tool == tool)
                    && (!only_errors || !e.ok)
            })
            .take(limit.clamp(1, MAX_ACTIVITY))
            .collect();
        json!({ "entries": rows, "total": s.activity.len(), "clients": s.clients.iter().map(|c| c.name.clone()).collect::<Vec<_>>() })
    })
}

pub fn clear_activity() -> Value {
    with(|s| {
        s.activity.clear();
        save(s);
    });
    json!({ "ok": true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_clip() {
        assert_eq!(slug("Claude Desktop"), "claude-desktop");
        assert_eq!(slug("  "), "unknown");
        assert_eq!(clip("a\n  b", 10), "a b");
        assert!(clip(&"x".repeat(50), 10).ends_with('…'));
    }

    #[test]
    fn tools_clients_and_activity() {
        assert_eq!(tools()["disabled"], json!([]));
        assert!(set_tool(&json!({ "name": "nope", "enabled": false })).is_err());
        set_tool(&json!({ "name": "query", "enabled": false })).unwrap();
        assert_eq!(
            gate(&json!({ "client": "Claude Desktop", "tool": "query" }))["allowed"],
            false
        );
        assert_eq!(
            gate(&json!({ "client": "Claude Desktop", "tool": "list_sites" }))["allowed"],
            true
        );
        set_tool(&json!({ "name": "query", "enabled": true })).unwrap();
        assert_eq!(
            gate(&json!({ "client": "Claude Desktop", "tool": "query" }))["allowed"],
            true
        );

        assert_eq!(
            hello(&json!({ "name": "Claude Desktop", "version": "1.2", "user": "hai@PC" }))["allowed"],
            true
        );
        let c = clients(false);
        assert_eq!(c["clients"][0]["status"], "connected");
        assert_eq!(c["clients"][0]["access"], "read");
        assert_eq!(clients(true)["clients"][0]["access"], "write");
        client_action("claude-desktop", "signout").unwrap();
        assert_eq!(
            hello(&json!({ "name": "Claude Desktop" }))["allowed"],
            false
        );
        assert_eq!(
            gate(&json!({ "client": "Claude Desktop", "tool": "list_sites" }))["allowed"],
            false
        );
        assert_eq!(clients(false)["clients"][0]["status"], "signed_out");
        client_action("claude-desktop", "allow").unwrap();
        assert_eq!(
            gate(&json!({ "client": "Claude Desktop", "tool": "list_sites" }))["allowed"],
            true
        );

        record(
            &json!({ "client": "Claude Desktop", "tool": "query", "ok": true, "ms": 12, "detail": "shop · SELECT 1" }),
        );
        record(
            &json!({ "client": "Claude Desktop", "tool": "describe_table", "ok": false, "error": "no table" }),
        );
        let a = activity(50, "", "", false);
        assert_eq!(a["entries"][0]["tool"], "describe_table");
        assert_eq!(
            activity(50, "", "", true)["entries"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            activity(50, "", "query", false)["entries"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(clients(false)["clients"][0]["calls"], 2);
        client_action("claude-desktop", "remove").unwrap();
        assert!(client_action("claude-desktop", "remove").is_err());
        clear_activity();
        assert_eq!(
            activity(50, "", "", false)["entries"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
    }
}
