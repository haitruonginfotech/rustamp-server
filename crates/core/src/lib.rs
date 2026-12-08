//! RUSTAMP core: data model, validation and persistence. No networking here.

pub mod control;

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub const DEFAULT_HTTP_PORT: u16 = 8081;
pub const DEFAULT_HTTPS_PORT: u16 = 8444;
pub const DEFAULT_CONTROL_PORT: u16 = 8099;
/// Domain suffix reserved for local development (RFC 6761).
pub const TLD: &str = "test";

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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    /// Full host name, e.g. `nexrc.test`.
    pub domain: String,
    #[serde(flatten)]
    pub kind: SiteKind,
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
}

fn d_http() -> u16 { DEFAULT_HTTP_PORT }
fn d_https() -> u16 { DEFAULT_HTTPS_PORT }
fn d_control() -> u16 { DEFAULT_CONTROL_PORT }

impl Default for Config {
    fn default() -> Self {
        Self {
            http_port: DEFAULT_HTTP_PORT,
            https_port: DEFAULT_HTTPS_PORT,
            control_port: DEFAULT_CONTROL_PORT,
            sites: vec![],
        }
    }
}

/// Normalise and validate a site domain. Accepts `name` (→ `name.test`) or `name.test`.
pub fn normalize_domain(input: &str) -> Result<String> {
    let mut d = input.trim().to_ascii_lowercase();
    if d.is_empty() {
        return Err(Error::Domain(input.into(), "empty"));
    }
    if !d.ends_with(&format!(".{TLD}")) {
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
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !ok {
            return Err(Error::Domain(input.into(), "only a-z, 0-9 and '-' are allowed in labels"));
        }
    }
    Ok(d)
}

impl Config {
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
        }
        let site = Site { domain, kind };
        self.sites.push(site.clone());
        Ok(site)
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
    if p.is_dir() { Ok(()) } else { Err(Error::BadPath(p.display().to_string())) }
}

/// Data directory: `$RUSTAMP_HOME`, else `%APPDATA%\RUSTAMP` (Windows) / `~/.local/share/rustamp`.
pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("RUSTAMP_HOME") {
        return PathBuf::from(p);
    }
    if let Some(p) = std::env::var_os("APPDATA") {
        return PathBuf::from(p).join("RUSTAMP");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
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
    fs::write(&tmp, toml::to_string_pretty(cfg).map_err(|e| Error::Parse(e.to_string()))?)?;
    fs::rename(tmp, p)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains() {
        assert_eq!(normalize_domain("NexRC").unwrap(), "nexrc.test");
        assert_eq!(normalize_domain("a.b.test").unwrap(), "a.b.test");
        assert!(normalize_domain("").is_err());
        assert!(normalize_domain("bad_name").is_err());
        assert!(normalize_domain("-x").is_err());
        assert!(normalize_domain("evil.com/../x").is_err());
    }

    #[test]
    fn roundtrip_and_rules() {
        let dir = std::env::temp_dir().join(format!("rustamp-core-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let www = dir.join("www");
        fs::create_dir_all(&www).unwrap();
        let mut c = Config::default();
        c.add_site("one", SiteKind::Static { root: www.clone() }).unwrap();
        c.add_site("two", SiteKind::Proxy { port: 3000 }).unwrap();
        assert!(matches!(c.add_site("one", SiteKind::Proxy { port: 1 }), Err(Error::Duplicate(_))));
        assert!(matches!(
            c.add_site("three", SiteKind::Static { root: dir.join("nope") }),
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
