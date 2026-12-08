//! Control API (loopback only, bearer token, Host header pinned against DNS rebinding).

use std::{path::PathBuf, sync::Arc};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Method, Request, Response, StatusCode, body::Incoming, header, service::service_fn};
use hyper_util::rt::TokioIo;
use rustamp_core::{Site, SiteKind};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::TcpListener;

use crate::{Daemon, doctor, php};

type Resp = Response<Full<Bytes>>;

fn json_resp(status: StatusCode, v: serde_json::Value) -> Resp {
    let mut r = Response::new(Full::new(Bytes::from(v.to_string())));
    *r.status_mut() = status;
    r.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    r.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    r
}

fn err(status: StatusCode, msg: impl ToString) -> Resp {
    json_resp(status, json!({ "error": msg.to_string() }))
}

pub async fn serve(l: TcpListener, d: Arc<Daemon>) {
    let port = l.local_addr().map(|a| a.port()).unwrap_or(0);
    loop {
        let Ok((tcp, _)) = l.accept().await else { continue };
        let d = d.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req| {
                let d = d.clone();
                async move { Ok::<_, hyper::Error>(handle(req, d, port).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tcp), svc).await;
        });
    }
}

#[derive(Deserialize)]
struct AddSite {
    domain: String,
    kind: String,
    root: Option<PathBuf>,
    php_dir: Option<PathBuf>,
    port: Option<u16>,
}

#[derive(Serialize)]
struct SiteView {
    domain: String,
    url: String,
    kind: &'static str,
    root: Option<PathBuf>,
    php_dir: Option<PathBuf>,
    port: Option<u16>,
    running: bool,
    error: Option<String>,
}

async fn handle(req: Request<Incoming>, d: Arc<Daemon>, port: u16) -> Resp {
    // DNS-rebinding guard: only accept our own loopback authority.
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return err(StatusCode::FORBIDDEN, "bad host");
    }
    let auth_ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| constant_time_eq(t.as_bytes(), d.token.as_bytes()));
    if !auth_ok {
        return err(StatusCode::UNAUTHORIZED, "missing or invalid token");
    }
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    match (method, path.as_str()) {
        (Method::GET, "/api/status") => status(&d).await,
        (Method::GET, "/api/doctor") => {
            let c = d.config().await;
            let ports = [(80, "standard HTTP"), (443, "standard HTTPS"), (c.http_port, "gateway HTTP"), (c.https_port, "gateway HTTPS"), (c.control_port, "control API"), (3306, "MySQL")];
            json_resp(StatusCode::OK, json!({ "ports": doctor::report(&ports, std::process::id()) }))
        }
        (Method::GET, "/api/php") => json_resp(StatusCode::OK, json!({ "runtimes": php::discover(&[]) })),
        (Method::POST, "/api/shutdown") => {
            // Graceful stop (used by the app before an update): replies first, then run() tears everything down.
            d.shutdown.notify_one();
            json_resp(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::POST, "/api/reload") => {
            d.reconcile().await;
            json_resp(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::POST, "/api/sites") => {
            let body = match Limited::new(req.into_body(), 64 * 1024).collect().await {
                Ok(b) => b.to_bytes(),
                Err(_) => return err(StatusCode::PAYLOAD_TOO_LARGE, "body too large"),
            };
            let a: AddSite = match serde_json::from_slice(&body) {
                Ok(a) => a,
                Err(e) => return err(StatusCode::BAD_REQUEST, e),
            };
            let kind = match (a.kind.as_str(), a.root, a.php_dir, a.port) {
                ("static", Some(root), _, _) => SiteKind::Static { root },
                ("php", Some(root), Some(php_dir), _) => SiteKind::Php { root, php_dir },
                ("proxy", _, _, Some(port)) => SiteKind::Proxy { port },
                _ => return err(StatusCode::BAD_REQUEST, "kind must be static{root} | php{root,php_dir} | proxy{port}"),
            };
            let domain = a.domain;
            match d.mutate(|c| c.add_site(&domain, kind).map(|_| ())).await {
                Ok(()) => json_resp(StatusCode::CREATED, json!({ "ok": true })),
                Err(e @ rustamp_core::Error::Duplicate(_)) => err(StatusCode::CONFLICT, e),
                Err(e) => err(StatusCode::BAD_REQUEST, e),
            }
        }
        (Method::DELETE, p) if p.starts_with("/api/sites/") => {
            let domain = p.trim_start_matches("/api/sites/").to_string();
            match d.mutate(|c| c.remove_site(&domain)).await {
                Ok(()) => json_resp(StatusCode::OK, json!({ "ok": true })),
                Err(e @ rustamp_core::Error::NotFound(_)) => err(StatusCode::NOT_FOUND, e),
                Err(e) => err(StatusCode::BAD_REQUEST, e),
            }
        }
        _ => err(StatusCode::NOT_FOUND, "no such endpoint"),
    }
}

async fn status(d: &Arc<Daemon>) -> Resp {
    let cfg = d.config().await;
    let running = d.running_hosts();
    let errors = d.errors().await;
    let sites: Vec<SiteView> = cfg
        .sites
        .iter()
        .map(|s: &Site| {
            let (kind, root, php_dir, port) = match &s.kind {
                SiteKind::Static { root } => ("static", Some(root.clone()), None, None),
                SiteKind::Php { root, php_dir } => ("php", Some(root.clone()), Some(php_dir.clone()), None),
                SiteKind::Proxy { port } => ("proxy", None, None, Some(*port)),
            };
            SiteView {
                url: format!("https://{}:{}", s.domain, cfg.https_port),
                running: running.contains(&s.domain),
                error: errors.get(&s.domain).cloned(),
                domain: s.domain.clone(),
                kind,
                root,
                php_dir,
                port,
            }
        })
        .collect();
    json_resp(
        StatusCode::OK,
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "uptime_secs": d.started.elapsed().as_secs(),
            "http_port": cfg.http_port,
            "https_port": cfg.https_port,
            "control_port": cfg.control_port,
            "ca_path": d.ca_pem_path(),
            "data_dir": d.dir,
            "sites": sites,
        }),
    )
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
