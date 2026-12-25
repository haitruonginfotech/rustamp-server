//! Node.js / Python apps that RUSTAMP starts and keeps alive; the gateway proxies the site's domain to their port.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{process::Command, sync::watch};

pub struct AppProc {
    _cancel: watch::Sender<bool>, // dropping stops the supervisor and kills the app
}

/// A sensible start command for a project folder, or None when nothing recognisable is there.
pub fn detect(root: &Path, runtime: &str, port: u16) -> Option<String> {
    match runtime {
        "nodejs" => {
            let pkg = std::fs::read_to_string(root.join("package.json"))
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
            if let Some(p) = &pkg {
                if p["scripts"]["start"].is_string() {
                    return Some("npm start".into());
                }
                if let Some(m) = p["main"].as_str().filter(|m| safe_arg(m)) {
                    return Some(format!("node {m}"));
                }
            }
            ["server.js", "app.js", "index.js", "main.js"]
                .iter()
                .find(|f| root.join(f).is_file())
                .map(|f| format!("node {f}"))
        }
        "python" => {
            if root.join("manage.py").is_file() {
                return Some(format!(
                    "python manage.py runserver 127.0.0.1:{port} --noreload"
                ));
            }
            ["app.py", "main.py", "server.py", "run.py"]
                .iter()
                .find(|f| root.join(f).is_file())
                .map(|f| format!("python {f}"))
        }
        _ => None,
    }
}

fn safe_arg(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 200
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/\\".contains(c))
        && !s.contains("..")
}

fn command(
    root: &Path,
    runtime_dir: Option<&Path>,
    cmd: &str,
    port: u16,
    log: Option<std::fs::File>,
) -> Command {
    let mut c;
    if cfg!(windows) {
        c = Command::new("cmd");
        c.arg("/C").arg(cmd);
    } else {
        c = Command::new("sh");
        c.arg("-c").arg(cmd);
    }
    if let Some(d) = runtime_dir {
        let mut paths = vec![d.to_path_buf(), d.join("Scripts"), d.join("bin")];
        if let Some(old) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&old));
        }
        if let Ok(p) = std::env::join_paths(paths) {
            c.env("PATH", p);
        }
    }
    c.env("PORT", port.to_string())
        .env("HOST", "127.0.0.1")
        .env("PYTHONUNBUFFERED", "1")
        .current_dir(root)
        .stdin(Stdio::null());
    match log.and_then(|f| f.try_clone().ok().map(|g| (f, g))) {
        Some((a, b)) => {
            c.stdout(Stdio::from(a)).stderr(Stdio::from(b));
        }
        None => {
            c.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    c.kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    #[cfg(unix)]
    c.process_group(0); // own group, so stopping the site also stops what the shell started
    c
}

/// `cmd /C npm start` leaves node running when only cmd.exe is killed, so kill the whole tree on Windows.
pub(crate) async fn kill_tree(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let mut k = Command::new("taskkill");
        k.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        k.creation_flags(0x0800_0000);
        let _ = k.status().await;
    }
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    let _ = child.kill().await;
}

pub fn spawn(
    root: PathBuf,
    runtime_dir: Option<PathBuf>,
    cmd: String,
    port: u16,
    log_path: PathBuf,
) -> AppProc {
    let (tx, mut rx) = watch::channel(false);
    tokio::spawn(async move {
        let mut delay = 1u64;
        loop {
            if let Some(p) = log_path.parent() {
                let _ = std::fs::create_dir_all(p);
            }
            let log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)
                .ok();
            let started = std::time::Instant::now();
            let Ok(mut child) = command(&root, runtime_dir.as_deref(), &cmd, port, log).spawn()
            else {
                tokio::time::sleep(Duration::from_secs(3)).await;
                if rx.has_changed().is_err() {
                    return;
                }
                continue;
            };
            tokio::select! {
                _ = child.wait() => {}
                _ = rx.changed() => { kill_tree(&mut child).await; return; }
            }
            // Crash loop: back off up to 15 s; a run that lasted a while resets it.
            delay = if started.elapsed() > Duration::from_secs(20) {
                1
            } else {
                (delay * 2).min(15)
            };
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(delay)) => {}
                _ = rx.changed() => return,
            }
        }
    });
    AppProc { _cancel: tx }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_commands() {
        let d = std::env::temp_dir().join(format!("apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(detect(&d, "nodejs", 5000), None);
        std::fs::write(d.join("index.js"), "").unwrap();
        assert_eq!(detect(&d, "nodejs", 5000).as_deref(), Some("node index.js"));
        std::fs::write(d.join("package.json"), r#"{"scripts":{"start":"x"}}"#).unwrap();
        assert_eq!(detect(&d, "nodejs", 5000).as_deref(), Some("npm start"));
        std::fs::write(d.join("manage.py"), "").unwrap();
        assert!(
            detect(&d, "python", 8001)
                .unwrap()
                .contains("127.0.0.1:8001")
        );
        assert_eq!(detect(&d, "ruby", 1), None);
    }
}
