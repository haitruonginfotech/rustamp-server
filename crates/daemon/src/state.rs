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
use crate::phpman;

pub struct Daemon {
    pub dir: PathBuf,
    pub started: Instant,
    pub token: String,
    pub shutdown: tokio::sync::Notify,
    /// PHP download/install jobs (progress shown in the UI).
    pub downloads: Arc<phpman::Jobs>,
    /// Cached official release list (fetched at most every 10 minutes).
    pub releases: Mutex<Option<(Instant, Vec<phpman::Release>)>>,
    /// Release lists of the other runtimes (nginx, nodejs), cached for ten minutes.
    pub stack_releases:
        Mutex<std::collections::HashMap<&'static str, (Instant, Vec<crate::stack::Release>)>>,
    /// The database server RUSTAMP started (if any).
    pub db: Mutex<Option<crate::dbman::Running>>,
    /// The Mailpit process (mail catcher), when Mail is on.
    pub mail: Mutex<Option<tokio::process::Child>>,
    /// The two RUSTAMP mail doors in front of Mailpit (see `mailman`).
    pub mail_doors: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Handles of the HTTP and HTTPS listeners, so the ports can be changed while running.
    pub gateway: std::sync::Mutex<Vec<tokio::task::AbortHandle>>,
    ca: Arc<LocalCa>,
    router: Router,
    inner: Mutex<Inner>,
    tls: Arc<ServerConfig>,
}

struct Inner {
    cfg: Config,
    php: HashMap<String, (Site, PhpWorkers)>,
    apps: HashMap<String, (Site, crate::apps::AppProc)>,
    web: HashMap<&'static str, crate::webserver::WebProc>,
    web_ports: HashMap<String, u16>,
    errors: HashMap<String, String>,
    /// Folder names of the database tools mounted by the last reconcile.
    tools: Vec<String>,
}

pub fn php_worker_count() -> usize {
    std::env::var("RUSTAMP_PHP_WORKERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| (1..=16).contains(n))
        .unwrap_or(4)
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
            downloads: Arc::new(Default::default()),
            releases: Mutex::new(None),
            stack_releases: Mutex::new(Default::default()),
            db: Mutex::new(None),
            mail: Mutex::new(None),
            mail_doors: std::sync::Mutex::new(Vec::new()),
            gateway: std::sync::Mutex::new(Vec::new()),
            ca,
            router,
            inner: Mutex::new(Inner {
                cfg,
                php: HashMap::new(),
                apps: HashMap::new(),
                web: HashMap::new(),
                web_ports: HashMap::new(),
                errors: HashMap::new(),
                tools: Vec::new(),
            }),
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

    /// Start every PHP worker again (php.ini is only read when a worker starts). `web` also restarts nginx/Apache.
    pub async fn restart_php(&self, web: bool) {
        {
            let mut g = self.inner.lock().await;
            g.php.clear(); // dropping the workers stops them
            if web {
                g.web.clear();
            }
        }
        // Give the old processes a moment to let go of their ports before the same ports are used again.
        tokio::time::sleep(std::time::Duration::from_millis(if web {
            1200
        } else {
            400
        }))
        .await;
        self.reconcile().await;
    }

    /// Make the running state match the config: spawn/stop PHP workers, swap the routing table atomically.
    pub async fn reconcile(&self) {
        let mut g = self.inner.lock().await;
        let cfg = g.cfg.clone();
        let mut table: HashMap<String, Backend> = HashMap::new();
        let mut errors = HashMap::new();
        let mut keep: HashMap<String, (Site, PhpWorkers)> = HashMap::new();
        let mut web_sites: HashMap<&'static str, Vec<crate::webserver::WebSite>> = HashMap::new();
        let mut keep_apps: HashMap<String, (Site, crate::apps::AppProc)> = HashMap::new();
        let stopped_root = self.dir.join("stopped");
        if cfg.sites.iter().any(|s| s.stopped) {
            let _ = std::fs::create_dir_all(&stopped_root);
            let _ = std::fs::write(
                stopped_root.join("index.html"),
                include_str!("stopped.html"),
            );
        }
        for site in &cfg.sites {
            if site.stopped && !matches!(site.kind, SiteKind::Proxy { .. }) {
                // Off: workers / app / web-server entry are not kept, so they stop. Visitors get a short "site is off" page.
                table.insert(
                    site.domain.clone(),
                    Backend::Static {
                        root: stopped_root.clone(),
                    },
                );
                continue;
            }
            match &site.kind {
                SiteKind::Static { root } => {
                    match self.web_site(&mut g.web_ports, &cfg, site, root, vec![], None, &[]) {
                        Ok(Some((kind, ws))) => {
                            table.insert(
                                site.domain.clone(),
                                Backend::Proxy {
                                    addr: SocketAddr::from(([127, 0, 0, 1], ws.port)),
                                },
                            );
                            web_sites.entry(kind).or_default().push(ws);
                        }
                        Ok(None) => {
                            table.insert(
                                site.domain.clone(),
                                Backend::Static { root: root.clone() },
                            );
                        }
                        Err(e) => {
                            errors.insert(site.domain.clone(), e);
                        }
                    }
                }
                SiteKind::Proxy { port } => {
                    table.insert(
                        site.domain.clone(),
                        Backend::Proxy {
                            addr: SocketAddr::from(([127, 0, 0, 1], *port)),
                        },
                    );
                }
                SiteKind::App {
                    root,
                    runtime_dir,
                    cmd,
                    port,
                    ..
                } => {
                    let proc = match g.apps.remove(&site.domain) {
                        Some((old, p)) if old == *site => p,
                        _ => {
                            rustamp_core::logs::info(
                                "app",
                                &site.domain,
                                &format!("starting `{cmd}` on port {port}"),
                            );
                            crate::apps::spawn(
                                root.clone(),
                                runtime_dir.clone(),
                                cmd.clone(),
                                *port,
                                cfg.logs_dir().join(format!("{}.log", site.domain)),
                            )
                        }
                    };
                    table.insert(
                        site.domain.clone(),
                        Backend::Proxy {
                            addr: SocketAddr::from(([127, 0, 0, 1], *port)),
                        },
                    );
                    keep_apps.insert(site.domain.clone(), (site.clone(), proc));
                }
                SiteKind::Php { root, php_dir } => {
                    let mail = crate::mailman::php_args(&self.dir, &cfg, site.mail.as_deref());
                    let workers = match g.php.remove(&site.domain) {
                        Some((old, w)) if old == *site && w.extra == mail => Some(w),
                        _ => match php::spawn_workers(php_dir, php_worker_count(), &mail).await {
                            Ok(w) => {
                                rustamp_core::logs::info(
                                    "php",
                                    &site.domain,
                                    &format!(
                                        "started {} PHP workers ({})",
                                        php_worker_count(),
                                        php_dir
                                            .file_name()
                                            .map(|n| n.to_string_lossy().into_owned())
                                            .unwrap_or_default()
                                    ),
                                );
                                Some(w)
                            }
                            Err(e) => {
                                errors.insert(site.domain.clone(), e);
                                None
                            }
                        },
                    };
                    if let Some(w) = workers {
                        match self.web_site(
                            &mut g.web_ports,
                            &cfg,
                            site,
                            root,
                            w.pool.addrs().to_vec(),
                            Some(php_dir),
                            &mail,
                        ) {
                            Ok(Some((kind, ws))) => {
                                table.insert(
                                    site.domain.clone(),
                                    Backend::Proxy {
                                        addr: SocketAddr::from(([127, 0, 0, 1], ws.port)),
                                    },
                                );
                                web_sites.entry(kind).or_default().push(ws);
                            }
                            Ok(None) => {
                                table.insert(
                                    site.domain.clone(),
                                    Backend::Php {
                                        root: root.clone(),
                                        pool: w.pool.clone(),
                                    },
                                );
                            }
                            Err(e) => {
                                errors.insert(site.domain.clone(), e);
                            }
                        }
                        keep.insert(site.domain.clone(), (site.clone(), w));
                    }
                }
            }
        }
        // Database tools in <root>/apps (phpMyAdmin, Adminer, AdminNeo…) are mounted at /<folder> on localhost,
        // sharing two PHP workers of the preferred PHP.
        let mut mounts = Vec::new();
        let found = crate::dbtools::scan(&cfg.root());
        g.tools = found.iter().map(|t| t.name.clone()).collect();
        if !found.is_empty()
            && let Some(php_dir) = crate::phpman::preferred(&crate::phpman::installed(
                &cfg.bin_dir("php"),
                cfg.default_php.as_deref(),
            ))
            .map(|i| i.dir.clone())
        {
            let key = "\u{0}tools".to_string();
            let site = Site {
                domain: key.clone(),
                kind: SiteKind::Php {
                    root: cfg.root().join("apps"),
                    php_dir: php_dir.clone(),
                },
                server: None,
                stopped: false,
                mail: None,
            };
            let _ = crate::phpman::ensure_ini(&php_dir);
            let workers = match g.php.remove(&key) {
                Some((old, w)) if old == site => Some(w),
                _ => php::spawn_workers(&php_dir, 2, &[]).await.ok(),
            };
            if let Some(w) = workers {
                for t in &found {
                    crate::dbtools::prepare(t, cfg.db_port, &cfg.db_user, &cfg.db_pass);
                    mounts.push(rustamp_gateway::Mount {
                        prefix: format!("/{}", t.name),
                        root: t.root.clone(),
                        pool: w.pool.clone(),
                        index: t.entry.clone(),
                    });
                }
                keep.insert(key, (site, w));
            }
        }
        // Anything left in g.php belongs to removed/changed sites: dropping it stops the workers.
        g.php = keep;
        g.apps = keep_apps;
        // Nginx / Apache: one process per server, restarted only when its generated config changes.
        for kind in ["nginx", "apache"] {
            let list = web_sites.remove(kind).unwrap_or_default();
            if list.is_empty() {
                g.web.remove(kind);
                continue;
            }
            let k = crate::stack::kind(kind).unwrap();
            let Some(item) = crate::stack::installed(
                &cfg.bin_dir(kind),
                k,
                cfg.defaults.get(kind).map(String::as_str),
            )
            .into_iter()
            .find(|i| i.is_default) else {
                continue;
            };
            let base = item
                .exe
                .parent()
                .map(|d| {
                    if d.file_name()
                        .map(|n| n.eq_ignore_ascii_case("bin") || n.eq_ignore_ascii_case("sbin"))
                        .unwrap_or(false)
                    {
                        d.parent().unwrap_or(d)
                    } else {
                        d
                    }
                })
                .unwrap_or(&item.dir)
                .to_path_buf();
            let prefix = cfg.root().join("conf").join(kind);
            let conf = if kind == "nginx" {
                crate::webserver::nginx_conf(&base, &prefix, &list)
            } else {
                crate::webserver::apache_conf(&base, &prefix, &list)
            };
            let hash = crate::webserver::conf_hash(&conf, &item.exe);
            if g.web.get(kind).map(|p| p.conf_hash) == Some(hash) {
                continue;
            }
            g.web.remove(kind); // stops the old one first so the ports are free
            match crate::webserver::spawn(kind, item.exe.clone(), base, prefix, conf) {
                Ok(p) => {
                    rustamp_core::logs::info(
                        "webserver",
                        "",
                        &format!("{kind} started for {} site(s)", list.len()),
                    );
                    g.web.insert(kind, p);
                }
                Err(e) => {
                    rustamp_core::logs::error(
                        "webserver",
                        "",
                        &format!("cannot start {kind}: {e}"),
                    );
                    for w in &list {
                        errors.insert(w.domain.clone(), format!("cannot start {kind}: {e}"));
                    }
                }
            }
        }
        for (domain, e) in &errors {
            if g.errors.get(domain) != Some(e) {
                rustamp_core::logs::error("system", domain, e);
            }
        }
        g.errors = errors;
        self.router.replace_all(table);
        self.router.set_mounts(mounts);
    }

    /// If the site asks for Nginx/Apache and that server is installed, give it a private port; Ok(None) = the gateway serves it.
    #[allow(clippy::too_many_arguments)]
    fn web_site(
        &self,
        ports: &mut HashMap<String, u16>,
        cfg: &Config,
        site: &Site,
        root: &Path,
        php: Vec<SocketAddr>,
        php_dir: Option<&Path>,
        mail: &[String],
    ) -> Result<Option<(&'static str, crate::webserver::WebSite)>, String> {
        let kind: &'static str = match site.server.as_deref() {
            Some("nginx") => "nginx",
            Some("apache") => "apache",
            _ => return Ok(None),
        };
        let k = crate::stack::kind(kind).unwrap();
        if crate::stack::installed(
            &cfg.bin_dir(kind),
            k,
            cfg.defaults.get(kind).map(String::as_str),
        )
        .is_empty()
        {
            return Err(format!(
                "{kind} is not installed: add it on the Server page, or switch this site back to the gateway"
            ));
        }
        let port = *ports
            .entry(site.domain.clone())
            .or_insert_with(|| php::free_ports(1)[0]);
        // Apache runs PHP as plain CGI, so the site's mail settings reach it as an extra php.ini folder instead of -d options.
        let scan_dir = if kind == "apache" && !mail.is_empty() {
            let dir = cfg
                .root()
                .join("conf")
                .join("apache")
                .join("mail")
                .join(&site.domain);
            let text: String = mail.iter().map(|m| format!("{m}\n")).collect();
            let _ = std::fs::create_dir_all(&dir);
            if std::fs::read_to_string(dir.join("rustamp-mail.ini"))
                .ok()
                .as_deref()
                != Some(text.as_str())
            {
                let _ = std::fs::write(dir.join("rustamp-mail.ini"), text);
            }
            Some(dir)
        } else {
            None
        };
        Ok(Some((
            kind,
            crate::webserver::WebSite {
                domain: site.domain.clone(),
                root: root.to_path_buf(),
                php,
                php_cgi: php_dir.map(|d| d.join(php::php_cgi_name())),
                port,
                scan_dir,
            },
        )))
    }

    /// Pushes the saved database account into everything RUSTAMP generated: the tools in apps and the wp-config.php
    /// of WordPress sites it installed. Returns how many sites were updated.
    pub async fn sync_account(&self) -> usize {
        let cfg = self.config().await;
        for t in crate::dbtools::scan(&cfg.root()) {
            crate::dbtools::prepare(&t, cfg.db_port, &cfg.db_user, &cfg.db_pass);
        }
        let mut n = 0;
        for s in &cfg.sites {
            if let SiteKind::Php { root, .. } = &s.kind
                && crate::wpman::update_wp_config(root, &cfg.db_user, &cfg.db_pass, cfg.db_port)
            {
                n += 1;
            }
        }
        n
    }

    /// Re-scan <root>/apps and reconcile when a tool folder appeared or went away.
    pub async fn refresh_tools(&self) {
        let (root, mounted) = {
            let g = self.inner.lock().await;
            (g.cfg.root(), g.tools.clone())
        };
        let now: Vec<String> = crate::dbtools::scan(&root)
            .into_iter()
            .map(|t| t.name)
            .collect();
        if now != mounted {
            self.reconcile().await;
        }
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
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&p)?
            .write_all(t.as_bytes())?;
    }
    #[cfg(not(unix))]
    std::fs::write(&p, &t)?;
    Ok(t)
}
