//! RUSTAMP core: data model, validation and persistence. No networking here.

pub mod control;
pub mod diag;
pub mod logs;

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub const DEFAULT_HTTP_PORT: u16 = 8081;
pub const DEFAULT_HTTPS_PORT: u16 = 8444;
pub const DEFAULT_CONTROL_PORT: u16 = 8099;
pub const DEFAULT_DB_PORT: u16 = 3306;
/// Where the database moves to when the default port is held by another program.
pub const FALLBACK_DB_PORT: u16 = 3307;
/// Domain suffix reserved for local development (RFC 6761).
pub const TLD: &str = "local";
/// Older installs used `.test`; those sites keep working and are never renamed.
pub const LEGACY_TLD: &str = "test";

/// `my-site.local` / `my-site.test` -> `my-site`.
pub fn strip_tld(domain: &str) -> &str {
    domain
        .strip_suffix(&format!(".{TLD}"))
        .or_else(|| domain.strip_suffix(&format!(".{LEGACY_TLD}")))
        .unwrap_or(domain)
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid domain `{0}`: {1}")]
    Domain(String, &'static str),
    #[error("site `{0}` already exists")]
    Duplicate(String),
    #[error("site `{0}` not found")]
    NotFound(String),
    #[error("path does not exist or is not a directory: {0}")]
    BadPath(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("config parse error: {0}")]
    Parse(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// How a site is served.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SiteKind {
    /// Static files from `root`.
    Static { root: PathBuf },
    /// PHP through FastCGI: `root` is the document root, `php_dir` holds `php-cgi(.exe)`.
    Php { root: PathBuf, php_dir: PathBuf },
    /// Reverse proxy to an app already listening on 127.0.0.1:`port`.
    Proxy { port: u16 },
    /// An app RUSTAMP starts itself (Node.js / Python): `cmd` runs in `root` with `PORT` set, and the gateway proxies to `port`.
    App {
        root: PathBuf,
        runtime: String,
        #[serde(default)]
        runtime_dir: Option<PathBuf>,
        cmd: String,
        port: u16,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    /// Full host name, e.g. `website.local`.
    pub domain: String,
    #[serde(flatten)]
    pub kind: SiteKind,
    /// Optional web server in front of PHP/static files: `nginx` or `apache`. None = the RUSTAMP gateway serves it directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// Switched off by the user: nothing runs for it (no PHP workers, no app) and it stays off across restarts.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stopped: bool,
    /// What happens to mail this site sends: `off` (kept in the local inbox only), `matching` (also passed on to the listed
    /// recipients) or `all` (also passed on to every recipient). None = follow the default set on the Mail page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "d_http")]
    pub http_port: u16,
    #[serde(default = "d_https")]
    pub https_port: u16,
    #[serde(default = "d_control")]
    pub control_port: u16,
    #[serde(default)]
    pub sites: Vec<Site>,
    /// Root folder for runtimes and sites (`<root>\bin\php`, `<root>\www`...). `None` = [`default_root`].
    #[serde(default)]
    pub data_root: Option<PathBuf>,
    /// Folder name (under `<root>/bin/php`) of the PHP used by "Preferred" environments.
    #[serde(default)]
    pub default_php: Option<String>,
    /// Default build per other runtime (`mysql`, `mariadb`, `nginx`, `apache`, `nodejs`, `python`): the folder name under `<root>/bin/<kind>`.
    #[serde(default)]
    pub defaults: std::collections::BTreeMap<String, String>,
    /// Port of the database server RUSTAMP runs (never 3306, so it cannot clash with another MySQL).
    #[serde(default = "d_db_port")]
    pub db_port: u16,
    /// Last engine started: `<kind>/<folder>`, e.g. `mariadb/mariadb-11.8.10-winx64`.
    #[serde(default)]
    pub db_engine: Option<String>,
    /// Database account RUSTAMP and its tools (phpMyAdmin, Adminer, AdminNeo, WordPress sites it creates) sign in with.
    #[serde(default = "d_db_user")]
    pub db_user: String,
    /// Stored in plain text in config.json, like the data it protects: this server only listens on 127.0.0.1.
    #[serde(default)]
    pub db_pass: String,
    /// The MCP server (`rustamp mcp`) may run statements that change data, and import .sql files. Off by default.
    #[serde(default)]
    pub mcp_write: bool,
    /// Most rows one MCP query returns (0 = the built-in 200).
    #[serde(default)]
    pub mcp_rows: u32,
    /// Databases outside this computer that `rustamp mcp` may query (a hosting account, a VPS...).
    #[serde(default)]
    pub mcp_conns: Vec<McpConn>,
}

/// A remote MySQL/MariaDB the MCP server can reach. Read-only unless `write`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpConn {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// The password, protected for this Windows user (see the daemon's `secret` module). Never sent to the UI or to an AI.
    #[serde(default)]
    pub pass: String,
    #[serde(default)]
    pub tls: bool,
    #[serde(default)]
    pub write: bool,
}

fn d_http() -> u16 {
    DEFAULT_HTTP_PORT
}
fn d_https() -> u16 {
    DEFAULT_HTTPS_PORT
}
fn d_control() -> u16 {
    DEFAULT_CONTROL_PORT
}
fn d_db_port() -> u16 {
    DEFAULT_DB_PORT
}
fn d_db_user() -> String {
    "root".into()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            http_port: DEFAULT_HTTP_PORT,
            https_port: DEFAULT_HTTPS_PORT,
            control_port: DEFAULT_CONTROL_PORT,
            sites: vec![],
            data_root: None,
            default_php: None,
            defaults: Default::default(),
            db_port: DEFAULT_DB_PORT,
            db_engine: None,
            db_user: "root".into(),
            db_pass: String::new(),
            mcp_write: false,
            mcp_rows: 0,
            mcp_conns: vec![],
        }
    }
}

/// Where runtimes and sites live by default: `$RUSTAMP_ROOT`, else `D:\RUSTAMP-Server` (Windows, if a D: drive exists),
/// else `<home>/RUSTAMP-Server`.
pub fn default_root() -> PathBuf {
    if let Some(p) = std::env::var_os("RUSTAMP_ROOT") {
        return PathBuf::from(p);
    }
    if cfg!(windows) && Path::new("D:\\").is_dir() {
        return PathBuf::from("D:\\RUSTAMP-Server");
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("RUSTAMP-Server")
}

/// Runtime kinds that get a folder under `<root>/bin`.
pub const RUNTIMES: [&str; 7] = [
    "php", "mysql", "mariadb", "nginx", "apache", "nodejs", "python",
];

/// Normalise and validate a site domain. Accepts `name` (→ `name.local`), `name.local` or a legacy `name.test`.
pub fn normalize_domain(input: &str) -> Result<String> {
    let mut d = input.trim().to_ascii_lowercase();
    if d.is_empty() {
        return Err(Error::Domain(input.into(), "empty"));
    }
    if !d.ends_with(&format!(".{TLD}")) && !d.ends_with(&format!(".{LEGACY_TLD}")) {
        d = format!("{d}.{TLD}");
    }
    if d.len() > 253 {
        return Err(Error::Domain(input.into(), "too long"));
    }
    for label in d.split('.') {
        let ok = !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !ok {
            return Err(Error::Domain(
                input.into(),
                "only a-z, 0-9 and '-' are allowed in labels",
            ));
        }
    }
    Ok(d)
}

impl Config {
    pub fn root(&self) -> PathBuf {
        self.data_root.clone().unwrap_or_else(default_root)
    }
    pub fn bin_dir(&self, runtime: &str) -> PathBuf {
        self.root().join("bin").join(runtime)
    }
    pub fn www_dir(&self) -> PathBuf {
        self.root().join("www")
    }
    /// Database files live here (`<root>/data/<engine>-<series>`), apart from the program folders.
    pub fn data_dir(&self) -> PathBuf {
        self.root().join("data")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root().join("logs")
    }
    /// Create `bin/{php,nodejs,python}` and `www` (idempotent).
    pub fn ensure_layout(&self) -> std::io::Result<()> {
        for r in RUNTIMES {
            fs::create_dir_all(self.bin_dir(r))?;
        }
        fs::create_dir_all(self.www_dir())
    }

    pub fn site(&self, domain: &str) -> Option<&Site> {
        self.sites.iter().find(|s| s.domain == domain)
    }

    pub fn add_site(&mut self, domain: &str, kind: SiteKind) -> Result<Site> {
        let domain = normalize_domain(domain)?;
        if self.site(&domain).is_some() {
            return Err(Error::Duplicate(domain));
        }
        match &kind {
            SiteKind::Static { root } => check_dir(root)?,
            SiteKind::Php { root, php_dir } => {
                check_dir(root)?;
                check_dir(php_dir)?;
            }
            SiteKind::Proxy { .. } => {}
            SiteKind::App { root, cmd, .. } => {
                check_dir(root)?;
                if cmd.trim().is_empty() {
                    return Err(Error::BadPath("start command is empty".into()));
                }
            }
        }
        let site = Site {
            domain,
            kind,
            server: None,
            stopped: false,
            mail: None,
        };
        self.sites.push(site.clone());
        Ok(site)
    }

    /// Choose the web server for a PHP/static site: `nginx`, `apache`, or None for the gateway.
    pub fn set_server(&mut self, domain: &str, server: Option<&str>) -> Result<()> {
        let domain = normalize_domain(domain)?;
        let Some(s) = self.sites.iter_mut().find(|s| s.domain == domain) else {
            return Err(Error::NotFound(domain));
        };
        if !matches!(s.kind, SiteKind::Php { .. } | SiteKind::Static { .. }) {
            return Err(Error::BadPath(
                "only PHP and static sites can use Nginx or Apache".into(),
            ));
        }
        match server {
            None | Some("") | Some("gateway") => s.server = None,
            Some(x @ ("nginx" | "apache")) => s.server = Some(x.to_string()),
            Some(_) => {
                return Err(Error::BadPath(
                    "web server must be gateway, nginx or apache".into(),
                ));
            }
        }
        Ok(())
    }

    /// Switch a site off or on. Proxy sites run nothing of ours, so there is nothing to stop.
    pub fn set_stopped(&mut self, domain: &str, stopped: bool) -> Result<()> {
        let domain = normalize_domain(domain)?;
        let Some(s) = self.sites.iter_mut().find(|s| s.domain == domain) else {
            return Err(Error::NotFound(domain));
        };
        if matches!(s.kind, SiteKind::Proxy { .. }) {
            return Err(Error::BadPath(
                "a proxy site runs nothing in RUSTAMP, so it cannot be stopped".into(),
            ));
        }
        s.stopped = stopped;
        Ok(())
    }

    /// Choose what happens to the mail a site sends: `off` | `matching` | `all`, or `default`/empty to follow the Mail page.
    pub fn set_mail(&mut self, domain: &str, mode: Option<&str>) -> Result<()> {
        let domain = normalize_domain(domain)?;
        let Some(s) = self.sites.iter_mut().find(|s| s.domain == domain) else {
            return Err(Error::NotFound(domain));
        };
        if !matches!(s.kind, SiteKind::Php { .. }) {
            return Err(Error::BadPath(
                "only PHP sites send mail through RUSTAMP".into(),
            ));
        }
        match mode {
            None | Some("") | Some("default") => s.mail = None,
            Some(x @ ("off" | "matching" | "all")) => s.mail = Some(x.to_string()),
            Some(_) => {
                return Err(Error::BadPath(
                    "mail mode must be default, off, matching or all".into(),
                ));
            }
        }
        Ok(())
    }

    /// Serve a PHP or static site from another folder (e.g. a Laravel project's `public/` once it is installed).
    pub fn set_root(&mut self, domain: &str, root: PathBuf) -> Result<()> {
        let domain = normalize_domain(domain)?;
        let Some(s) = self.sites.iter_mut().find(|s| s.domain == domain) else {
            return Err(Error::NotFound(domain));
        };
        match &mut s.kind {
            SiteKind::Php { root: r, .. } | SiteKind::Static { root: r } => *r = root,
            _ => {
                return Err(Error::BadPath(
                    "only PHP and static sites have a document root".into(),
                ));
            }
        }
        Ok(())
    }

    /// Point a PHP site at another PHP build (`php_dir` holds php-cgi). The site restarts on it.
    pub fn set_php_dir(&mut self, domain: &str, php_dir: PathBuf) -> Result<()> {
        let domain = normalize_domain(domain)?;
        let Some(s) = self.sites.iter_mut().find(|s| s.domain == domain) else {
            return Err(Error::NotFound(domain));
        };
        match &mut s.kind {
            SiteKind::Php { php_dir: cur, .. } => {
                *cur = php_dir;
                Ok(())
            }
            _ => Err(Error::BadPath("only PHP sites have a PHP version".into())),
        }
    }

    /// Removes the site from RUSTAMP's registry only. Never touches files on disk.
    pub fn remove_site(&mut self, domain: &str) -> Result<()> {
        let domain = normalize_domain(domain)?;
        let before = self.sites.len();
        self.sites.retain(|s| s.domain != domain);
        if self.sites.len() == before {
            return Err(Error::NotFound(domain));
        }
        Ok(())
    }
}

fn check_dir(p: &Path) -> Result<()> {
    if p.is_dir() {
        Ok(())
    } else {
        Err(Error::BadPath(p.display().to_string()))
    }
}

/// Data directory: `$RUSTAMP_HOME`, else `%APPDATA%\RUSTAMP` (Windows) / `~/.local/share/rustamp`.
pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("RUSTAMP_HOME") {
        return PathBuf::from(p);
    }
    if let Some(p) = std::env::var_os("APPDATA") {
        return PathBuf::from(p).join("RUSTAMP");
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".local/share/rustamp")
}

pub fn config_path(dir: &Path) -> PathBuf {
    dir.join("config.toml")
}

pub fn load(dir: &Path) -> Result<Config> {
    let p = config_path(dir);
    if !p.exists() {
        return Ok(Config::default());
    }
    toml::from_str(&fs::read_to_string(p)?).map_err(|e| Error::Parse(e.to_string()))
}

/// Atomic save (write temp file, then rename).
pub fn save(dir: &Path, cfg: &Config) -> Result<()> {
    fs::create_dir_all(dir)?;
    let p = config_path(dir);
    let tmp = p.with_extension("toml.tmp");
    fs::write(
        &tmp,
        toml::to_string_pretty(cfg).map_err(|e| Error::Parse(e.to_string()))?,
    )?;
    fs::rename(tmp, p)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains() {
        assert_eq!(normalize_domain("Website").unwrap(), "website.local");
        assert_eq!(normalize_domain("old.test").unwrap(), "old.test");
        assert_eq!(normalize_domain("a.b.local").unwrap(), "a.b.local");
        assert!(normalize_domain("").is_err());
        assert!(normalize_domain("bad_name").is_err());
        assert!(normalize_domain("-x").is_err());
        assert!(normalize_domain("evil.com/../x").is_err());
    }

    #[test]
    fn root_can_move_for_php_and_static_only() {
        let c = &mut Config::default();
        c.sites.push(Site {
            domain: "a.local".into(),
            kind: SiteKind::Php {
                root: "/x/website".into(),
                php_dir: "/p".into(),
            },
            server: None,
            stopped: false,
            mail: None,
        });
        c.sites.push(Site {
            domain: "b.local".into(),
            kind: SiteKind::Proxy { port: 1 },
            server: None,
            stopped: false,
            mail: None,
        });
        c.set_root("a", "/x/website/public".into()).unwrap();
        assert!(matches!(&c.sites[0].kind, SiteKind::Php { root, .. } if root.ends_with("public")));
        assert!(c.set_root("b", "/y".into()).is_err());
        assert!(matches!(
            c.set_root("nope", "/y".into()),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn roundtrip_and_rules() {
        let dir = std::env::temp_dir().join(format!("rustamp-core-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let www = dir.join("www");
        fs::create_dir_all(&www).unwrap();
        let mut c = Config::default();
        c.add_site("one", SiteKind::Static { root: www.clone() })
            .unwrap();
        c.add_site("two", SiteKind::Proxy { port: 3000 }).unwrap();
        assert!(matches!(
            c.add_site("one", SiteKind::Proxy { port: 1 }),
            Err(Error::Duplicate(_))
        ));
        assert!(matches!(
            c.add_site(
                "three",
                SiteKind::Static {
                    root: dir.join("nope")
                }
            ),
            Err(Error::BadPath(_))
        ));
        save(&dir, &c).unwrap();
        let back = load(&dir).unwrap();
        assert_eq!(back.sites, c.sites);
        assert_eq!(back.http_port, 8081);
        let mut back = back;
        back.remove_site("one").unwrap();
        assert!(www.exists(), "remove_site must never delete files");
        assert!(matches!(back.remove_site("one"), Err(Error::NotFound(_))));
        let _ = fs::remove_dir_all(&dir);
    }
}
