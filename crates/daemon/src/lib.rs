//! rustampd: runs the gateway, supervises PHP workers and exposes a token-protected control API on loopback.

pub mod api;
pub mod doctor;
pub mod php;
pub mod state;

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
    let r = unsafe { setsockopt(s.as_raw_socket() as usize, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, &on as *const u32 as *const u8, 4) };
    if r == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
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
    let daemon = Arc::new(Daemon::new(dir, cfg)?);

    let describe = |port: u16, what: &str| {
        let who = doctor::report(&[(port, what)], std::process::id());
        let holders: Vec<String> = who
            .iter()
            .flat_map(|r| r.holders.iter().map(|h| format!("{} (PID {})", h.process, h.pid.map(|p| p.to_string()).unwrap_or("?".into()))))
            .collect();
        format!("cannot listen on 127.0.0.1:{port} ({what}); held by: {}", if holders.is_empty() { "unknown".into() } else { holders.join(", ") })
    };
    let https_l = bind_loopback(https).map_err(|e| format!("{}: {e}", describe(https, "HTTPS")))?;
    let http_l = bind_loopback(http).map_err(|e| format!("{}: {e}", describe(http, "HTTP")))?;
    let ctl_l = bind_loopback(control).map_err(|e| format!("{}: {e}", describe(control, "control API")))?;

    daemon.reconcile().await;
    let tasks = vec![
        tokio::spawn(rustamp_gateway::serve_https(https_l, daemon.tls_config(), daemon.router())),
        tokio::spawn(rustamp_gateway::serve_http_redirect(http_l, https)),
        tokio::spawn(api::serve(ctl_l, daemon.clone())),
    ];
    Ok(Running { daemon, tasks })
}

/// Run until Ctrl-C.
pub async fn run(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let r = start(dir).await?;
    let c = r.daemon.config().await;
    eprintln!("rustampd {} — data dir {}", env!("CARGO_PKG_VERSION"), dir.display());
    eprintln!("  HTTPS  https://<site>.test:{}   HTTP redirect :{}   control 127.0.0.1:{}", c.https_port, c.http_port, c.control_port);
    eprintln!("  CA certificate: {}", r.daemon.ca_pem_path().display());
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = r.daemon.shutdown.notified() => {}
    }
    eprintln!("shutting down");
    tokio::time::sleep(std::time::Duration::from_millis(200)).await; // let the API reply flush
    for t in &r.tasks {
        t.abort();
    }
    drop(r); // drops PHP workers → supervisors kill their php-cgi children
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    Ok(())
}
