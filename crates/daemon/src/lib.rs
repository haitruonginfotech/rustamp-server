//! rustampd: runs the gateway, supervises PHP workers and exposes a token-protected control API on loopback.

pub mod api;
pub mod appinstall;
pub mod apps;
pub mod composer;
pub mod cron;
pub mod dbimport;
pub mod dbman;
pub mod dbtools;
pub mod doctor;
pub mod logapi;
pub mod mailman;
pub mod mcpapi;
pub mod mcpinstall;
pub mod mcpstate;
pub mod php;
pub mod phpman;
pub mod pmaman;
pub mod resources;
pub mod secret;
pub mod shot;
pub mod smtpprobe;
pub mod sqlbackup;
pub mod stack;
pub mod state;
pub mod toolman;
pub mod webserver;
pub mod wpman;

pub use state::Daemon;

use std::{path::Path, sync::Arc};

use tokio::net::TcpListener;

/// Windows: stop other processes from binding the same port (SO_EXCLUSIVEADDRUSE = !SO_REUSEADDR).
/// socket2 has no wrapper for it, so call setsockopt directly (ws2_32 is already linked by std).
#[cfg(windows)]
fn set_exclusive_addr_use(s: &socket2::Socket) -> std::io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn setsockopt(s: usize, level: i32, optname: i32, optval: *const u8, optlen: i32) -> i32;
    }
    const SOL_SOCKET: i32 = 0xffff;
    const SO_EXCLUSIVEADDRUSE: i32 = !0x0004; // (int)(~SO_REUSEADDR)
    let on: u32 = 1;
    // SAFETY: valid socket handle owned by `s`; optval points to a live u32 of the stated length.
    let r = unsafe {
        setsockopt(
            s.as_raw_socket() as usize,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            &on as *const u32 as *const u8,
            4,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Bind a loopback listener; on Windows other processes cannot share the port (SO_EXCLUSIVEADDRUSE).
pub fn bind_loopback(port: u16) -> std::io::Result<TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    let addr: std::net::SocketAddr = ([127, 0, 0, 1], port).into();
    let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    #[cfg(windows)]
    set_exclusive_addr_use(&s)?;
    #[cfg(not(windows))]
    s.set_reuse_address(true)?;
    s.bind(&addr.into())?;
    s.listen(1024)?;
    s.set_nonblocking(true)?;
    TcpListener::from_std(s.into())
}

/// A started daemon. Dropping it does NOT stop the tasks; abort the handles to stop.
pub struct Running {
    pub daemon: Arc<Daemon>,
    pub tasks: Vec<tokio::task::JoinHandle<()>>,
}

pub async fn start(dir: &Path) -> Result<Running, Box<dyn std::error::Error>> {
    let cfg = rustamp_core::load(dir)?;
    let (http, https, control) = (cfg.http_port, cfg.https_port, cfg.control_port);
    rustamp_core::logs::set_dir(cfg.logs_dir());
    rustamp_core::logs::info(
        "system",
        "",
        &format!(
            "RUSTAMP daemon {} starting (data folder {})",
            env!("CARGO_PKG_VERSION"),
            dir.display()
        ),
    );
    let daemon = Arc::new(Daemon::new(dir, cfg)?);
    // Lets `rustamp mcp` find this daemon even when that CLI lives somewhere else (e.g. inside an AI app extension).
    if let Ok(me) = std::env::current_exe() {
        let _ = std::fs::write(dir.join("rustampd.path"), me.to_string_lossy().as_bytes());
    }

    let describe = |port: u16, what: &str| {
        let who = doctor::report(&[(port, what)], std::process::id());
        let holders: Vec<String> = who
            .iter()
            .flat_map(|r| {
                r.holders.iter().map(|h| {
                    format!(
                        "{} (PID {})",
                        h.process,
                        h.pid.map(|p| p.to_string()).unwrap_or("?".into())
                    )
                })
            })
            .collect();
        rustamp_core::diag::diag(
            &format!("RUSTAMP cannot listen on 127.0.0.1:{port} ({what})"),
            &format!(
                "another program already uses that port: {}",
                if holders.is_empty() {
                    "unknown".into()
                } else {
                    holders.join(", ")
                }
            ),
            "close that program, or choose another port in Settings",
        )
    };
    let https_l = bind_loopback(https).map_err(|e| format!("{}: {e}", describe(https, "HTTPS")))?;
    let http_l = bind_loopback(http).map_err(|e| format!("{}: {e}", describe(http, "HTTP")))?;
    let ctl_l =
        bind_loopback(control).map_err(|e| format!("{}: {e}", describe(control, "control API")))?;

    // Every PHP gets the CA bundle (curl.cainfo / openssl.cafile) before any worker starts, so https:// calls from PHP verify.
    {
        let c = daemon.config().await;
        for i in phpman::installed(&c.bin_dir("php"), None) {
            let _ = phpman::ensure_ini(&i.dir);
        }
    }
    daemon.reconcile().await;
    // Like Laragon: sites are not served until the database and mail (when enabled) are up, so a page never meets a
    // database that is still starting. The web server and PHP workers are already running after `reconcile`.
    daemon.router().set_starting(true);
    spawn_gateway(&daemon, http_l, https_l, https);
    let tasks = vec![
        tokio::spawn(api::serve(ctl_l, daemon.clone())),
        {
            let d = daemon.clone();
            tokio::spawn(async move {
                let started = std::time::Instant::now();
                let _ = tokio::time::timeout(std::time::Duration::from_secs(180), async {
                    tokio::join!(autostart_db(&d), mailman::autostart(&d));
                })
                .await;
                d.router().set_starting(false);
                rustamp_core::logs::info(
                    "system",
                    "",
                    &format!(
                        "all enabled services are up ({} s)",
                        started.elapsed().as_secs()
                    ),
                );
            })
        },
        tokio::spawn(cron::scheduler(daemon.clone())),
    ];
    Ok(Running { daemon, tasks })
}

/// Starts the database server when the app starts. If its port is held by another program (LocalWP, XAMPP, a system
/// MySQL...) the port moves to the first free one from 3307 up, is saved, and phpMyAdmin / Adminer / AdminNeo /
/// WordPress configs follow it.
pub async fn autostart_db(d: &Arc<Daemon>) {
    let mut cfg = d.config().await;
    let Some(e) = dbman::pick(&cfg, None) else {
        return;
    };
    let mut g = d.db.lock().await;
    if g.as_mut().map(|r| r.alive()).unwrap_or(false) {
        return;
    }
    let mut moved = false;
    if bind_loopback(cfg.db_port).is_err() {
        let taken = [cfg.http_port, cfg.https_port, cfg.control_port, cfg.db_port];
        let Some(p) = (rustamp_core::FALLBACK_DB_PORT..rustamp_core::FALLBACK_DB_PORT + 30)
            .find(|p| !taken.contains(p) && bind_loopback(*p).is_ok())
        else {
            eprintln!(
                "database: port {} is busy and no free port was found nearby",
                cfg.db_port
            );
            rustamp_core::logs::error(
                "database",
                "",
                &format!(
                    "port {} is busy and no free port was found nearby",
                    cfg.db_port
                ),
            );
            return;
        };
        eprintln!("database: port {} is busy, using {p} instead", cfg.db_port);
        rustamp_core::logs::warn(
            "database",
            "",
            &format!("port {} is busy, using {p} instead", cfg.db_port),
        );
        if d.mutate(|c| {
            c.db_port = p;
            Ok(())
        })
        .await
        .is_err()
        {
            return;
        }
        cfg.db_port = p;
        moved = true;
    }
    if cfg.ensure_layout().is_err() {
        return;
    }
    match dbman::start(&cfg, &e).await {
        Ok(r) => {
            *g = Some(r);
            drop(g);
            let key = e.key();
            let _ = d
                .mutate(|c| {
                    c.db_engine = Some(key.clone());
                    Ok(())
                })
                .await;
            if moved {
                d.sync_account().await;
            }
        }
        Err(x) => {
            eprintln!("database: could not start automatically: {x}");
            rustamp_core::logs::error(
                "database",
                "",
                &format!("could not start automatically: {x}"),
            );
        }
    }
}

fn spawn_gateway(daemon: &Arc<Daemon>, http_l: TcpListener, https_l: TcpListener, https: u16) {
    let a = tokio::spawn(rustamp_gateway::serve_https(
        https_l,
        daemon.tls_config(),
        daemon.router(),
    ))
    .abort_handle();
    let b = tokio::spawn(rustamp_gateway::serve_http_redirect(
        http_l,
        https,
        daemon.router(),
    ))
    .abort_handle();
    *daemon.gateway.lock().unwrap() = vec![a, b];
}

/// Moves the HTTP/HTTPS listeners to new ports without restarting. If the new ports cannot be taken the old ones are
/// restored and the error says who holds the port.
pub async fn rebind_gateway(daemon: &Arc<Daemon>, http: u16, https: u16) -> Result<(), String> {
    let old = daemon.config().await;
    for h in daemon.gateway.lock().unwrap().drain(..) {
        h.abort();
    }
    // An aborted task releases its listener when the runtime drops it; give it a moment.
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let try_bind = |http: u16, https: u16| -> Result<(TcpListener, TcpListener), String> {
        let hs = bind_loopback(https).map_err(|e| port_error(https, "HTTPS", &e))?;
        let hp = bind_loopback(http).map_err(|e| port_error(http, "HTTP", &e))?;
        Ok((hp, hs))
    };
    match try_bind(http, https) {
        Ok((hp, hs)) => {
            spawn_gateway(daemon, hp, hs, https);
            Ok(())
        }
        Err(e) => {
            if let Ok((hp, hs)) = try_bind(old.http_port, old.https_port) {
                spawn_gateway(daemon, hp, hs, old.https_port);
            }
            Err(e)
        }
    }
}

/// Who holds `port` right now, for messages.
pub fn port_holders(port: u16) -> Vec<String> {
    doctor::report(&[(port, "check")], std::process::id())
        .iter()
        .flat_map(|r| {
            r.holders.iter().map(|h| {
                format!(
                    "{} (PID {})",
                    h.process,
                    h.pid.map(|p| p.to_string()).unwrap_or("?".into())
                )
            })
        })
        .collect()
}

fn port_error(port: u16, what: &str, e: &std::io::Error) -> String {
    let h = port_holders(port);
    format!(
        "port {port} ({what}) is not free: {}{e}",
        if h.is_empty() {
            String::new()
        } else {
            format!("held by {}; ", h.join(", "))
        }
    )
}

/// Run until Ctrl-C.
pub async fn run(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let r = start(dir).await?;
    let c = r.daemon.config().await;
    eprintln!(
        "rustampd {} — data dir {}",
        env!("CARGO_PKG_VERSION"),
        dir.display()
    );
    eprintln!(
        "  HTTPS  https://<site>.local:{}   HTTP redirect :{}   control 127.0.0.1:{}",
        c.https_port, c.http_port, c.control_port
    );
    eprintln!("  CA certificate: {}", r.daemon.ca_pem_path().display());
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = r.daemon.shutdown.notified() => {}
    }
    eprintln!("shutting down");
    rustamp_core::logs::info("system", "", "RUSTAMP daemon shutting down");
    tokio::time::sleep(std::time::Duration::from_millis(200)).await; // let the API reply flush
    for t in &r.tasks {
        t.abort();
    }
    mailman::stop(&r.daemon).await;
    if let Some(db) = r.daemon.db.lock().await.take() {
        db.stop().await; // clean shutdown so the next start needs no crash recovery
    }
    drop(r); // drops PHP workers → supervisors kill their php-cgi children
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    Ok(())
}
