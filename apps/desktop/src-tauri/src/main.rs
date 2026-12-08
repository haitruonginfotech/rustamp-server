// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! RUSTAMP Server desktop app. All logic lives in rustampd; this is a thin shell that
//! starts the daemon (detached, so it survives closing this window) and forwards calls to its control API.

use std::{
    path::PathBuf,
    process::{Command, Stdio},
};

use serde_json::{Value, json};

/// Look for a sibling binary next to this exe, then in the workspace target dirs (development).
fn find_bin(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    // Installed layout: bundle.resources puts the daemon/CLI in <install dir>\resources\.
    let mut cands = vec![dir.join(&file), dir.join("resources").join(&file)];
    for up in dir.ancestors().take(6) {
        cands.push(up.join("target").join("release").join(&file));
        cands.push(up.join("target").join("debug").join(&file));
    }
    cands.into_iter().find(|p| p.is_file())
}

#[cfg(windows)]
fn hide(c: &mut Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
}
#[cfg(not(windows))]
fn hide(_: &mut Command) {}

fn api(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    rustamp_core::control::call(method, path, body)
}

/// Start rustampd if it is not answering. Returns a status string for the UI.
#[tauri::command]
async fn ensure_daemon() -> Result<String, String> {
    let dir = rustamp_core::data_dir();
    if rustamp_core::control::is_up(&dir) {
        return Ok("running".into());
    }
    let bin = find_bin("rustampd").ok_or("rustampd(.exe) not found next to the app or in target/")?;
    let mut c = Command::new(&bin);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    hide(&mut c);
    c.spawn().map_err(|e| format!("cannot start {}: {e}", bin.display()))?;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if rustamp_core::control::is_up(&dir) {
            return Ok("started".into());
        }
    }
    Err("rustampd started but the control API did not answer (a port may be in use — see Port Doctor / run rustampd in a terminal to read the error)".into())
}

/// Graceful daemon stop (used before installing an update so the installer can replace the files).
#[tauri::command]
async fn stop_daemon() -> Result<(), String> {
    let dir = rustamp_core::data_dir();
    if !rustamp_core::control::is_up(&dir) {
        return Ok(());
    }
    api("POST", "/api/shutdown", None)?;
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if !rustamp_core::control::is_up(&dir) {
            return Ok(());
        }
    }
    Err("daemon did not stop in time".into())
}

#[tauri::command]
fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
async fn status() -> Result<Value, String> {
    api("GET", "/api/status", None)
}

#[tauri::command]
async fn doctor() -> Result<Value, String> {
    api("GET", "/api/doctor", None)
}

#[tauri::command]
async fn php_runtimes() -> Result<Value, String> {
    api("GET", "/api/php", None)
}

#[tauri::command]
async fn add_site(domain: String, kind: String, root: Option<String>, php_dir: Option<String>, port: Option<u16>) -> Result<Value, String> {
    api("POST", "/api/sites", Some(json!({ "domain": domain, "kind": kind, "root": root, "php_dir": php_dir, "port": port })))
}

#[tauri::command]
async fn remove_site(domain: String) -> Result<Value, String> {
    api("DELETE", &format!("/api/sites/{domain}"), None)
}

/// Open a site URL in the default browser. Only https://*.test URLs are accepted.
#[tauri::command]
async fn open_site(url: String) -> Result<(), String> {
    let host = url.strip_prefix("https://").and_then(|r| r.split(['/', ':']).next()).unwrap_or("");
    if !host.ends_with(".test") || host.contains(char::is_whitespace) || host.contains('&') {
        return Err("refusing to open a non-.test URL".into());
    }
    #[cfg(windows)]
    {
        Command::new("rundll32").args(["url.dll,FileProtocolHandler", &url]).spawn().map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open").arg(&url).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Trust the RUSTAMP CA for the current Windows user (certutil shows its own security prompt).
#[tauri::command]
async fn trust_ca() -> Result<String, String> {
    let ca = rustamp_core::data_dir().join("ca").join("ca.pem");
    if !ca.exists() {
        return Err("CA not created yet — start the daemon first".into());
    }
    if !cfg!(windows) {
        return Ok(format!("Import this file into your trust store manually: {}", ca.display()));
    }
    let mut c = Command::new("certutil");
    c.args(["-user", "-addstore", "Root"]).arg(&ca);
    hide(&mut c);
    let out = c.output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok("CA trusted for the current user".into()) } else { Err(String::from_utf8_lossy(&out.stdout).trim().to_string()) }
}

/// Run `rustamp hosts --apply` elevated. Windows shows a UAC prompt; nothing happens unless the user approves it.
#[tauri::command]
async fn apply_hosts() -> Result<String, String> {
    let cli = find_bin("rustamp").ok_or("rustamp(.exe) not found next to the app or in target/")?;
    if !cfg!(windows) {
        return Err("run `sudo rustamp hosts --apply` in a terminal".into());
    }
    let script = format!("Start-Process -FilePath '{}' -ArgumentList 'hosts','--apply' -Verb RunAs -Wait", cli.display().to_string().replace('\'', "''"));
    let mut c = Command::new("powershell");
    c.args(["-NoProfile", "-Command", &script]);
    hide(&mut c);
    let st = c.status().map_err(|e| e.to_string())?;
    if st.success() { Ok("hosts file updated (RUSTAMP block only)".into()) } else { Err("cancelled or failed (UAC declined?)".into()) }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            // Registered lazily and tolerant of a missing/placeholder public key, so development builds still start;
            // the UI reports "updates unavailable" in that case.
            let _ = app.handle().plugin(tauri_plugin_updater::Builder::new().build());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![ensure_daemon, stop_daemon, app_version, status, doctor, php_runtimes, add_site, remove_site, open_site, trust_ca, apply_hosts])
        .run(tauri::generate_context!())
        .expect("error while running RUSTAMP desktop");
}
