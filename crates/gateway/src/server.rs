use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, RwLock},
};

use hyper::{
    Request, Response, StatusCode,
    body::Incoming,
    header::{self, HeaderValue},
    service::service_fn,
};
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto,
};
use rustls::{
    ServerConfig,
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use crate::{Body, LocalCa, Router, handlers, router::Backend, text};

/// SNI resolver: certificates are issued only for registered hosts.
struct Resolver {
    ca: Arc<LocalCa>,
    router: Router,
    cache: RwLock<HashMap<String, Arc<CertifiedKey>>>,
}

impl std::fmt::Debug for Resolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Resolver")
    }
}

impl ResolvesServerCert for Resolver {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let name = hello.server_name()?.to_ascii_lowercase();
        if !self.router.contains(&name)
            && !(self.router.has_mount() && crate::router::is_local_host(&name))
        {
            return None;
        }
        if let Some(c) = self.cache.read().unwrap().get(&name) {
            return Some(c.clone());
        }
        let c = self.ca.issue(&name);
        self.cache.write().unwrap().insert(name, c.clone());
        Some(c)
    }
}

#[allow(deprecated)] // ring provider is intentional (no aws-lc build dependency); revisit with post-quantum support
pub fn tls_config(ca: Arc<LocalCa>, router: Router) -> Arc<ServerConfig> {
    let resolver = Arc::new(Resolver {
        ca,
        router,
        cache: RwLock::default(),
    });
    let mut cfg =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(resolver);
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Arc::new(cfg)
}

/// One line per request in the activity log: method, path (no query string), status and time.
async fn handle(
    req: Request<Incoming>,
    router: Router,
    peer: SocketAddr,
    https_port: u16,
) -> Result<Response<Body>, hyper::Error> {
    let started = std::time::Instant::now();
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|h| {
            h.rsplit_once(':')
                .map(|(a, _)| a)
                .unwrap_or(h)
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    let res = route(req, router, peer, https_port).await;
    if let Ok(r) = &res {
        let code = r.status().as_u16();
        let level = if code >= 500 {
            "error"
        } else if code >= 400 {
            "warn"
        } else {
            "info"
        };
        rustamp_core::logs::push(
            level,
            "gateway",
            &host,
            &format!(
                "{method} {path} → {code} ({} ms)",
                started.elapsed().as_millis()
            ),
        );
    }
    res
}

async fn route(
    req: Request<Incoming>,
    router: Router,
    peer: SocketAddr,
    https_port: u16,
) -> Result<Response<Body>, hyper::Error> {
    let host_hdr = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| req.uri().authority().map(|a| a.to_string()))
        .unwrap_or_default();
    let host = host_hdr
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(&host_hdr)
        .to_ascii_lowercase();
    if router.is_starting() {
        return Ok(crate::starting_page());
    }
    if let Some(m) = router.mount_for(&host, req.uri().path()) {
        return Ok(serve_mount(m, req, peer, &host, https_port, true).await);
    }
    let Some(backend) = router.get(&host) else {
        return Ok(text(StatusCode::NOT_FOUND, "RUSTAMP: unknown host"));
    };
    Ok(match backend {
        Backend::Static { root } => handlers::serve_static(&root, &req).await,
        Backend::Php { root, pool } => {
            handlers::serve_php(&root, &pool, req, peer, &host, https_port).await
        }
        Backend::Proxy { addr } => handlers::proxy(req, addr, &host_hdr, peer).await,
    })
}

/// /tool → /tool/ (relative links need the slash), otherwise run the mounted PHP app.
async fn serve_mount(
    m: crate::router::Mount,
    req: Request<Incoming>,
    peer: SocketAddr,
    host: &str,
    port: u16,
    https: bool,
) -> Response<Body> {
    if req.uri().path() == m.prefix {
        let q = req
            .uri()
            .query()
            .map(|q| format!("?{q}"))
            .unwrap_or_default();
        let mut r = text(StatusCode::MOVED_PERMANENTLY, "");
        if let Ok(v) = HeaderValue::from_str(&format!("{}/{q}", m.prefix)) {
            r.headers_mut().insert(header::LOCATION, v);
        }
        return r;
    }
    handlers::serve_php_at(
        &m.root, &m.pool, req, peer, host, port, &m.prefix, &m.index, https,
    )
    .await
}

pub async fn serve_https(listener: TcpListener, cfg: Arc<ServerConfig>, router: Router) {
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(443);
    let acceptor = TlsAcceptor::from(cfg);
    loop {
        let Ok((tcp, peer)) = listener.accept().await else {
            continue;
        };
        let (acceptor, router) = (acceptor.clone(), router.clone());
        tokio::spawn(async move {
            let Ok(tls) = acceptor.accept(tcp).await else {
                return;
            };
            let svc = service_fn(move |req| handle(req, router.clone(), peer, port));
            let _ = auto::Builder::new(TokioExecutor::new())
                .serve_connection_with_upgrades(TokioIo::new(tls), svc)
                .await;
        });
    }
}

/// Plain HTTP: redirect to https://<host>[:https_port]<path>.
pub async fn serve_http_redirect(listener: TcpListener, https_port: u16, router: Router) {
    let listener_port = listener.local_addr().map(|a| a.port()).unwrap_or(80);
    loop {
        let Ok((tcp, peer)) = listener.accept().await else {
            continue;
        };
        let router = router.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req: Request<Incoming>| {
                let router = router.clone();
                async move {
                    let hh = req
                        .headers()
                        .get(header::HOST)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let local = hh
                        .rsplit_once(':')
                        .filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit()))
                        .map(|(h, _)| h)
                        .unwrap_or(&hh)
                        .to_ascii_lowercase();
                    if router.is_starting() {
                        return Ok::<_, hyper::Error>(crate::starting_page());
                    }
                    if let Some(m) = router.mount_for(&local, req.uri().path()) {
                        return Ok::<_, hyper::Error>(
                            serve_mount(m, req, peer, &local, listener_port, false).await,
                        );
                    }
                    let host = req
                        .headers()
                        .get(header::HOST)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .rsplit_once(':')
                        .map(|(h, _)| h.to_string())
                        .unwrap_or_else(|| {
                            req.headers()
                                .get(header::HOST)
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("")
                                .to_string()
                        });
                    let port = if https_port == 443 {
                        String::new()
                    } else {
                        format!(":{https_port}")
                    };
                    let loc = format!(
                        "https://{host}{port}{}",
                        req.uri()
                            .path_and_query()
                            .map(|p| p.as_str())
                            .unwrap_or("/")
                    );
                    let mut r = text(StatusCode::MOVED_PERMANENTLY, "");
                    if let Ok(v) = HeaderValue::from_str(&loc) {
                        r.headers_mut().insert(header::LOCATION, v);
                    }
                    Ok::<_, hyper::Error>(r)
                }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(tcp), svc)
                .await;
        });
    }
}
