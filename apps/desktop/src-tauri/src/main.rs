// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! RUSTAMP Server desktop app. All logic lives in rustampd; this is a thin shell that
//! starts the daemon (detached, so it survives closing this window) and forwards calls to its control API.

use std::{
    path::PathBuf,
    process::{Command, Stdio},
};

use serde_json::{Value, json};
use tauri::{
    Manager, RunEvent, WindowEvent,
    menu::MenuBuilder,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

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
        // A daemon left running from an older install lacks newer endpoints: restart it (sites come back up with it).
        let level = api("GET", "/api/status", None).ok().and_then(|v| v["api"].as_u64()).unwrap_or(0);
        if level >= rustamp_core::control::API_LEVEL {
            return Ok("running".into());
        }
        stop_daemon().await?;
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
async fn ports() -> Result<Value, String> {
    api("GET", "/api/ports", None)
}

#[tauri::command]
async fn php_runtimes() -> Result<Value, String> {
    api("GET", "/api/php", None)
}

/// Generic passthrough to the control API for the UI (PHP manager, settings, sites). Only `/api/...` paths.
#[tauri::command]
async fn api_call(method: String, path: String, body: Option<Value>) -> Result<Value, String> {
    let bad = |c: char| c.is_whitespace() || c.is_control();
    if !path.starts_with("/api/") || path.contains("..") || path.contains(bad) {
        return Err("bad api path".into());
    }
    if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "DELETE") {
        return Err("bad method".into());
    }
    // Blocking socket I/O (the release list can take a while): keep it off the async runtime threads.
    tauri::async_runtime::spawn_blocking(move || api(&method, &path, body)).await.map_err(|e| e.to_string())?
}

/// Native folder picker (Windows common item dialog, in-process, owned by the app window so it always opens in front).
/// Returns the chosen folder, or null if the dialog was cancelled.
#[cfg(windows)]
#[tauri::command]
async fn pick_folder(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    let picked = rfd::AsyncFileDialog::new().set_parent(&window).set_title("Choose a folder").pick_folder().await;
    Ok(picked.map(|f| f.path().to_string_lossy().to_string()))
}

#[cfg(not(windows))]
#[tauri::command]
async fn pick_folder() -> Result<Option<String>, String> {
    Err("The folder picker is only available on Windows. Type the path instead.".into())
}

/// Native file picker for a .sql dump (same in-process dialog as the folder picker). null = cancelled.
#[cfg(windows)]
#[tauri::command]
async fn pick_sql(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    let picked = rfd::AsyncFileDialog::new().set_parent(&window).set_title("Choose a .sql file").add_filter("SQL dump", &["sql"]).pick_file().await;
    Ok(picked.map(|f| f.path().to_string_lossy().to_string()))
}

#[cfg(not(windows))]
#[tauri::command]
async fn pick_sql() -> Result<Option<String>, String> {
    Err("The file picker is only available on Windows. Type the path instead.".into())
}

/// Show a folder in the file manager. Only existing directories are accepted.
#[tauri::command]
async fn open_folder(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    if !p.is_dir() {
        return Err(format!("{path} does not exist yet"));
    }
    #[cfg(windows)]
    {
        Command::new("explorer").arg(&p).spawn().map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open").arg(&p).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn add_site(domain: String, kind: String, root: Option<String>, php_dir: Option<String>, port: Option<u16>) -> Result<Value, String> {
    api("POST", "/api/sites", Some(json!({ "domain": domain, "kind": kind, "root": root, "php_dir": php_dir, "port": port })))
}

#[tauri::command]
async fn remove_site(domain: String) -> Result<Value, String> {
    api("DELETE", &format!("/api/sites/{domain}"), None)
}

/// Where `open_site` may point: https://*.local and older https://*.test (your sites), http(s)://localhost or 127.0.0.1 with any port (the database
/// tools at localhost/phpmyadmin), and the official sites of the tools RUSTAMP updates.
fn url_allowed(url: &str) -> bool {
    if url.len() > 2000 || url.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '^' | '`' | '|')) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    if auth.contains('@') {
        return false;
    }
    let host = auth.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty()).map(|(h, _)| h).unwrap_or(auth);
    match scheme {
        "https" if (host.ends_with(".local") && host.len() > 6) || (host.ends_with(".test") && host.len() > 5) => true,
        "http" | "https" if host == "localhost" || host == "127.0.0.1" => true,
        "https" => ["www.phpmyadmin.net", "www.adminer.org", "www.adminneo.org", "mailpit.axllent.org"].contains(&host) && auth == host,
        _ => false,
    }
}

/// Open a URL in the default browser (see `url_allowed`).
#[tauri::command]
async fn open_site(url: String) -> Result<(), String> {
    if !url_allowed(&url) {
        return Err("refusing to open this address: only your .local (or older .test) sites, localhost tools and the official tool websites are allowed".into());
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

/// Put the RUSTAMP CA in the current user's trusted roots (Windows shows its own one-time security prompt).
#[cfg(windows)]
fn add_ca(ca: &std::path::Path) -> Result<(), String> {
    let mut c = Command::new("certutil");
    c.args(["-user", "-addstore", "Root"]).arg(ca);
    hide(&mut c);
    let out = c.output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stdout).trim().to_string()) }
}

/// Trust the RUSTAMP CA for the current Windows user (certutil shows its own security prompt).
#[tauri::command]
async fn trust_ca() -> Result<String, String> {
    let ca = rustamp_core::data_dir().join("ca").join("ca.pem");
    if !ca.exists() {
        return Err("CA not created yet — start the daemon first".into());
    }
    #[cfg(windows)]
    {
        add_ca(&ca)?;
        return Ok("CA trusted for the current user".into());
    }
    #[cfg(not(windows))]
    Ok(format!("Import this file into your trust store manually: {}", ca.display()))
}

/// Make sure the CA that signs the sites is trusted, without the user having to find a button: checks the user's
/// trusted roots for this exact certificate and adds it when missing (older RUSTAMP CAs are removed). Returns
/// "trusted" (already fine), "added" (just installed) or "manual" (not Windows).
#[tauri::command]
async fn ensure_trust() -> Result<String, String> {
    let ca = rustamp_core::data_dir().join("ca").join("ca.pem");
    if !ca.exists() {
        return Err("CA not created yet".into());
    }
    #[cfg(not(windows))]
    {
        return Ok("manual".into());
    }
    #[cfg(windows)]
    tauri::async_runtime::spawn_blocking(move || {
        let path = ca.display().to_string().replace('\'', "''");
        let check = format!("$c = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2 '{path}'; if (Test-Path ('Cert:\\CurrentUser\\Root\\' + $c.Thumbprint)) {{ 'trusted' }} else {{ 'missing' }}");
        let mut p = Command::new("powershell");
        p.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &check]);
        hide(&mut p);
        let out = p.output().map_err(|e| e.to_string())?;
        if String::from_utf8_lossy(&out.stdout).trim() == "trusted" {
            return Ok("trusted".to_string());
        }
        add_ca(&ca)?;
        let clean = format!("$t = (New-Object System.Security.Cryptography.X509Certificates.X509Certificate2 '{path}').Thumbprint; Get-ChildItem Cert:\\CurrentUser\\Root | Where-Object {{ $_.Subject -like '*RUSTAMP Local Development CA*' -and $_.Thumbprint -ne $t }} | Remove-Item -ErrorAction SilentlyContinue");
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &clean]);
        hide(&mut c);
        let _ = c.output();
        Ok("added".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Domains of every site, read without elevation (`rustamp hosts` prints the managed block). Passed on explicitly so an
/// elevated run never depends on which Windows profile (and therefore which data folder) it starts in.
fn site_domains(cli: &std::path::Path) -> Vec<String> {
    let mut c = Command::new(cli);
    c.arg("hosts");
    hide(&mut c);
    let out = c.output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let mut v: Vec<String> = out.lines().filter_map(|l| l.strip_prefix("127.0.0.1 ")).map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).collect();
    v.dedup();
    v
}

fn hosts_ok(cli: &std::path::Path, domains: &str) -> bool {
    let mut chk = Command::new(cli);
    chk.args(["hosts", "--check", "--domains", domains]);
    hide(&mut chk);
    chk.status().map(|s| s.success()).unwrap_or(false)
}

/// Update the hosts file. First without elevation (works once the user has been granted write access to that one file);
/// otherwise one UAC prompt that writes the file AND grants that access, so every later site is added silently.
#[tauri::command]
async fn apply_hosts(only_if_needed: Option<bool>) -> Result<String, String> {
    let cli = find_bin("rustamp").ok_or("rustamp(.exe) not found next to the app or in target/")?;
    if !cfg!(windows) {
        return Err("run `sudo rustamp hosts --apply` in a terminal".into());
    }
    let cli2 = cli.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let cli = cli2;
        let domains = site_domains(&cli).join(",");
        if hosts_ok(&cli, &domains) {
            return Ok("hosts file already up to date".into());
        }
        let _ = only_if_needed;
        // 1) Silent attempt: succeeds when this user may already write the hosts file.
        let mut quiet = Command::new(&cli);
        quiet.args(["hosts", "--apply", "--domains", &domains]);
        hide(&mut quiet);
        if quiet.output().map(|o| o.status.success()).unwrap_or(false) && hosts_ok(&cli, &domains) {
            return Ok("hosts file updated".into());
        }
        // 2) Elevated run. Its output goes to a log in ProgramData (the same place for every Windows account, unlike %TEMP%,
        //    which differs when UAC asks for another administrator's credentials).
        let dir = std::path::PathBuf::from(std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into())).join("RUSTAMP");
        let _ = std::fs::create_dir_all(&dir);
        let log = dir.join("hosts.log");
        let _ = std::fs::remove_file(&log);
        let me = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
        let q = |p: &std::path::Path| p.display().to_string().replace('\'', "''");
        let inner = format!(
            "& '{}' hosts --apply --domains '{}' --grant '{}' *> '{}'; exit $LASTEXITCODE",
            q(&cli),
            domains.replace('\'', "''"),
            me.replace('\'', "''"),
            q(&log)
        );
        let script = format!(
            "$p = Start-Process -FilePath powershell -ArgumentList '-NoProfile','-EncodedCommand','{}' -Verb RunAs -Wait -PassThru -WindowStyle Hidden; exit $p.ExitCode",
            ps_encoded(&inner)
        );
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", &script]);
        hide(&mut c);
        let st = c.status().map_err(|e| e.to_string())?;
        let out = std::fs::read_to_string(&log).unwrap_or_default();
        let out = out.trim().to_string();
        if !st.success() {
            return Err(if out.is_empty() { "cancelled or failed (UAC declined?)".into() } else { format!("failed: {out}") });
        }
        // Trust but verify: read the file again (no elevation needed) and make sure every site is really listed now.
        if hosts_ok(&cli, &domains) {
            Ok("hosts file updated (RUSTAMP block only); later changes need no prompt".into())
        } else {
            // Say which sites are still missing, and what the elevated step printed (empty output usually means UAC was cancelled
            // or security software blocked the write).
            let hosts_txt = std::fs::read_to_string(std::path::PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join(r"System32\drivers\etc\hosts")).unwrap_or_default();
            let missing: Vec<&str> = domains.split(',').filter(|d| !d.is_empty() && !hosts_txt.contains(&format!("127.0.0.1 {d}"))).collect();
            let why = if out.is_empty() { "the elevated step printed nothing (UAC cancelled, or antivirus blocked the hosts file?)".to_string() } else { out };
            // Never leave the user stuck: the exact command to paste into an Administrator PowerShell.
            let cmd = format!("& \"{}\" hosts --apply --domains \"{}\"", cli.display(), domains);
            Err(format!("the elevated step ran but the hosts file still does not list every site (missing: {}): {why}. Run this in an Administrator PowerShell: {cmd}", if missing.is_empty() { "block differs".to_string() } else { missing.join(", ") }))
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// UTF-16LE + base64, the form `powershell -EncodedCommand` expects (avoids every quoting problem).
fn ps_encoded(script: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let mut out = String::new();
    for ch in bytes.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if ch.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if ch.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn main() {
    tauri::Builder::default()
        // Must be first: a second launch just brings the existing window (and tray icon) forward.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            // Registered lazily and tolerant of a missing/placeholder public key, so development builds still start;
            // the UI reports "updates unavailable" in that case.
            let _ = app.handle().plugin(tauri_plugin_updater::Builder::new().build());

            // System tray: closing the window only hides it; the tray menu is how you quit for real.
            let menu = MenuBuilder::new(app)
                .text("open", "Open RUSTAMP Server")
                .separator()
                .text("quit_app", "Quit app (sites keep running)")
                .text("quit_all", "Quit and stop all sites")
                .build()?;
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip("RUSTAMP Server")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "open" => show_main(app),
                    "quit_app" => app.exit(0),
                    "quit_all" => {
                        let app = app.clone();
                        std::thread::spawn(move || {
                            let _ = tauri::async_runtime::block_on(stop_daemon());
                            app.exit(0);
                        });
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![ensure_daemon, stop_daemon, app_version, status, doctor, ports, php_runtimes, api_call, pick_folder, pick_sql, open_folder, add_site, remove_site, open_site, trust_ca, ensure_trust, apply_hosts])
        .build(tauri::generate_context!())
        .expect("error while building RUSTAMP desktop")
        .run(|_app, event| {
            // Dev builds (cargo tauri dev) always stop the daemon on exit: a daemon left running keeps its exe
            // (and the files cargo wants to rewrite) locked on Windows -> "os error 32" on the next build.
            // Release builds keep the "Quit app (sites keep running)" behaviour.
            if cfg!(debug_assertions) && matches!(event, RunEvent::Exit) {
                let _ = tauri::async_runtime::block_on(stop_daemon());
            }
        });
}

#[cfg(test)]
mod url_tests {
    use super::url_allowed;
    #[test]
    fn only_local_and_official_addresses() {
        for ok in ["https://shop.test", "https://shop.test:8444/wp-admin/", "http://localhost/phpmyadmin/", "http://localhost:8081/adminer/rustamp-login.php?rustamp-login=1", "http://127.0.0.1:8081/x?a=1&b=2", "https://www.phpmyadmin.net/"] {
            assert!(url_allowed(ok), "{ok}");
        }
        for bad in ["https://evil.com/", "http://shop.test/", "https://localhost.evil.com/", "http://localhost@evil.com/", "https://www.adminer.org.evil.com/", "file:///c:/windows", "javascript:alert(1)", "http://localhost/a b", "https://.test/", "http://localhost/\"x"] {
            assert!(!url_allowed(bad), "{bad}");
        }
    }
}
