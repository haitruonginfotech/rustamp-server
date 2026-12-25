//! One-click setup of the `rustamp mcp` server in the AI apps, so nobody has to copy JSON around.
//!  - Claude Desktop: merges an entry into claude_desktop_config.json (a backup is kept, other servers are untouched).
//!  - Claude Code: runs `claude mcp add --scope user`.
//!  - A `.mcpb` Desktop Extension (a zip with manifest.json + the CLI) that Claude Desktop installs by double click.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

const NAME: &str = "rustamp";
const TOOLS: [(&str, &str); 9] = [
    (
        "list_connections",
        "Databases it can use: this computer and saved remote ones",
    ),
    ("list_sites", "Websites served by RUSTAMP Server"),
    ("list_databases", "Databases with table count and size"),
    ("list_tables", "Tables of a database"),
    ("describe_table", "Columns, indexes and keys of a table"),
    ("find_in_schema", "Find tables or columns by name"),
    ("query", "Run a small read query with capped output"),
    (
        "import_sql",
        "Import a .sql file without reading it (needs changes allowed)",
    ),
    ("site_logs", "Recent logs of the apps and websites"),
];

// ---------- Claude Desktop ----------

fn env(k: &str) -> Option<PathBuf> {
    std::env::var_os(k)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Every claude_desktop_config.json that exists (classic install and the Store/MSIX one); the default place when none does.
pub fn desktop_configs() -> Vec<PathBuf> {
    if let Some(p) = env("RUSTAMP_CLAUDE_CONFIG") {
        return vec![p];
    }
    let mut all: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        if let Some(a) = env("APPDATA") {
            all.push(a.join("Claude").join("claude_desktop_config.json"));
        }
        if let Some(l) = env("LOCALAPPDATA")
            && let Ok(rd) = std::fs::read_dir(l.join("Packages"))
        {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with("Claude_") {
                    all.push(
                        e.path()
                            .join("LocalCache")
                            .join("Roaming")
                            .join("Claude")
                            .join("claude_desktop_config.json"),
                    );
                }
            }
        }
    } else if let Some(h) = env("HOME") {
        all.push(h.join("Library/Application Support/Claude/claude_desktop_config.json"));
        all.push(h.join(".config/Claude/claude_desktop_config.json"));
    }
    let existing: Vec<PathBuf> = all
        .iter()
        .filter(|p| p.is_file() || p.parent().is_some_and(|d| d.is_dir()))
        .cloned()
        .collect();
    if existing.is_empty() {
        all.into_iter().take(1).collect()
    } else {
        existing
    }
}

fn parse(text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err("the config file is not a JSON object".into()),
        Err(e) => Err(format!(
            "the config file is not valid JSON ({e}); nothing was changed"
        )),
    }
}

/// Adds or replaces the rustamp server, leaving everything else as it was.
pub fn merged(text: &str, command: &str) -> Result<String, String> {
    let mut root = parse(text)?;
    let servers = root.entry("mcpServers").or_insert_with(|| json!({}));
    let Some(servers) = servers.as_object_mut() else {
        return Err("mcpServers is not an object".into());
    };
    servers.insert(NAME.into(), json!({ "command": command, "args": ["mcp"] }));
    serde_json::to_string_pretty(&Value::Object(root)).map_err(|e| e.to_string())
}

pub fn without(text: &str) -> Result<String, String> {
    let mut root = parse(text)?;
    if let Some(s) = root.get_mut("mcpServers").and_then(Value::as_object_mut) {
        s.remove(NAME);
    }
    serde_json::to_string_pretty(&Value::Object(root)).map_err(|e| e.to_string())
}

/// (installed, points at this copy of the CLI)
fn entry_state(text: &str, command: &str) -> (bool, bool) {
    let Ok(root) = parse(text) else {
        return (false, false);
    };
    match root.get("mcpServers").and_then(|s| s.get(NAME)) {
        Some(e) => (
            true,
            e.get("command").and_then(Value::as_str) == Some(command),
        ),
        None => (false, false),
    }
}

fn write_with_backup(path: &Path, new: &str) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    if path.is_file() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let bak = path.with_file_name(format!(
            "{}.rustamp-backup-{stamp}",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("config")
        ));
        std::fs::copy(path, &bak).map_err(|e| format!("cannot back up {}: {e}", path.display()))?;
    }
    std::fs::write(path, new).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn desktop_status(cli: &Path) -> Value {
    let cmd = cli.to_string_lossy();
    let list: Vec<Value> = desktop_configs()
        .iter()
        .map(|p| {
            let text = std::fs::read_to_string(p).unwrap_or_default();
            let (installed, current) = entry_state(&text, &cmd);
            json!({ "path": p, "exists": p.is_file(), "installed": installed, "current": current })
        })
        .collect();
    json!({ "configs": list, "installed": list.iter().any(|c| c["installed"] == json!(true)), "current": list.iter().any(|c| c["current"] == json!(true)) })
}

pub fn desktop_apply(cli: &Path, remove: bool) -> Result<Vec<String>, String> {
    let cmd = cli.to_string_lossy().to_string();
    let mut done = vec![];
    for p in desktop_configs() {
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        if remove && !p.is_file() {
            continue;
        }
        let new = if remove {
            without(&text)?
        } else {
            merged(&text, &cmd)?
        };
        write_with_backup(&p, &new)?;
        done.push(p.display().to_string());
    }
    if done.is_empty() && remove {
        return Err("Claude Desktop has no config file here".into());
    }
    Ok(done)
}

// ---------- Claude Code ----------

async fn claude(args: &[&str]) -> Result<(bool, String), String> {
    let mut c = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", "claude"]);
        #[cfg(windows)]
        c.creation_flags(0x0800_0000);
        c
    } else {
        tokio::process::Command::new("claude")
    };
    c.args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(std::time::Duration::from_secs(30), c.output())
        .await
        .map_err(|_| "claude did not answer in 30 seconds".to_string())?
        .map_err(|e| format!("cannot run claude: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok((out.status.success(), text.trim().to_string()))
}

pub async fn code_status(cli: &Path) -> Value {
    match claude(&["mcp", "get", NAME]).await {
        Ok((true, text)) => {
            json!({ "available": true, "installed": true, "current": text.contains(&*cli.to_string_lossy()) })
        }
        Ok((false, text))
            if text.to_lowercase().contains("no mcp server")
                || text.to_lowercase().contains("not found") =>
        {
            json!({ "available": true, "installed": false, "current": false })
        }
        Ok((false, text)) => {
            json!({ "available": true, "installed": false, "current": false, "note": text })
        }
        Err(e) => json!({ "available": false, "installed": false, "current": false, "note": e }),
    }
}

pub async fn code_apply(cli: &Path, remove: bool) -> Result<(), String> {
    let _ = claude(&["mcp", "remove", NAME, "--scope", "user"]).await; // fine when it was not there yet
    if remove {
        return Ok(());
    }
    let (ok, text) = claude(&[
        "mcp",
        "add",
        "--scope",
        "user",
        NAME,
        "--",
        &cli.to_string_lossy(),
        "mcp",
    ])
    .await?;
    if ok { Ok(()) } else { Err(text) }
}

// ---------- .mcpb Desktop Extension ----------

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *t = c;
    }
    !data.iter().fold(!0u32, |c, &b| {
        table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8)
    })
}

/// A zip with stored (uncompressed) entries: enough for a bundle and needs no extra crate.
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let off = out.len() as u32;
        let crc = crc32(data);
        let (n, sz) = (name.as_bytes(), data.len() as u32);
        // fixed DOS date 1980-01-01 so the same input always makes the same file
        let head = |v: &mut Vec<u8>, central: bool| {
            v.extend(if central {
                [0x50, 0x4b, 0x01, 0x02]
            } else {
                [0x50, 0x4b, 0x03, 0x04]
            });
            if central {
                v.extend(20u16.to_le_bytes()); // made by
            }
            v.extend(20u16.to_le_bytes()); // needed
            v.extend(0x0800u16.to_le_bytes()); // utf-8 names
            v.extend(0u16.to_le_bytes()); // stored
            v.extend(0u16.to_le_bytes()); // time
            v.extend(0x0021u16.to_le_bytes()); // date
            v.extend(crc.to_le_bytes());
            v.extend(sz.to_le_bytes());
            v.extend(sz.to_le_bytes());
            v.extend((n.len() as u16).to_le_bytes());
            v.extend(0u16.to_le_bytes()); // extra
            if central {
                v.extend([0u8; 6]); // comment len, disk, internal attrs
                v.extend(0u32.to_le_bytes()); // external attrs
                v.extend(off.to_le_bytes());
            }
            v.extend(n);
        };
        head(&mut out, false);
        out.extend(*data);
        head(&mut central, true);
    }
    let (cd_off, cd_len) = (out.len() as u32, central.len() as u32);
    out.extend(central);
    out.extend([0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend(cd_len.to_le_bytes());
    out.extend(cd_off.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

pub fn manifest(exe_name: &str) -> Value {
    json!({
        "manifest_version": "0.2",
        "name": NAME,
        "display_name": "RUSTAMP Server",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Lets the assistant look into your local MySQL/MariaDB databases and website logs through RUSTAMP Server, without loading huge .sql files into the conversation.",
        "author": { "name": "Hai Truong IT" },
        "server": {
            "type": "binary",
            "entry_point": format!("server/{exe_name}"),
            "mcp_config": { "command": format!("${{__dirname}}/server/{exe_name}"), "args": ["mcp"] }
        },
        "tools": TOOLS.iter().map(|(n, d)| json!({ "name": n, "description": d })).collect::<Vec<_>>(),
        "compatibility": { "platforms": ["win32"] }
    })
}

/// Builds <data>/mcp/rustamp.mcpb from the CLI next to the daemon.
pub fn build_bundle(cli: &Path, dir: &Path) -> Result<(PathBuf, usize), String> {
    let exe = std::fs::read(cli).map_err(|e| format!("cannot read {}: {e}", cli.display()))?;
    let name = cli
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("rustamp.exe");
    let man = serde_json::to_vec_pretty(&manifest(name)).map_err(|e| e.to_string())?;
    let bytes = zip(&[("manifest.json", &man), (&format!("server/{name}"), &exe)]);
    let out = dir.join("mcp");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let file = out.join("rustamp.mcpb");
    std::fs::write(&file, &bytes).map_err(|e| e.to_string())?;
    Ok((file, bytes.len()))
}

/// Opens a file with its default app (Claude Desktop handles .mcpb).
pub fn open_file(p: &Path) -> Result<(), String> {
    let r = if cfg!(windows) {
        std::process::Command::new("explorer").arg(p).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(p).spawn()
    };
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_other_servers_and_remove_undoes() {
        let old = r#"{"theme":"dark","mcpServers":{"other":{"command":"x","args":[]}}}"#;
        let new = merged(old, "C:\\r\\rustamp.exe").unwrap();
        let v: Value = serde_json::from_str(&new).unwrap();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["mcpServers"]["rustamp"]["args"], json!(["mcp"]));
        assert_eq!(entry_state(&new, "C:\\r\\rustamp.exe"), (true, true));
        assert_eq!(entry_state(&new, "D:\\other.exe"), (true, false));
        let back: Value = serde_json::from_str(&without(&new).unwrap()).unwrap();
        assert!(back["mcpServers"].get("rustamp").is_none());
        assert_eq!(back["mcpServers"]["other"]["command"], "x");
        // empty file and missing mcpServers
        assert!(merged("", "x").unwrap().contains("rustamp"));
        assert!(merged("{}", "x").unwrap().contains("mcpServers"));
        // never overwrite a file we cannot read
        assert!(merged("{ not json", "x").is_err());
        assert!(merged(r#"{"mcpServers":[]}"#, "x").is_err());
    }

    #[test]
    fn crc_and_zip_layout() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let z = zip(&[("a.txt", b"hello"), ("d/b.bin", &[1, 2, 3])]);
        assert_eq!(&z[..4], b"PK\x03\x04");
        assert_eq!(&z[z.len() - 22..z.len() - 18], b"PK\x05\x06");
        let m = manifest("rustamp.exe");
        assert_eq!(
            m["server"]["mcp_config"]["command"],
            "${__dirname}/server/rustamp.exe"
        );
    }

    #[test]
    fn desktop_install_end_to_end_with_backup() {
        let dir = std::env::temp_dir().join(format!("rustamp-mi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("claude_desktop_config.json");
        std::fs::write(&cfg, r#"{"mcpServers":{"keep":{"command":"k"}}}"#).unwrap();
        // SAFETY: only this test sets the variable.
        unsafe { std::env::set_var("RUSTAMP_CLAUDE_CONFIG", &cfg) };
        let cli = dir.join("rustamp.exe");
        assert_eq!(desktop_status(&cli)["installed"], false);
        desktop_apply(&cli, false).unwrap();
        let st = desktop_status(&cli);
        assert_eq!(
            (st["installed"].clone(), st["current"].clone()),
            (json!(true), json!(true))
        );
        assert!(
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().contains("rustamp-backup"))
        );
        desktop_apply(&cli, true).unwrap();
        assert_eq!(desktop_status(&cli)["installed"], false);
        assert!(std::fs::read_to_string(&cfg).unwrap().contains("keep"));
        // bundle
        std::fs::write(&cli, b"MZ fake exe").unwrap();
        let (f, n) = build_bundle(&cli, &dir).unwrap();
        assert!(n > 100 && f.is_file());
        std::fs::copy(&f, std::env::temp_dir().join("rustamp-test.mcpb")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
