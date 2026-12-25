#![allow(deprecated)] // rustls ring provider: fine for loopback test certificates
use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::{Request, StatusCode, header};
use hyper_util::rt::TokioIo;
use rustamp_gateway::*;
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::ServerName;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::TlsConnector;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rustamp-gwtest-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Fake php-cgi: reads the FastCGI request, answers with the params it saw.
async fn fake_php() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            tokio::spawn(async move {
                let (mut params, mut stdin) = (Vec::new(), Vec::new());
                loop {
                    let mut h = [0u8; 8];
                    if s.read_exact(&mut h).await.is_err() {
                        return;
                    }
                    let len = u16::from_be_bytes([h[4], h[5]]) as usize;
                    let mut d = vec![0u8; len + h[6] as usize];
                    s.read_exact(&mut d).await.unwrap();
                    d.truncate(len);
                    match h[1] {
                        4 => params.extend(d),
                        5 if d.is_empty() => break,
                        5 => stdin.extend(d),
                        _ => {}
                    }
                }
                let text = String::from_utf8_lossy(&params).into_owned();
                let out = format!(
                    "Status: 201 Created\r\nX-Test: yes\r\nContent-Type: text/plain\r\n\r\nstdin={} params_has_script={}",
                    String::from_utf8_lossy(&stdin),
                    text.contains("SCRIPT_FILENAME")
                );
                for (ty, data) in [(6u8, out.as_bytes().to_vec()), (6, vec![]), (3, vec![0; 8])] {
                    let mut r = vec![1, ty, 0, 1];
                    r.extend((data.len() as u16).to_be_bytes());
                    r.extend([0, 0]);
                    r.extend(data);
                    s.write_all(&r).await.unwrap();
                }
            });
        }
    });
    addr
}

struct Env {
    gw: SocketAddr,
    roots: RootCertStore,
}

async fn env(router: Router, ca: Arc<LocalCa>) -> Env {
    let cfg = tls_config(ca.clone(), router.clone());
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw = l.local_addr().unwrap();
    tokio::spawn(serve_https(l, cfg, router));
    let mut roots = RootCertStore::empty();
    roots.add(ca.cert_der.clone()).unwrap();
    Env { gw, roots }
}

async fn request(
    e: &Env,
    host: &str,
    method: &str,
    path: &str,
    body: &'static str,
) -> (StatusCode, hyper::HeaderMap, String) {
    let mut c =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(e.roots.clone())
            .with_no_client_auth();
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    let tcp = TcpStream::connect(e.gw).await.unwrap();
    let io = TlsConnector::from(Arc::new(c))
        .connect(ServerName::try_from(host.to_string()).unwrap(), tcp)
        .await
        .unwrap();
    let (mut s, c) = hyper::client::conn::http1::handshake(TokioIo::new(io))
        .await
        .unwrap();
    tokio::spawn(c);
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, host)
        .body(http_body_util::Full::new(Bytes::from(body)))
        .unwrap();
    let res = s.send_request(req).await.unwrap();
    let (st, h) = (res.status(), res.headers().clone());
    let b = res.into_body().collect().await.unwrap().to_bytes();
    (st, h, String::from_utf8_lossy(&b).into_owned())
}

#[tokio::test]
async fn static_site_serves_and_blocks_traversal() {
    let root = tmp("static");
    std::fs::write(root.join("index.html"), "<h1>hi</h1>").unwrap();
    std::fs::write(root.join("a b.css"), "body{}").unwrap();
    let router = Router::default();
    router.set("s.test", Backend::Static { root: root.clone() });
    let ca = Arc::new(LocalCa::generate("test"));
    let e = env(router, ca).await;
    let (st, h, b) = request(&e, "s.test", "GET", "/", "").await;
    assert_eq!((st, b.as_str()), (StatusCode::OK, "<h1>hi</h1>"));
    assert!(
        h[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let (st, h, _) = request(&e, "s.test", "GET", "/a%20b.css", "").await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        h[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/css")
    );
    assert_eq!(
        request(&e, "s.test", "GET", "/nope", "").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(&e, "s.test", "GET", "/%2e%2e/secret", "").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&e, "s.test", "POST", "/", "x").await.0,
        StatusCode::METHOD_NOT_ALLOWED
    );
}

#[tokio::test]
async fn php_site_uses_fastcgi_and_front_controller() {
    let root = tmp("php");
    std::fs::write(root.join("index.php"), "<?php").unwrap();
    std::fs::write(root.join("style.css"), "x").unwrap();
    let pool = Arc::new(FcgiPool::new(vec![fake_php().await, fake_php().await]));
    let router = Router::default();
    router.set("p.test", Backend::Php { root, pool });
    let e = env(router, Arc::new(LocalCa::generate("test"))).await;
    // explicit script, with POST body
    let (st, h, b) = request(&e, "p.test", "POST", "/index.php?x=1", "payload").await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(h["x-test"], "yes");
    assert_eq!(b, "stdin=payload params_has_script=true");
    // pretty URL → front controller
    let (st, _, b) = request(&e, "p.test", "GET", "/blog/hello", "").await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(b.contains("params_has_script=true"));
    // real static asset is served directly, not through PHP
    let (st, _, b) = request(&e, "p.test", "GET", "/style.css", "").await;
    assert_eq!((st, b.as_str()), (StatusCode::OK, "x"));
}

#[tokio::test]
async fn php_worker_down_gives_502() {
    let root = tmp("php502");
    std::fs::write(root.join("index.php"), "<?php").unwrap();
    let pool = Arc::new(FcgiPool::new(vec!["127.0.0.1:1".parse().unwrap()]));
    let router = Router::default();
    router.set("d.test", Backend::Php { root, pool });
    let e = env(router, Arc::new(LocalCa::generate("test"))).await;
    assert_eq!(
        request(&e, "d.test", "GET", "/", "").await.0,
        StatusCode::BAD_GATEWAY
    );
}

#[tokio::test]
async fn ca_persists_and_reloaded_ca_still_validates() {
    let dir = tmp("ca");
    let a = LocalCa::load_or_create(&dir, "test").unwrap();
    let b = LocalCa::load_or_create(&dir, "test").unwrap();
    assert_eq!(a.cert_pem, b.cert_pem, "CA must be stable across restarts");
    // a leaf issued by the RELOADED CA must validate against the original cert
    let router = Router::default();
    let root = tmp("careload");
    std::fs::write(root.join("index.html"), "ok").unwrap();
    router.set("r.test", Backend::Static { root });
    let cfg = tls_config(Arc::new(b), router.clone());
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw = l.local_addr().unwrap();
    tokio::spawn(serve_https(l, cfg, router));
    let mut roots = RootCertStore::empty();
    roots.add(a.cert_der.clone()).unwrap();
    let e = Env { gw, roots };
    assert_eq!(request(&e, "r.test", "GET", "/", "").await.2, "ok");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("ca.key"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[tokio::test]
async fn http_redirect_keeps_path() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(serve_http_redirect(l, 8444, Router::default()));
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(b"GET /p?q=1 HTTP/1.1\r\nHost: a.test:8081\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    assert!(out.starts_with("HTTP/1.1 301"), "{out}");
    assert!(
        out.to_lowercase()
            .contains("location: https://a.test:8444/p?q=1"),
        "{out}"
    );
}

#[tokio::test]
async fn unknown_host_gets_no_certificate() {
    let router = Router::default();
    let ca = Arc::new(LocalCa::generate("test"));
    let e = env(router, ca).await;
    let mut c =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(e.roots.clone())
            .with_no_client_auth();
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    let tcp = TcpStream::connect(e.gw).await.unwrap();
    assert!(
        TlsConnector::from(Arc::new(c))
            .connect(ServerName::try_from("x.test".to_string()).unwrap(), tcp)
            .await
            .is_err()
    );
    let _ = Empty::<Bytes>::new();
}
