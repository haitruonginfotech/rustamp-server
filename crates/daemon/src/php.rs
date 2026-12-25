//! PHP runtime discovery (read-only) and php-cgi worker supervision.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use rustamp_gateway::FcgiPool;
use serde::Serialize;
use tokio::{process::Command, sync::watch};

pub fn php_cgi_name() -> &'static str {
    if cfg!(windows) {
        "php-cgi.exe"
    } else {
        "php-cgi"
    }
}

#[derive(Debug, Serialize, Clone)]
pub struct PhpRuntime {
    pub dir: PathBuf,
    /// Top-level folder of the build (what "Move to RUSTAMP" moves). Equals `dir` for Laragon, the parent build folder for LocalWP.
    pub build: PathBuf,
    pub origin: String,
}

/// Look for directories containing php-cgi under well-known parents. Only lists; never modifies.
pub fn discover(extra_roots: &[PathBuf]) -> Vec<PhpRuntime> {
    let mut roots: Vec<(PathBuf, &str)> = vec![];
    for d in ["C", "D", "E"] {
        roots.push((PathBuf::from(format!("{d}:\\laragon\\bin\\php")), "Laragon"));
    }
    if let Some(a) = std::env::var_os("APPDATA") {
        roots.push((
            PathBuf::from(a).join("Local").join("lightning-services"),
            "LocalWP",
        ));
    }
    for r in extra_roots {
        roots.push((r.clone(), "custom"));
    }
    let mut out = vec![];
    for (root, origin) in roots {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            // Laragon: <root>/php-8.x/php-cgi.exe ; Local: <root>/php-8.x/bin/win32/php-cgi.exe
            for cand in [p.clone(), p.join("bin").join("win32"), p.join("bin")] {
                if cand.join(php_cgi_name()).is_file() {
                    out.push(PhpRuntime {
                        dir: cand,
                        build: p.clone(),
                        origin: origin.to_string(),
                    });
                    break;
                }
            }
        }
    }
    out
}

/// Pick `n` free loopback ports in 10000–19999 (outside Windows' dynamic range).
/// A port is only probed, not held, so two callers could be handed the same one before either binds it
/// (an Apache site and a php-cgi worker, say). The shared cursor makes every call continue where the last stopped.
pub fn free_ports(n: usize) -> Vec<u16> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let mut v = vec![];
    let mut tried = 0;
    while v.len() < n && tried < 10000 {
        let c = NEXT.fetch_add(1, Ordering::Relaxed);
        let c = if c == 0 {
            10000 + std::process::id() % 7000
        } else {
            c
        };
        let p = 10000 + (c - 10000) % 10000;
        NEXT.store(p + 1, Ordering::Relaxed);
        tried += 1;
        if std::net::TcpListener::bind(("127.0.0.1", p as u16)).is_ok() {
            v.push(p as u16);
        }
    }
    v
}

pub struct PhpWorkers {
    pub pool: Arc<FcgiPool>,
    /// Extra `-d name=value` settings these workers were started with (where this site's mail goes).
    pub extra: Vec<String>,
    _cancel: watch::Sender<bool>, // dropping stops the supervisors and kills the children
}

fn command(php_dir: &Path, port: u16, extra: &[String]) -> Command {
    let mut c = Command::new(php_dir.join(php_cgi_name()));
    c.arg("-b").arg(format!("127.0.0.1:{port}"));
    let ini = php_dir.join("php.ini");
    if ini.is_file() {
        c.arg("-c").arg(php_dir);
    }
    for e in extra {
        c.arg("-d").arg(e);
    }
    c.current_dir(php_dir)
        .env("PHP_FCGI_MAX_REQUESTS", "10000")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}

/// Start `n` php-cgi workers and wait (up to 5 s) until they accept connections.
pub async fn spawn_workers(
    php_dir: &Path,
    n: usize,
    extra: &[String],
) -> Result<PhpWorkers, String> {
    if !php_dir.join(php_cgi_name()).is_file() {
        return Err(format!(
            "{} not found in {}",
            php_cgi_name(),
            php_dir.display()
        ));
    }
    let ports = free_ports(n);
    let (tx, rx) = watch::channel(false);
    for port in &ports {
        let (dir, port, mut rx, extra) = (php_dir.to_path_buf(), *port, rx.clone(), extra.to_vec());
        tokio::spawn(async move {
            loop {
                let Ok(mut child) = command(&dir, port, &extra).spawn() else {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    if rx.has_changed().is_err() {
                        return;
                    }
                    continue;
                };
                tokio::select! {
                    _ = child.wait() => { rustamp_core::logs::warn("php", "", &format!("php-cgi on port {port} exited, restarting it")); } // crashed or recycled → restart
                    _ = rx.changed() => { let _ = child.kill().await; return; }
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        });
    }
    let addrs: Vec<SocketAddr> = ports
        .iter()
        .map(|p| SocketAddr::from(([127, 0, 0, 1], *p)))
        .collect();
    for a in &addrs {
        for _ in 0..50 {
            if tokio::net::TcpStream::connect(a).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    Ok(PhpWorkers {
        pool: Arc::new(FcgiPool::new(addrs)),
        extra: extra.to_vec(),
        _cancel: tx,
    })
}

#[cfg(test)]
mod port_tests {
    #[test]
    fn ports_are_never_handed_out_twice() {
        let a = super::free_ports(5);
        let b = super::free_ports(5);
        let mut all: Vec<u16> = a.into_iter().chain(b).collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n);
    }
}
