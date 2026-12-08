use std::{
    collections::HashMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use rustamp_core::{Config, Site, SiteKind};
use rustamp_gateway::{Backend, LocalCa, Router};
use rustls::ServerConfig;
use tokio::sync::Mutex;

use crate::php::{self, PhpWorkers};

pub struct Daemon {
    pub dir: PathBuf,
    pub started: Instant,
    pub token: String,
    pub shutdown: tokio::sync::Notify,
    ca: Arc<LocalCa>,
    router: Router,
    inner: Mutex<Inner>,
    tls: Arc<ServerConfig>,
}

struct Inner {
    cfg: Config,
    php: HashMap<String, (Site, PhpWorkers)>,
    errors: HashMap<String, String>,
}

pub fn php_worker_count() -> usize {
    std::env::var("RUSTAMP_PHP_WORKERS").ok().and_then(|v| v.parse().ok()).filter(|n| (1..=16).contains(n)).unwrap_or(4)
}

impl Daemon {
    pub fn new(dir: &Path, cfg: Config) -> std::io::Result<Self> {
        let ca = Arc::new(LocalCa::load_or_create(&dir.join("ca"), rustamp_core::TLD)?);
        let router = Router::default();
        let tls = rustamp_gateway::tls_config(ca.clone(), router.clone());
        Ok(Self {
            dir: dir.to_path_buf(),
            started: Instant::now(),
            token: load_or_create_token(dir)?,
            shutdown: tokio::sync::Notify::new(),
            ca,
            router,
            inner: Mutex::new(Inner { cfg, php: HashMap::new(), errors: HashMap::new() }),
            tls,
        })
    }

    pub fn router(&self) -> Router {
        self.router.clone()
    }
    pub fn tls_config(&self) -> Arc<ServerConfig> {
        self.tls.clone()
    }
    pub fn ca_pem_path(&self) -> PathBuf {
        self.dir.join("ca").join("ca.pem")
    }
    pub fn ca_pem(&self) -> &str {
        &self.ca.cert_pem
    }

    pub async fn config(&self) -> Config {
        self.inner.lock().await.cfg.clone()
    }

    /// Per-site error text from the last reconcile (e.g. PHP runtime missing).
    pub async fn errors(&self) -> HashMap<String, String> {
        self.inner.lock().await.errors.clone()
    }

    /// Apply a mutation to the config, persist it, then reconcile. Rolls back on failure.
    pub async fn mutate<F>(&self, f: F) -> rustamp_core::Result<()>
    where
        F: FnOnce(&mut Config) -> rustamp_core::Result<()>,
    {
        {
            let mut g = self.inner.lock().await;
            let mut next = g.cfg.clone();
            f(&mut next)?;
            rustamp_core::save(&self.dir, &next)?;
            g.cfg = next;
        }
        self.reconcile().await;
        Ok(())
    }

    /// Make the running state match the config: spawn/stop PHP workers, swap the routing table atomically.
    pub async fn reconcile(&self) {
        let mut g = self.inner.lock().await;
        let cfg = g.cfg.clone();
        let mut table: HashMap<String, Backend> = HashMap::new();
        let mut errors = HashMap::new();
        let mut keep: HashMap<String, (Site, PhpWorkers)> = HashMap::new();
        for site in &cfg.sites {
            match &site.kind {
                SiteKind::Static { root } => {
                    table.insert(site.domain.clone(), Backend::Static { root: root.clone() });
                }
                SiteKind::Proxy { port } => {
                    table.insert(site.domain.clone(), Backend::Proxy { addr: SocketAddr::from(([127, 0, 0, 1], *port)) });
                }
                SiteKind::Php { root, php_dir } => {
                    let workers = match g.php.remove(&site.domain) {
                        Some((old, w)) if old == *site => Some(w),
                        _ => match php::spawn_workers(php_dir, php_worker_count()).await {
                            Ok(w) => Some(w),
                            Err(e) => {
                                errors.insert(site.domain.clone(), e);
                                None
                            }
                        },
                    };
                    if let Some(w) = workers {
                        table.insert(site.domain.clone(), Backend::Php { root: root.clone(), pool: w.pool.clone() });
                        keep.insert(site.domain.clone(), (site.clone(), w));
                    }
                }
            }
        }
        // Anything left in g.php belongs to removed/changed sites: dropping it stops the workers.
        g.php = keep;
        g.errors = errors;
        self.router.replace_all(table);
    }

    pub fn running_hosts(&self) -> Vec<String> {
        self.router.hosts()
    }
}

fn load_or_create_token(dir: &Path) -> std::io::Result<String> {
    let p = dir.join("control.token");
    if let Ok(t) = std::fs::read_to_string(&p) {
        let t = t.trim().to_string();
        if t.len() >= 32 {
            return Ok(t);
        }
    }
    std::fs::create_dir_all(dir)?;
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| std::io::Error::other(e.to_string()))?;
    let t: String = b.iter().map(|x| format!("{x:02x}")).collect();
    #[cfg(unix)]
    {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&p)?.write_all(t.as_bytes())?;
    }
    #[cfg(not(unix))]
    std::fs::write(&p, &t)?;
    Ok(t)
}
