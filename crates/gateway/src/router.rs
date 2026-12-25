use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::fastcgi::FcgiPool;

#[derive(Clone)]
pub enum Backend {
    Static { root: PathBuf },
    Php { root: PathBuf, pool: Arc<FcgiPool> },
    Proxy { addr: SocketAddr },
}

/// A PHP app served under a URL prefix on the local names (localhost, 127.0.0.1), like Laragon's /phpmyadmin.
#[derive(Clone)]
pub struct Mount {
    pub prefix: String,
    pub root: PathBuf,
    pub pool: Arc<FcgiPool>,
    /// Script PHP starts with for a folder URL (index.php, adminer.php…).
    pub index: String,
}

pub fn is_local_host(h: &str) -> bool {
    matches!(
        h.trim_start_matches('[').trim_end_matches(']'),
        "localhost" | "127.0.0.1" | "::1"
    )
}

/// Host → backend table. Cheap to clone; supports atomic hot reload.
#[derive(Clone, Default)]
pub struct Router(
    Arc<RwLock<HashMap<String, Backend>>>,
    Arc<RwLock<Vec<Mount>>>,
    Arc<AtomicBool>,
);

impl Router {
    /// While true every request gets a "starting" page: the database, PHP and mail are still coming up.
    pub fn set_starting(&self, on: bool) {
        self.2.store(on, Ordering::SeqCst);
    }
    pub fn is_starting(&self) -> bool {
        self.2.load(Ordering::SeqCst)
    }
    pub fn set(&self, host: &str, b: Backend) {
        self.0.write().unwrap().insert(host.to_ascii_lowercase(), b);
    }
    pub fn remove(&self, host: &str) {
        self.0.write().unwrap().remove(&host.to_ascii_lowercase());
    }
    pub fn get(&self, host: &str) -> Option<Backend> {
        self.0
            .read()
            .unwrap()
            .get(&host.to_ascii_lowercase())
            .cloned()
    }
    pub fn contains(&self, host: &str) -> bool {
        self.0
            .read()
            .unwrap()
            .contains_key(&host.to_ascii_lowercase())
    }
    /// Replace the whole table in one step (no window where a site is missing).
    pub fn replace_all(&self, table: HashMap<String, Backend>) {
        *self.0.write().unwrap() = table
            .into_iter()
            .map(|(k, v)| (k.to_ascii_lowercase(), v))
            .collect();
    }
    pub fn set_mounts(&self, m: Vec<Mount>) {
        *self.1.write().unwrap() = m;
    }
    /// The mounted app when `host` is a local name and `path` lies under its prefix.
    pub fn mount_for(&self, host: &str, path: &str) -> Option<Mount> {
        if !is_local_host(host) {
            return None;
        }
        self.1
            .read()
            .unwrap()
            .iter()
            .find(|m| {
                path == m.prefix
                    || path
                        .strip_prefix(&m.prefix)
                        .is_some_and(|r| r.starts_with('/'))
            })
            .cloned()
    }
    pub fn has_mount(&self) -> bool {
        !self.1.read().unwrap().is_empty()
    }
    pub fn hosts(&self) -> Vec<String> {
        let mut v: Vec<_> = self.0.read().unwrap().keys().cloned().collect();
        v.sort();
        v
    }
}
