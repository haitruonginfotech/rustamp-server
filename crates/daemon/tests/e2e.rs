use std::{path::PathBuf, sync::Arc};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use rustamp_core::Config;
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::{CertificateDer, ServerName, pem::PemObject};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rustamp-dtest-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn api(port: u16, token: &str, method: Method, path: &str, body: Option<Value>, host: Option<&str>) -> (StatusCode, Value) {
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (mut s, c) = hyper::client::conn::http1::handshake(TokioIo::new(tcp)).await.unwrap();
    tokio::spawn(c);
    let mut b = Request::builder().method(method).uri(path).header("host", host.map(String::from).unwrap_or(format!("127.0.0.1:{port}")));
    if !token.is_empty() {
        b = b.header("authorization", format!("Bearer {token}"));
    }
    let req = b.body(Full::new(Bytes::from(body.map(|v| v.to_string()).unwrap_or_default()))).unwrap();
    let res = s.send_request(req).await.unwrap();
    let st = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (st, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn https_get(port: u16, ca_pem: &str, host: &str, path: &str) -> (StatusCode, String) {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from_pem_slice(ca_pem.as_bytes()).unwrap()).unwrap();
    let mut c = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions().unwrap()
        .with_root_certificates(roots).with_no_client_auth();
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let io = TlsConnector::from(Arc::new(c)).connect(ServerName::try_from(host.to_string()).unwrap(), tcp).await.unwrap();
    let (mut s, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await.unwrap();
    tokio::spawn(conn);
    let req = Request::builder().uri(path).header("host", host).body(Full::new(Bytes::new())).unwrap();
    let res = s.send_request(req).await.unwrap();
    let st = res.status();
    (st, String::from_utf8_lossy(&res.into_body().collect().await.unwrap().to_bytes()).into_owned())
}

#[tokio::test]
async fn full_lifecycle_through_control_api() {
    let dir = tmp("data");
    let www = tmp("www");
    std::fs::write(www.join("index.html"), "hello from rustamp").unwrap();
    let cfg = Config { http_port: 18081, https_port: 18444, control_port: 18099, sites: vec![] };
    rustamp_core::save(&dir, &cfg).unwrap();

    let running = rustamp_daemon::start(&dir).await.unwrap();
    let token = running.daemon.token.clone();
    let ca_pem = running.daemon.ca_pem().to_string();

    // auth and host pinning
    assert_eq!(api(18099, "", Method::GET, "/api/status", None, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api(18099, "wrong-token", Method::GET, "/api/status", None, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(api(18099, &token, Method::GET, "/api/status", None, Some("evil.example:18099")).await.0, StatusCode::FORBIDDEN);

    // add static site
    let body = json!({"domain": "Demo", "kind": "static", "root": www});
    assert_eq!(api(18099, &token, Method::POST, "/api/sites", Some(body.clone()), None).await.0, StatusCode::CREATED);
    assert_eq!(api(18099, &token, Method::POST, "/api/sites", Some(body), None).await.0, StatusCode::CONFLICT);
    assert_eq!(
        api(18099, &token, Method::POST, "/api/sites", Some(json!({"domain": "bad name", "kind": "static", "root": www})), None).await.0,
        StatusCode::BAD_REQUEST
    );
    let (_, st) = api(18099, &token, Method::GET, "/api/status", None, None).await;
    assert_eq!(st["sites"][0]["domain"], "demo.test");
    assert_eq!(st["sites"][0]["url"], "https://demo.test:18444");
    assert_eq!(st["sites"][0]["running"], true);

    // served over TLS with the daemon's CA
    let (s, b) = https_get(18444, &ca_pem, "demo.test", "/").await;
    assert_eq!((s, b.as_str()), (StatusCode::OK, "hello from rustamp"));

    // the std-only client used by the CLI/desktop app works against the live daemon
    let d2 = dir.clone();
    let v = tokio::task::spawn_blocking(move || rustamp_core::control::call_with(&d2, "GET", "/api/status", None)).await.unwrap().unwrap();
    assert_eq!(v["sites"][0]["domain"], "demo.test");

    // persisted: a fresh load sees the site
    assert_eq!(rustamp_core::load(&dir).unwrap().sites.len(), 1);

    // remove: registry only, files stay
    assert_eq!(api(18099, &token, Method::DELETE, "/api/sites/demo.test", None, None).await.0, StatusCode::OK);
    assert!(www.join("index.html").exists());
    assert_eq!(api(18099, &token, Method::DELETE, "/api/sites/demo.test", None, None).await.0, StatusCode::NOT_FOUND);

    // php site with a missing runtime reports an error instead of crashing
    let php = json!({"domain": "app", "kind": "php", "root": www, "php_dir": www});
    assert_eq!(api(18099, &token, Method::POST, "/api/sites", Some(php), None).await.0, StatusCode::CREATED);
    let (_, st) = api(18099, &token, Method::GET, "/api/status", None, None).await;
    assert_eq!(st["sites"][0]["running"], false);
    assert!(st["sites"][0]["error"].as_str().unwrap().contains("not found"));

    // doctor lists our own ports as ours
    let (_, d) = api(18099, &token, Method::GET, "/api/doctor", None, None).await;
    let ports = d["ports"].as_array().unwrap();
    assert!(ports.iter().any(|p| p["port"] == 18444));
    // graceful shutdown request is accepted and signalled
    let waiter = tokio::spawn({ let d = running.daemon.clone(); async move { d.shutdown.notified().await } });
    tokio::task::yield_now().await;
    assert_eq!(api(18099, &token, Method::POST, "/api/shutdown", None, None).await.0, StatusCode::OK);
    tokio::time::timeout(std::time::Duration::from_secs(2), waiter).await.expect("shutdown signalled").unwrap();
    for t in running.tasks { t.abort(); }
}
