#![allow(deprecated)] // rustls ring provider: fine for loopback test certificates
//! End-to-end tests. They fake runtimes with symlinks to /usr/bin/*, so they only build and run on Unix.
#![cfg(unix)]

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

async fn api(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
    host: Option<&str>,
) -> (StatusCode, Value) {
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (mut s, c) = hyper::client::conn::http1::handshake(TokioIo::new(tcp))
        .await
        .unwrap();
    tokio::spawn(c);
    let mut b = Request::builder().method(method).uri(path).header(
        "host",
        host.map(String::from)
            .unwrap_or(format!("127.0.0.1:{port}")),
    );
    if !token.is_empty() {
        b = b.header("authorization", format!("Bearer {token}"));
    }
    let req = b
        .body(Full::new(Bytes::from(
            body.map(|v| v.to_string()).unwrap_or_default(),
        )))
        .unwrap();
    let res = s.send_request(req).await.unwrap();
    let st = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (st, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn https_get(port: u16, ca_pem: &str, host: &str, path: &str) -> (StatusCode, String) {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(ca_pem.as_bytes()).unwrap())
        .unwrap();
    let mut c =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let io = TlsConnector::from(Arc::new(c))
        .connect(ServerName::try_from(host.to_string()).unwrap(), tcp)
        .await
        .unwrap();
    let (mut s, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io))
        .await
        .unwrap();
    tokio::spawn(conn);
    let req = Request::builder()
        .uri(path)
        .header("host", host)
        .body(Full::new(Bytes::new()))
        .unwrap();
    let res = s.send_request(req).await.unwrap();
    let st = res.status();
    (
        st,
        String::from_utf8_lossy(&res.into_body().collect().await.unwrap().to_bytes()).into_owned(),
    )
}

#[tokio::test]
async fn full_lifecycle_through_control_api() {
    let dir = tmp("data");
    let www = tmp("www");
    std::fs::write(www.join("index.html"), "hello from rustamp").unwrap();
    let cfg = Config {
        http_port: 18081,
        https_port: 18444,
        control_port: 18099,
        sites: vec![],
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();

    let running = rustamp_daemon::start(&dir).await.unwrap();
    let token = running.daemon.token.clone();
    let ca_pem = running.daemon.ca_pem().to_string();

    // auth and host pinning
    assert_eq!(
        api(18099, "", Method::GET, "/api/status", None, None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        api(18099, "wrong-token", Method::GET, "/api/status", None, None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        api(
            18099,
            &token,
            Method::GET,
            "/api/status",
            None,
            Some("evil.example:18099")
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    // add static site
    let body = json!({"domain": "Demo", "kind": "static", "root": www});
    assert_eq!(
        api(
            18099,
            &token,
            Method::POST,
            "/api/sites",
            Some(body.clone()),
            None
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        api(18099, &token, Method::POST, "/api/sites", Some(body), None)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api(
            18099,
            &token,
            Method::POST,
            "/api/sites",
            Some(json!({"domain": "bad name", "kind": "static", "root": www})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, st) = api(18099, &token, Method::GET, "/api/status", None, None).await;
    assert_eq!(st["sites"][0]["domain"], "demo.local");
    assert_eq!(st["sites"][0]["url"], "https://demo.local:18444");
    assert_eq!(st["sites"][0]["running"], true);

    // served over TLS with the daemon's CA
    let (s, b) = https_get(18444, &ca_pem, "demo.local", "/").await;
    assert_eq!((s, b.as_str()), (StatusCode::OK, "hello from rustamp"));

    // the std-only client used by the CLI/desktop app works against the live daemon
    let d2 = dir.clone();
    let v = tokio::task::spawn_blocking(move || {
        rustamp_core::control::call_with(&d2, "GET", "/api/status", None)
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(v["sites"][0]["domain"], "demo.local");

    // persisted: a fresh load sees the site
    assert_eq!(rustamp_core::load(&dir).unwrap().sites.len(), 1);

    // remove: registry only, files stay
    assert_eq!(
        api(
            18099,
            &token,
            Method::DELETE,
            "/api/sites/demo.local",
            None,
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert!(www.join("index.html").exists());
    assert_eq!(
        api(
            18099,
            &token,
            Method::DELETE,
            "/api/sites/demo.local",
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    // php site with a missing runtime reports an error instead of crashing
    let php = json!({"domain": "app", "kind": "php", "root": www, "php_dir": www});
    assert_eq!(
        api(18099, &token, Method::POST, "/api/sites", Some(php), None)
            .await
            .0,
        StatusCode::CREATED
    );
    let (_, st) = api(18099, &token, Method::GET, "/api/status", None, None).await;
    assert_eq!(st["sites"][0]["running"], false);
    assert!(
        st["sites"][0]["error"]
            .as_str()
            .unwrap()
            .contains("not found")
    );

    // doctor lists our own ports as ours
    let (_, d) = api(18099, &token, Method::GET, "/api/doctor", None, None).await;
    let ports = d["ports"].as_array().unwrap();
    assert!(ports.iter().any(|p| p["port"] == 18444));
    // graceful shutdown request is accepted and signalled
    let waiter = tokio::spawn({
        let d = running.daemon.clone();
        async move { d.shutdown.notified().await }
    });
    tokio::task::yield_now().await;
    assert_eq!(
        api(18099, &token, Method::POST, "/api/shutdown", None, None)
            .await
            .0,
        StatusCode::OK
    );
    tokio::time::timeout(std::time::Duration::from_secs(2), waiter)
        .await
        .expect("shutdown signalled")
        .unwrap();
    for t in running.tasks {
        t.abort();
    }
}

#[tokio::test]
async fn php_manager_and_default_site_folder() {
    let dir = tmp("data2");
    let root = tmp("root2");
    let cfg = Config {
        http_port: 18082,
        https_port: 18445,
        control_port: 18100,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let token = running.daemon.token.clone();
    let t = token.as_str();

    // settings + layout
    let (s, v) = api(18100, t, Method::GET, "/api/settings", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["data_root"], json!(root));
    let (_, v) = api(18100, t, Method::GET, "/api/php", None, None).await;
    assert_eq!(v["installed"].as_array().unwrap().len(), 0);
    assert!(
        root.join("bin").join("php").is_dir()
            && root.join("bin").join("nodejs").is_dir()
            && root.join("www").is_dir()
    );

    // adding a php site before any PHP exists is a clear error
    let (s, v) = api(
        18100,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "blog", "kind": "php"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("no PHP installed"));

    // a build dropped in by hand is picked up
    let b1 = root.join("bin").join("php").join("php-8.2.1-nts");
    let b2 = root.join("bin").join("php").join("php-8.4.2-nts");
    for b in [&b1, &b2] {
        std::fs::create_dir_all(b.join("ext")).unwrap();
        std::fs::write(b.join(rustamp_daemon::php::php_cgi_name()), "").unwrap();
        std::fs::write(
            b.join("php.ini-development"),
            ";extension=curl\n;extension=mbstring\nmemory_limit = 128M\n",
        )
        .unwrap();
    }
    let (_, v) = api(18100, t, Method::GET, "/api/php", None, None).await;
    assert_eq!(v["installed"][0]["version"], "8.4.2");
    assert_eq!(v["default"], "php-8.4.2-nts"); // newest until one is ticked

    // tick a default
    let (s, v) = api(
        18100,
        t,
        Method::POST,
        "/api/php/default",
        Some(json!({"id": "php-8.2.1-nts"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["default"], "php-8.2.1-nts");
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/php/default",
            Some(json!({"id": "../x"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/php/default",
            Some(json!({"id": "nope"})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    // php.ini is created on first use; extensions and quick settings edit it
    let (_, v) = api(
        18100,
        t,
        Method::GET,
        "/api/php/php-8.2.1-nts/ini",
        None,
        None,
    )
    .await;
    assert!(v["content"].as_str().unwrap().contains("memory_limit"));
    assert!(b1.join("php.ini").is_file());
    let (s, v) = api(
        18100,
        t,
        Method::POST,
        "/api/php/php-8.2.1-nts/extensions",
        Some(json!({"name": "curl", "enabled": true})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        v["extensions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "curl" && e["enabled"] == true)
    );
    let (s, _) = api(
        18100,
        t,
        Method::PUT,
        "/api/php/php-8.2.1-nts/settings",
        Some(json!({"settings": {"memory_limit": "512M"}})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (_, v) = api(
        18100,
        t,
        Method::GET,
        "/api/php/php-8.2.1-nts/settings",
        None,
        None,
    )
    .await;
    assert_eq!(v["settings"]["memory_limit"], "512M");
    assert_eq!(
        api(
            18100,
            t,
            Method::PUT,
            "/api/php/php-8.2.1-nts/settings",
            Some(json!({"settings": {"memory_limit": "1;evil"}})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::PUT,
            "/api/php/php-8.2.1-nts/settings",
            Some(json!({"settings": {"auto_prepend_file": "x"}})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::GET,
            "/api/php/..%2f..%2fx/ini",
            None,
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, _) = api(
        18100,
        t,
        Method::PUT,
        "/api/php/php-8.2.1-nts/ini",
        Some(json!({"content": "memory_limit = 64M\n"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        std::fs::read_to_string(b1.join("php.ini")).unwrap(),
        "memory_limit = 64M\n"
    );

    // new php site without a folder or runtime: gets <root>/www/<name> and the default PHP
    let (s, v) = api(
        18100,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "blog", "kind": "php"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(v["domain"], "blog.local");
    assert!(
        root.join("www")
            .join("blog")
            .join("website")
            .join("index.php")
            .is_file()
    );
    let (_, st) = api(18100, t, Method::GET, "/api/status", None, None).await;
    assert_eq!(st["sites"][0]["php_dir"], json!(b1));
    // change the PHP a running site uses
    let (s, v) = api(
        18100,
        t,
        Method::POST,
        "/api/sites/blog.local/php",
        Some(json!({"id": "php-8.4.2-nts"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, st) = api(18100, t, Method::GET, "/api/status", None, None).await;
    assert_eq!(st["sites"][0]["php_dir"], json!(b2));
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/blog.local/php",
            Some(json!({"id": "php-9.9.9"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/blog.local/php",
            Some(json!({"id": "../../x"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/nope.local/php",
            Some(json!({"id": "php-8.2.1-nts"})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/blog.local/php",
            Some(json!({"id": "php-8.2.1-nts"})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    // favicon: none yet, then a file in the site
    let (_, v) = api(
        18100,
        t,
        Method::GET,
        "/api/sites/blog.local/favicon",
        None,
        None,
    )
    .await;
    assert!(v["data"].is_null(), "{v}");
    std::fs::write(
        root.join("www")
            .join("blog")
            .join("website")
            .join("favicon.ico"),
        vec![1u8; 300],
    )
    .unwrap();
    let (_, v) = api(
        18100,
        t,
        Method::GET,
        "/api/sites/blog.local/favicon",
        None,
        None,
    )
    .await;
    assert!(
        v["data"]
            .as_str()
            .unwrap()
            .starts_with("data:image/x-icon;base64,"),
        "{v}"
    );
    // disk usage of a project
    std::fs::write(
        root.join("www")
            .join("blog")
            .join("website")
            .join("big.bin"),
        vec![0u8; 5000],
    )
    .unwrap();
    let (s, v) = api(
        18100,
        t,
        Method::GET,
        "/api/sites/blog.local/usage",
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(
        v["folder_bytes"].as_u64().unwrap() >= 5000
            && v["files"].as_u64().unwrap() >= 2
            && v["partial"] == json!(false),
        "{v}"
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::GET,
            "/api/sites/nope.local/usage",
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // switch a site off and on
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/blog.local/power",
            Some(json!({"on": false})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, st) = api(18100, t, Method::GET, "/api/status", None, None).await;
    assert_eq!(st["sites"][0]["stopped"], json!(true));
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/nope.local/power",
            Some(json!({"on": true})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/blog.local/power",
            Some(json!({})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/blog.local/power",
            Some(json!({"on": true})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, st) = api(18100, t, Method::GET, "/api/status", None, None).await;
    assert_eq!(st["sites"][0]["stopped"], json!(false));
    // activity log: the switch above and the PHP start are recorded, and the filters work
    let (s, v) = api(
        18100,
        t,
        Method::GET,
        "/api/logs?site=blog.local&q=switched",
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let rows = v["entries"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|e| e["msg"] == "site switched off" && e["source"] == "system"),
        "{v}"
    );
    let last = v["last"].as_u64().unwrap();
    let (_, v) = api(
        18100,
        t,
        Method::GET,
        &format!("/api/logs?after={last}&site=blog.local&source=nope"),
        None,
        None,
    )
    .await;
    assert!(v["entries"].as_array().unwrap().is_empty());
    let (s, v) = api(18100, t, Method::GET, "/api/logs/files", None, None).await;
    assert!(s == StatusCode::OK && v["files"].is_array(), "{v}");
    assert_eq!(
        api(
            18100,
            t,
            Method::GET,
            "/api/logs/file?name=..%2Fcontrol.json",
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/logs/clear",
            Some(json!({"file": "nope.log"})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // static site, default folder
    let (s, _) = api(
        18100,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "docs", "kind": "static"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    // a static site has no PHP version to change
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/docs.local/php",
            Some(json!({"id": "php-8.2.1-nts"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert!(
        root.join("www")
            .join("docs")
            .join("website")
            .join("index.html")
            .is_file()
    );
    // a folder you point at: empty → gets public/ (when the app asks for it); with files and no public/ → used as it is
    let empty = root.join("www").join("proj");
    std::fs::create_dir_all(&empty).unwrap();
    let (s, _) = api(
        18100,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "proj", "kind": "static", "root": empty, "public": true})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    assert!(empty.join("website").is_dir());
    let full = root.join("www").join("legacy");
    std::fs::create_dir_all(&full).unwrap();
    std::fs::write(full.join("index.html"), "old site").unwrap();
    let (s, _) = api(
        18100,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "legacy", "kind": "static", "root": full, "public": true})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    assert!(!full.join("public").exists());
    // removing: plan, folder deletion only inside www, database untouched when not asked
    let (s, v) = api(
        18100,
        t,
        Method::GET,
        "/api/sites/blog.local/remove-plan",
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["deletable"], true);
    assert!(v["project"].as_str().unwrap().ends_with("blog"));
    let (s, v) = api(
        18100,
        t,
        Method::POST,
        "/api/sites/blog.local/remove",
        Some(json!({"files": true})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["removed_files"], true);
    assert!(!root.join("www").join("blog").exists());
    let (s, _) = api(
        18100,
        t,
        Method::POST,
        "/api/sites/docs.local/remove",
        Some(json!({})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        root.join("www")
            .join("docs")
            .join("website")
            .join("index.html")
            .is_file()
    );
    let outside = tmp("outside_site");
    std::fs::write(outside.join("index.html"), "mine").unwrap();
    let (s, _) = api(
        18100,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "outside", "kind": "static", "root": outside})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    let (_, v) = api(
        18100,
        t,
        Method::GET,
        "/api/sites/outside.local/remove-plan",
        None,
        None,
    )
    .await;
    assert_eq!(v["deletable"], false);
    let (s, _) = api(
        18100,
        t,
        Method::POST,
        "/api/sites/outside.local/remove",
        Some(json!({"files": true})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(outside.join("index.html").is_file());
    assert_eq!(
        api(
            18100,
            t,
            Method::POST,
            "/api/sites/nope.local/remove",
            Some(json!({})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    for t in running.tasks {
        t.abort();
    }
}

#[tokio::test]
async fn stack_move_from_localwp_into_bin() {
    let dir = tmp("data3");
    let root = tmp("root3");
    let appdata = tmp("appdata3");
    // SAFETY: test-only; only this test reads APPDATA-dependent discovery for mysql.
    unsafe { std::env::set_var("APPDATA", &appdata) };
    let build = appdata
        .join("Local")
        .join("lightning-services")
        .join("mysql-8.0.35+4");
    let exe_dir = build.join("bin").join("win64").join("bin");
    std::fs::create_dir_all(&exe_dir).unwrap();
    let mysqld = rustamp_daemon::stack::kind("mysql").unwrap().exe_name();
    std::fs::write(exe_dir.join(&mysqld), "").unwrap();
    let cfg = Config {
        http_port: 18083,
        https_port: 18446,
        control_port: 18101,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();

    let (s, v) = api(18101, t, Method::GET, "/api/stack/mysql", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["installed"].as_array().unwrap().len(), 0);
    assert_eq!(v["external"][0]["origin"], "LocalWP");
    assert!(
        root.join("bin").join("mysql").is_dir()
            && root.join("bin").join("nginx").is_dir()
            && root.join("bin").join("apache").is_dir()
    );
    assert_eq!(
        api(18101, t, Method::GET, "/api/stack/redis", None, None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    // not something the scan reported
    assert_eq!(
        api(
            18101,
            t,
            Method::POST,
            "/api/stack/mysql/import",
            Some(json!({"build": "/etc"})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let (s, v) = api(
        18101,
        t,
        Method::POST,
        "/api/stack/mysql/import",
        Some(json!({"build": build})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["id"], "mysql-8.0.35-4");
    assert!(
        root.join("bin")
            .join("mysql")
            .join("mysql-8.0.35-4")
            .join("bin")
            .join("win64")
            .join("bin")
            .join(&mysqld)
            .is_file()
    );
    assert!(!build.exists());
    assert_eq!(v["overview"]["installed"][0]["version"], "8.0.35");
    // Default: the only build is marked; picking an unknown or invalid one is refused; a valid pick sticks.
    assert_eq!(v["overview"]["installed"][0]["is_default"], true);
    assert_eq!(
        api(
            18101,
            t,
            Method::POST,
            "/api/stack/mysql/default",
            Some(json!({"id": "nope"})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(
            18101,
            t,
            Method::POST,
            "/api/stack/mysql/default",
            Some(json!({"id": "../x"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, v) = api(
        18101,
        t,
        Method::POST,
        "/api/stack/mysql/default",
        Some(json!({"id": "mysql-8.0.35-4"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["installed"][0]["is_default"], true);
    assert_eq!(
        running
            .daemon
            .config()
            .await
            .defaults
            .get("mysql")
            .map(String::as_str),
        Some("mysql-8.0.35-4")
    );
    for t in running.tasks {
        t.abort();
    }
}

/// Starts a real MariaDB (only when the system one is installed, e.g. in CI containers).
#[tokio::test]
async fn database_server_start_create_stop() {
    let sbin = std::path::Path::new("/usr/sbin/mariadbd");
    if !sbin.is_file() {
        eprintln!("skipped: no system mariadbd");
        return;
    }
    let dir = tmp("data4");
    let root = tmp("root4");
    let build = root
        .join("bin")
        .join("mariadb")
        .join("mariadb-10.11.0-linux");
    fake_mariadb(&build, sbin);
    let cfg = Config {
        http_port: 18084,
        https_port: 18447,
        control_port: 18102,
        db_port: 18307,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();

    let (s, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v["engines"][0]["key"], "mariadb/mariadb-10.11.0-linux",
        "{v}"
    );
    let (s, v) = api(18102, t, Method::POST, "/api/db/stop", None, None).await; // it started by itself with the app
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = api(18102, t, Method::POST, "/api/db/start", None, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(
        root.join("data")
            .join("mariadb-10.11")
            .join("mysql")
            .is_dir()
    );
    let (_, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    assert_eq!(v["running"], true);
    assert_eq!(v["port"], 18307);
    // create a database; bad names are refused
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/databases",
            Some(json!({"name": "a`; drop"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/db/databases",
        Some(json!({"name": "shop_1"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    assert_eq!(v["databases"], json!(["shop_1"]));
    assert_eq!(v["database_details"][0]["name"], "shop_1", "{v}");
    assert_eq!(
        v["database_details"][0]["collation"], "utf8mb4_unicode_ci",
        "{v}"
    );
    // update (collation), create with another collation, drop; the server's own schemas are untouchable
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/db/databases/alter",
        Some(json!({"name": "shop_1", "collation": "utf8mb4_general_ci"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/databases/alter",
            Some(json!({"name": "mysql", "collation": "utf8mb4_general_ci"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/databases/drop",
            Some(json!({"name": "mysql"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/databases",
            Some(json!({"name": "blog", "collation": "utf8mb4_bin"})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    let d = v["database_details"].as_array().unwrap();
    assert_eq!(
        d.iter().find(|x| x["name"] == "shop_1").unwrap()["collation"],
        "utf8mb4_general_ci",
        "{v}"
    );
    assert_eq!(
        d.iter().find(|x| x["name"] == "blog").unwrap()["collation"],
        "utf8mb4_bin",
        "{v}"
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/databases/drop",
            Some(json!({"name": "blog"})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    assert_eq!(v["databases"], json!(["shop_1"]));
    // MCP: read-only by default, small capped answers, imports stream a file
    let q = |db: &str, sql: &str| json!({ "database": db, "sql": sql });
    let (_, v) = api(18102, t, Method::GET, "/api/mcp", None, None).await;
    assert_eq!(v["write"], false, "{v}");
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("shop_1", "SELECT 1 AS one, 'x\ty' AS two")),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["columns"], json!(["one", "two"]));
    assert_eq!(v["rows"][0][0], "1");
    for bad in [
        "CREATE TABLE t (id INT)",
        "select 1; drop table t",
        "SELECT 1 INTO OUTFILE '/tmp/rustamp-nope'",
    ] {
        let (s, v) = api(
            18102,
            t,
            Method::POST,
            "/api/mcp/query",
            Some(q("shop_1", bad)),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{bad}: {v}");
    }
    assert_eq!(
        api(
            18102,
            t,
            Method::PUT,
            "/api/mcp",
            Some(json!({ "rows": 3 })),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, v) = api(
        18102,
        t,
        Method::PUT,
        "/api/mcp",
        Some(json!({ "write": true, "rows": 10 })),
        None,
    )
    .await;
    assert!(
        s == StatusCode::OK && v["write"] == true && v["rows"] == 10,
        "{v}"
    );
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q(
            "shop_1",
            "CREATE TABLE notes (id INT PRIMARY KEY, body TEXT)",
        )),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let values: Vec<String> = (1..=25)
        .map(|i| {
            format!(
                "({i}, '{}')",
                if i == 1 {
                    "z".repeat(1000)
                } else {
                    format!("row {i}")
                }
            )
        })
        .collect();
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q(
            "shop_1",
            &format!("INSERT INTO notes VALUES {}", values.join(",")),
        )),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("shop_1", "SELECT * FROM notes ORDER BY id")),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["rows"].as_array().unwrap().len(), 10, "{v}");
    assert_eq!(v["truncated"], true);
    assert!(
        v["rows"][0][1].as_str().unwrap().contains("(+700 chars)"),
        "{v}"
    );
    let (_, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("shop_1", "SELECT COUNT(*) AS n FROM notes")),
        None,
    )
    .await;
    assert_eq!(v["rows"][0][0], "25", "{v}");
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("shop_1", "SELECT nope FROM notes")),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("nope"), "{v}");
    // the schema queries `rustamp mcp` sends (list_databases / list_tables / describe_table / find_in_schema) work on a real server
    for (sql, first) in [
        (
            "SELECT s.SCHEMA_NAME AS name, COUNT(t.TABLE_NAME) AS tables, ROUND(COALESCE(SUM(t.DATA_LENGTH + t.INDEX_LENGTH), 0) / 1048576, 1) AS size_mb FROM information_schema.SCHEMATA s LEFT JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = s.SCHEMA_NAME WHERE s.SCHEMA_NAME NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') GROUP BY s.SCHEMA_NAME ORDER BY s.SCHEMA_NAME",
            "shop_1",
        ),
        (
            "SELECT TABLE_NAME AS name, ENGINE AS engine, TABLE_ROWS AS est_rows, ROUND((DATA_LENGTH + INDEX_LENGTH) / 1024) AS size_kb, TABLE_COMMENT AS comment FROM information_schema.TABLES WHERE TABLE_SCHEMA = 'shop_1' AND TABLE_NAME LIKE 'no%' ORDER BY TABLE_NAME",
            "notes",
        ),
        (
            "SELECT COLUMN_NAME AS col, COLUMN_TYPE AS type, IS_NULLABLE AS nullable, COLUMN_KEY AS `key`, COLUMN_DEFAULT AS `default`, EXTRA AS extra, COLUMN_COMMENT AS comment FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = 'shop_1' AND TABLE_NAME = 'notes' ORDER BY ORDINAL_POSITION",
            "id",
        ),
        (
            "SELECT INDEX_NAME AS `index`, IF(NON_UNIQUE = 0, 'unique', '') AS uniq, GROUP_CONCAT(COLUMN_NAME ORDER BY SEQ_IN_INDEX) AS columns FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = 'shop_1' AND TABLE_NAME = 'notes' GROUP BY INDEX_NAME, NON_UNIQUE ORDER BY INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME",
            "PRIMARY",
        ),
        (
            "SELECT TABLE_NAME AS tbl, COLUMN_NAME AS col, COLUMN_TYPE AS type FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = 'shop_1' AND (TABLE_NAME LIKE '%bod%' OR COLUMN_NAME LIKE '%bod%') ORDER BY TABLE_NAME, ORDINAL_POSITION",
            "notes",
        ),
    ] {
        let (s, v) = api(
            18102,
            t,
            Method::POST,
            "/api/mcp/query",
            Some(q("", sql)),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{sql}: {v}");
        assert_eq!(v["rows"][0][0], first, "{sql}: {v}");
    }
    let dump = root.join("dump.sql");
    std::fs::write(
        &dump,
        "CREATE TABLE imp (a INT);\nINSERT INTO imp VALUES (1),(2),(3);\n",
    )
    .unwrap();
    let imp = |db: &str, f: &std::path::Path| json!({ "database": db, "file": f });
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/import",
        Some(imp("shop_1", &dump)),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("shop_1", "SELECT COUNT(*) FROM imp")),
        None,
    )
    .await;
    assert_eq!(v["rows"][0][0], "3", "{v}");
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/import",
            Some(imp("nope_db", &dump)),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/import",
            Some(imp("shop_1", &root.join("missing.sql"))),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    // the in-app import: background job, polled; creates the database when asked; bad requests are refused
    let dump2 = root.join("app dump.sql");
    // written as UTF-16 with a byte order mark, like a PowerShell `>` redirect: the app converts it before importing
    let mut raw16 = vec![0xFFu8, 0xFE];
    for u in "CREATE TABLE imp2 (a INT);\nINSERT INTO imp2 VALUES (7),(8);\n".encode_utf16() {
        raw16.extend(u.to_le_bytes());
    }
    std::fs::write(&dump2, raw16).unwrap();
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/import",
            Some(json!({"database": "bad`name", "file": &dump2})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/import",
            Some(json!({"database": "shop_1", "file": root.join("missing.sql")})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/db/import",
        Some(json!({"database": "app_made", "file": &dump2})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let mut last = json!(null);
    for _ in 0..60 {
        let (_, st) = api(18102, t, Method::GET, "/api/db/import", None, None).await;
        if st["state"] != "running" {
            last = st;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    assert_eq!(
        last["state"], "error",
        "no database yet and create=false: {last}"
    );
    assert!(
        last["error"].as_str().unwrap().contains("app_made"),
        "{last}"
    );
    assert_eq!(
        api(18102, t, Method::DELETE, "/api/db/import", None, None)
            .await
            .0,
        StatusCode::OK
    );
    let (s, _) = api(
        18102,
        t,
        Method::POST,
        "/api/db/import",
        Some(json!({"database": "app_made", "file": &dump2, "create": true})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    for _ in 0..60 {
        let (_, st) = api(18102, t, Method::GET, "/api/db/import", None, None).await;
        if st["state"] != "running" {
            last = st;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    assert_eq!(last["state"], "done", "{last}");
    assert!(
        last["bytes"].as_u64().unwrap() > 0 && last["sent"] == last["bytes"],
        "progress counts every byte of the file: {last}"
    );
    let (_, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("app_made", "SELECT COUNT(*) FROM imp2")),
        None,
    )
    .await;
    assert_eq!(v["rows"][0][0], "2", "{v}");
    // "restart everything" brings the database server back with its data
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/services/restart",
        Some(json!({})),
        None,
    )
    .await;
    assert!(s == StatusCode::OK && v["database"] == "restarted", "{v}");
    let (_, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("app_made", "SELECT COUNT(*) FROM imp2")),
        None,
    )
    .await;
    assert_eq!(v["rows"][0][0], "2", "{v}");
    // a remote database: here the same server reached over TCP, like a hosting account. Read-only until that connection allows changes.
    let conn = |write: bool| json!({ "name": "Hosting", "host": "127.0.0.1", "port": 18307, "user": "root", "password": "", "write": write });
    for bad in [
        json!({"name": "local", "host": "h", "user": "u"}),
        json!({"name": "a b", "host": "h", "user": "u"}),
        json!({"name": "x", "host": "h; rm", "user": "u"}),
        json!({"name": "x", "host": "h", "user": "u", "port": 0}),
    ] {
        assert_eq!(
            api(
                18102,
                t,
                Method::POST,
                "/api/mcp/connections",
                Some(bad),
                None
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/connections/test",
        Some(conn(false)),
        None,
    )
    .await;
    assert!(
        s == StatusCode::OK && v["ok"] == true && v["version"].as_str().unwrap().contains("10."),
        "{v}"
    );
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/connections",
        Some(conn(false)),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["connections"][0]["name"], "hosting");
    assert!(!v.to_string().contains("pass\":"), "{v}");
    let rq = |sql: &str| json!({ "connection": "hosting", "database": "shop_1", "sql": sql });
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(rq("SELECT COUNT(*) FROM notes")),
        None,
    )
    .await;
    assert!(
        s == StatusCode::OK && v["rows"][0][0] == "25" && v["connection"] == "hosting",
        "{v}"
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/query",
            Some(rq("DELETE FROM notes WHERE id = 25")),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/query",
            Some(json!({"connection": "nope", "sql": "SELECT 1"})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/import",
            Some(json!({"connection": "hosting", "database": "shop_1", "file": dump})),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/connections",
            Some(conn(true)),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/query",
            Some(rq("DELETE FROM notes WHERE id = 25")),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(rq("SELECT COUNT(*) FROM notes")),
        None,
    )
    .await;
    assert_eq!(v["rows"][0][0], "24", "{v}");
    let dump2 = root.join("dump2.sql");
    std::fs::write(
        &dump2,
        "CREATE TABLE imp2 (a INT);\nINSERT INTO imp2 VALUES (7);\n",
    )
    .unwrap();
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/import",
            Some(json!({"connection": "hosting", "database": "shop_1", "file": dump2})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(rq("SELECT a FROM imp2")),
        None,
    )
    .await;
    assert_eq!(v["rows"][0][0], "7", "{v}");
    assert_eq!(
        api(
            18102,
            t,
            Method::DELETE,
            "/api/mcp/connections/hosting",
            None,
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::DELETE,
            "/api/mcp/connections/hosting",
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::PUT,
            "/api/mcp",
            Some(json!({ "write": false })),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/import",
            Some(imp("shop_1", &dump)),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/mcp/query",
            Some(q("shop_1", "DELETE FROM notes")),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    // even a statement the text check lets through cannot write: the session itself is read-only
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("shop_1", "SELECT COUNT(*) FROM notes")),
        None,
    )
    .await;
    assert!(s == StatusCode::OK && v["rows"][0][0] == "24", "{v}");
    // per-site backups: <project>/backup/sql/<db>-<stamp>.sql, restore with a safety copy, bad names refused
    let proj = root.join("www").join("bksite");
    std::fs::create_dir_all(proj.join("website")).unwrap();
    std::fs::write(
        proj.join("website").join("wp-config.php"),
        "<?php\ndefine( 'DB_NAME', 'shop_1' );\n",
    )
    .unwrap();
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "bksite", "kind": "static", "root": proj.join("website")})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let host = v["domain"].as_str().unwrap().to_string();
    let bk = format!("/api/sites/{host}/backups");
    let (s, v) = api(18102, t, Method::GET, &bk, None, None).await;
    assert!(
        s == StatusCode::OK
            && v["database"] == "shop_1"
            && v["files"].as_array().unwrap().is_empty()
            && v["db_running"] == true,
        "{v}"
    );
    let (s, v) = api(18102, t, Method::POST, &bk, None, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let name = v["name"].as_str().unwrap().to_string();
    assert!(
        name.starts_with("shop_1-")
            && name.ends_with(".sql")
            && name.len() == "shop_1-".len() + 14 + 4,
        "{name}"
    );
    let dump_text = std::fs::read_to_string(proj.join("backup").join("sql").join(&name)).unwrap();
    assert!(dump_text.contains("CREATE TABLE `notes`") && dump_text.contains("-- Dump completed"));
    assert!(proj.join("backup").join(".gitignore").is_file());
    assert!(
        !proj
            .join("backup")
            .join("sql")
            .join(format!("{name}.part"))
            .exists()
    );
    // damage the data, then restore
    assert_eq!(
        api(
            18102,
            t,
            Method::PUT,
            "/api/mcp",
            Some(json!({"write": true})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("shop_1", "DELETE FROM notes")),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("shop_1", "SELECT COUNT(*) FROM notes")),
        None,
    )
    .await;
    assert_eq!(v["rows"][0][0], "0", "{v}");
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        &format!("{bk}/restore"),
        Some(json!({"file": name})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(
        v["safety"].as_str().unwrap().contains("-before-restore"),
        "{v}"
    );
    let (_, v) = api(
        18102,
        t,
        Method::POST,
        "/api/mcp/query",
        Some(q("shop_1", "SELECT COUNT(*) FROM notes")),
        None,
    )
    .await;
    assert_eq!(v["rows"][0][0], "24", "{v}");
    assert_eq!(
        api(
            18102,
            t,
            Method::PUT,
            "/api/mcp",
            Some(json!({"write": false})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    // refused: path tricks, missing files, an incomplete dump
    for bad in ["../x.sql", "nope.sql", "a%2Fb.sql"] {
        assert_eq!(
            api(
                18102,
                t,
                Method::POST,
                &format!("{bk}/restore"),
                Some(json!({"file": bad})),
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND,
            "{bad}"
        );
    }
    std::fs::write(
        proj.join("backup").join("sql").join("cut.sql"),
        "CREATE TABLE x (a INT);\n",
    )
    .unwrap();
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            &format!("{bk}/restore"),
            Some(json!({"file": "cut.sql"})),
            None
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (_, v) = api(18102, t, Method::GET, &bk, None, None).await;
    assert_eq!(v["files"].as_array().unwrap().len(), 3, "{v}"); // original, before-restore, cut (the mirrored copy comes later)
    // optional second copy in a folder of the user's choice (a Drive/OneDrive sync folder)
    let mir = root.join("mirror");
    std::fs::create_dir_all(&mir).unwrap();
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            &format!("{bk}/settings"),
            Some(json!({"mirror": mir.join("missing"), "enabled": true})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, v) = api(
        18102,
        t,
        Method::POST,
        &format!("{bk}/settings"),
        Some(json!({"mirror": mir, "enabled": true})),
        None,
    )
    .await;
    assert!(s == StatusCode::OK && v["mirror_enabled"] == true, "{v}");
    let (s, v) = api(18102, t, Method::POST, &bk, None, None).await;
    assert!(s == StatusCode::OK && v["mirror"]["ok"] == true, "{v}");
    let mname = v["name"].as_str().unwrap().to_string();
    let site_dir = std::fs::read_dir(&mir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(site_dir.join(&mname).is_file(), "{site_dir:?}");
    assert!(
        std::fs::read_to_string(site_dir.join(&mname))
            .unwrap()
            .contains("-- Dump completed")
    );
    let (_, v) = api(18102, t, Method::GET, &bk, None, None).await;
    assert!(
        v["mirror_enabled"] == true && v["mirror"] == mir.to_string_lossy().as_ref(),
        "{v}"
    );
    let (s, v) = api(18102, t, Method::POST, &format!("{bk}/sync"), None, None).await;
    // Missing from the mirror: cut.sql, plus the first backup unless the new one got the same second-stamped name and replaced it.
    assert!(
        s == StatusCode::OK && (1..=2).contains(&v["copied"].as_u64().unwrap()),
        "{v}"
    );
    for f in std::fs::read_dir(proj.join("backup").join("sql"))
        .unwrap()
        .flatten()
    {
        let n = f.file_name().to_string_lossy().to_string();
        assert!(
            n.contains("-before-restore") || site_dir.join(&n).is_file(),
            "{n} was not mirrored"
        );
    }
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            &format!("{bk}/settings"),
            Some(json!({"mirror": "", "enabled": true})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::DELETE,
            &format!("{bk}/{name}"),
            None,
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::DELETE,
            &format!("{bk}/{name}"),
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::DELETE,
            &format!("{bk}/..%2Fx.sql"),
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        running.daemon.config().await.db_engine.as_deref(),
        Some("mariadb/mariadb-10.11.0-linux")
    );
    // switching engine: refused while running, unknown engines refused, then remembered after a stop
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/engine",
            Some(json!({"engine": "mariadb/mariadb-10.11.0-linux"})),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    // stop: the port is released
    assert_eq!(
        api(18102, t, Method::POST, "/api/db/stop", None, None)
            .await
            .0,
        StatusCode::OK
    );
    assert!(std::net::TcpStream::connect(("127.0.0.1", 18307)).is_err());
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/databases",
            Some(json!({"name": "x"})),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/engine",
            Some(json!({"engine": "mysql/mysql-8.4.3-winx64"})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(
            18102,
            t,
            Method::POST,
            "/api/db/engine",
            Some(json!({"engine": "mariadb/mariadb-10.11.0-linux"})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    for t in running.tasks {
        t.abort();
    }
}

/// Debian lays MariaDB out as bin/ sbin/ share/mysql lib/mysql; mimic a relocatable build from it.
fn fake_mariadb(build: &std::path::Path, sbin: &std::path::Path) {
    for d in ["bin", "sbin", "share", "lib"] {
        std::fs::create_dir_all(build.join(d)).unwrap();
    }
    for dir in ["/usr/bin", "/usr/sbin"] {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("maria") || n.starts_with("my") || n == "resolveip" || n == "replace" {
                let _ = std::os::unix::fs::symlink(e.path(), build.join("bin").join(&n));
            }
        }
    }
    std::os::unix::fs::symlink(sbin, build.join("sbin").join("mariadbd")).unwrap();
    std::os::unix::fs::symlink("/usr/share/mysql", build.join("share").join("mysql")).unwrap();
    std::os::unix::fs::symlink("/usr/lib/mysql", build.join("lib").join("mysql")).unwrap();
}

/// Real WordPress download + install on a real MariaDB. Needs internet: RUSTAMP_TEST_NET=1.
#[tokio::test]
async fn wordpress_installs_end_to_end() {
    let sbin = std::path::Path::new("/usr/sbin/mariadbd");
    if std::env::var("RUSTAMP_TEST_NET").is_err()
        || !sbin.is_file()
        || !std::path::Path::new("/usr/bin/php").is_file()
    {
        eprintln!("skipped: needs RUSTAMP_TEST_NET=1, mariadbd and php");
        return;
    }
    let dir = tmp("data5");
    let root = tmp("root5");
    fake_mariadb(
        &root
            .join("bin")
            .join("mariadb")
            .join("mariadb-10.11.0-linux"),
        sbin,
    );
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php", phpd.join("php")).unwrap();
    let cfg = Config {
        http_port: 18085,
        https_port: 18448,
        control_port: 18103,
        db_port: 18308,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let (s, v) = api(
        18103,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "blog", "kind": "php", "php_dir": phpd})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let body = json!({"domain": "blog.local", "admin_user": "boss", "admin_pass": "s3cret-pass", "admin_email": "boss@example.local", "title": "My Blog"});
    // the daemon may already have started the database on its own; starting it again is harmless
    assert_eq!(
        api(18103, t, Method::POST, "/api/db/start", None, None)
            .await
            .0,
        StatusCode::OK
    );
    // bad input
    assert_eq!(
        api(
            18103,
            t,
            Method::POST,
            "/api/wordpress/install",
            Some(json!({"domain": "blog.local", "admin_user": "a b", "admin_pass": "s3cret-pass"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, v) = api(
        18103,
        t,
        Method::POST,
        "/api/wordpress/install",
        Some(body),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    assert_eq!(v["database"], "wp_blog");
    let mut state = String::new();
    for _ in 0..240 {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let (_, st) = api(18103, t, Method::GET, "/api/wordpress/jobs", None, None).await;
        if let Some(j) = st["jobs"]
            .as_array()
            .and_then(|a| a.iter().find(|j| j["id"] == "wp:blog.local"))
        {
            state = j["state"].as_str().unwrap_or("").to_string();
            if state == "error" {
                panic!("{j}");
            }
            if state == "done" {
                break;
            }
        }
    }
    assert_eq!(state, "done");
    let site = root.join("www").join("blog").join("website");
    assert!(
        site.join("wp-config.php").is_file()
            && site.join("wp-admin").is_dir()
            && !site.join(".rustamp-install.php").exists()
    );
    // random 2-3 letter table prefix, not the default wp_
    let cfgtxt = std::fs::read_to_string(site.join("wp-config.php")).unwrap();
    let prefix = cfgtxt
        .split("$table_prefix = '")
        .nth(1)
        .and_then(|r| r.split('\'').next())
        .unwrap()
        .to_string();
    let letters = prefix.strip_suffix('_').unwrap();
    assert!(
        (2..=3).contains(&letters.len()) && letters.chars().all(|c| c.is_ascii_lowercase()),
        "{prefix}"
    );
    let q = format!(
        "select option_value from wp_blog.{prefix}options where option_name in ('siteurl','blogname') order by option_name"
    );
    let out = std::process::Command::new("mariadb")
        .args(["-h127.0.0.1", "-P18308", "-uroot", "-N", "-e", &q])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.contains("https://blog.local:18448") && out.contains("My Blog"),
        "{out}"
    );
    // a second install into the same folder is refused
    assert_eq!(
        api(
            18103,
            t,
            Method::POST,
            "/api/wordpress/install",
            Some(json!({"domain": "blog.local", "admin_pass": "s3cret-pass"})),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    // one-click login: lists the administrators, then makes a single-use link
    let (s, v) = api(
        18103,
        t,
        Method::GET,
        "/api/sites/blog.local/wp-users",
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["users"][0]["login"], "boss", "{v}");
    let uid = v["users"][0]["id"].as_u64().unwrap();
    let (s, v) = api(
        18103,
        t,
        Method::POST,
        "/api/sites/blog.local/wp-login",
        Some(json!({ "user": uid })),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let url = v["url"].as_str().unwrap();
    assert!(
        url.starts_with("https://blog.local:18448/wp-auto-login-") && url.ends_with(".php"),
        "{url}"
    );
    let page = site.join(url.rsplit('/').next().unwrap());
    assert!(
        page.is_file(),
        "the login page must exist until it is opened"
    );
    let _ = page;
    api(18103, t, Method::POST, "/api/db/stop", None, None).await;
    for t in running.tasks {
        t.abort();
    }
}

/// A Python app started by RUSTAMP and served through the gateway; Laravel-style public/ detection for PHP.
#[tokio::test]
async fn app_site_runs_python_and_laravel_root() {
    if !std::path::Path::new("/usr/bin/python3").is_file() {
        return;
    }
    let dir = tmp("data6");
    let root = tmp("root6");
    let pyd = root.join("bin").join("python").join("python-3.13.0");
    std::fs::create_dir_all(&pyd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/python3", pyd.join("python")).unwrap();
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    let app = tmp("pyapp");
    std::fs::write(app.join("app.py"), "import os,http.server\nclass H(http.server.BaseHTTPRequestHandler):\n    def do_GET(s):\n        s.send_response(200); s.end_headers(); s.wfile.write(b'hello from python ' + os.environ['PORT'].encode())\nhttp.server.HTTPServer(('127.0.0.1', int(os.environ['PORT'])), H).serve_forever()\n").unwrap();
    let lv = tmp("laravel");
    std::fs::create_dir_all(lv.join("public")).unwrap();
    std::fs::write(lv.join("artisan"), "").unwrap();
    std::fs::write(lv.join("public").join("index.php"), "<?php").unwrap();
    let cfg = Config {
        http_port: 18086,
        https_port: 18449,
        control_port: 18104,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    // no runtime picked / unknown runtime
    assert_eq!(
        api(
            18104,
            t,
            Method::POST,
            "/api/sites",
            Some(json!({"domain": "x", "kind": "app", "root": app, "runtime": "ruby"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, v) = api(
        18104,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "py", "kind": "app", "root": app, "runtime": "python"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let site = running
        .daemon
        .config()
        .await
        .site("py.local")
        .cloned()
        .unwrap();
    let rustamp_core::SiteKind::App { cmd, port, .. } = site.kind else {
        panic!("not an app")
    };
    assert_eq!(cmd, "python app.py");
    let mut body = String::new();
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let (st, b) = https_get(18449, running.daemon.ca_pem(), "py.local", "/").await;
        if st == StatusCode::OK {
            body = b;
            break;
        }
    }
    assert_eq!(body, format!("hello from python {port}"));
    let (_, v) = api(18104, t, Method::GET, "/api/status", None, None).await;
    assert_eq!(v["sites"][0]["kind"], "app");
    // Laravel: the document root becomes public/
    let (s, v) = api(
        18104,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "lv", "kind": "php", "root": lv, "php_dir": phpd})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let lsite = running
        .daemon
        .config()
        .await
        .site("lv.local")
        .cloned()
        .unwrap();
    let rustamp_core::SiteKind::Php { root: r, .. } = lsite.kind else {
        panic!()
    };
    assert_eq!(r, lv.join("public"));
    // Laravel in <project>/website: pointing at the project folder serves website/public
    let lw = tmp("laravel2");
    std::fs::create_dir_all(lw.join("website").join("public")).unwrap();
    std::fs::write(lw.join("website").join("artisan"), "").unwrap();
    std::fs::write(lw.join("website").join("public").join("index.php"), "<?php").unwrap();
    let (s, v) = api(
        18104,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "lw", "kind": "php", "root": lw, "php_dir": phpd})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let wsite = running
        .daemon
        .config()
        .await
        .site("lw.local")
        .cloned()
        .unwrap();
    let rustamp_core::SiteKind::Php { root: r, .. } = wsite.kind else {
        panic!()
    };
    assert_eq!(r, lw.join("website").join("public"));
    let (_, v) = api(18104, t, Method::GET, "/api/status", None, None).await;
    assert!(
        v["sites"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["domain"] == "lw.local" && x["app"] == "php"
                || x["domain"] == "lw.local" && x["app"] == "laravel")
    );
    // removing the site stops the app
    assert_eq!(
        api(18104, t, Method::DELETE, "/api/sites/py.local", None, None)
            .await
            .0,
        StatusCode::OK
    );
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
    for t in running.tasks {
        t.abort();
    }
}

/// Real nginx and apache (system packages mimicking Windows-style builds) behind the gateway.
#[tokio::test]
async fn nginx_and_apache_backends() {
    let (ng, ap, pc) = (
        std::path::Path::new("/usr/sbin/nginx"),
        std::path::Path::new("/usr/sbin/apache2"),
        std::path::Path::new("/usr/bin/php-cgi"),
    );
    if !ng.is_file() || !ap.is_file() || !pc.is_file() {
        eprintln!("skipped: needs nginx, apache2 and php-cgi");
        return;
    }
    let dir = tmp("data7");
    let root = tmp("root7");
    let nb = root.join("bin").join("nginx").join("nginx-1.24.0-test");
    std::fs::create_dir_all(&nb).unwrap();
    std::os::unix::fs::symlink(ng, nb.join("nginx")).unwrap();
    let ab = root.join("bin").join("apache").join("httpd-2.4.58-test");
    std::fs::create_dir_all(ab.join("bin")).unwrap();
    std::os::unix::fs::symlink(ap, ab.join("bin").join("httpd")).unwrap();
    std::os::unix::fs::symlink("/usr/lib/apache2/modules", ab.join("modules")).unwrap();
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink(pc, phpd.join("php-cgi")).unwrap();
    let site = root.join("www").join("wp");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(
        site.join("index.php"),
        "<?php echo 'php ' . ($_SERVER['HTTPS'] ?? '-') . ' ' . ($_SERVER['REQUEST_URI'] ?? '');",
    )
    .unwrap();
    let st = root.join("www").join("st");
    std::fs::create_dir_all(&st).unwrap();
    std::fs::write(st.join("index.html"), "static page").unwrap();
    let cfg = Config {
        http_port: 18087,
        https_port: 18450,
        control_port: 18105,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    assert_eq!(
        api(
            18105,
            t,
            Method::POST,
            "/api/sites",
            Some(json!({"domain": "wp", "kind": "php", "root": site, "php_dir": phpd})),
            None
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        api(
            18105,
            t,
            Method::POST,
            "/api/sites",
            Some(json!({"domain": "st", "kind": "static", "root": st})),
            None
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        api(
            18105,
            t,
            Method::POST,
            "/api/sites/wp.local/server",
            Some(json!({"server": "iis"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18105,
            t,
            Method::POST,
            "/api/sites/nope.local/server",
            Some(json!({"server": "nginx"})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let ca = running.daemon.ca_pem().to_string();
    let get = |host: &'static str, path: &'static str| {
        let ca = ca.clone();
        async move {
            let mut last = String::new();
            for _ in 0..60 {
                let (s, b) = https_get(18450, &ca, host, path).await;
                if s == StatusCode::OK {
                    return b;
                }
                last = format!("{s} {b}");
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            format!("(timeout: {last})")
        }
    };
    assert!(get("wp.local", "/").await.starts_with("php "));
    for server in ["nginx", "apache"] {
        let (s, v) = api(
            18105,
            t,
            Method::POST,
            "/api/sites/wp.local/server",
            Some(json!({"server": server})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        api(
            18105,
            t,
            Method::POST,
            "/api/sites/st.local/server",
            Some(json!({"server": server})),
            None,
        )
        .await;
        let body = get("wp.local", "/some/pretty/url?x=1").await;
        assert_eq!(body, "php on /some/pretty/url?x=1", "{server}: {body}");
        assert_eq!(get("st.local", "/").await, "static page", "{server}");
        let (_, st) = api(18105, t, Method::GET, "/api/status", None, None).await;
        assert!(
            st["sites"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["domain"] == "wp.local" && x["server"] == server)
        );
    }
    // back to the gateway
    assert_eq!(
        api(
            18105,
            t,
            Method::POST,
            "/api/sites/wp.local/server",
            Some(json!({"server": "gateway"})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        api(
            18105,
            t,
            Method::POST,
            "/api/sites/st.local/server",
            Some(json!({"server": null})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(get("st.local", "/").await, "static page");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    for t in running.tasks {
        t.abort();
    }
}

/// phpMyAdmin: downloaded, configured for the RUSTAMP database server and served as phpmyadmin.local.
#[tokio::test]
async fn phpmyadmin_installs_and_opens() {
    let sbin = std::path::Path::new("/usr/sbin/mariadbd");
    if std::env::var("RUSTAMP_TEST_NET").is_err()
        || !sbin.is_file()
        || !std::path::Path::new("/usr/bin/php-cgi").is_file()
    {
        eprintln!("skipped: needs RUSTAMP_TEST_NET=1, mariadbd and php-cgi");
        return;
    }
    let dir = tmp("data8");
    let root = tmp("root8");
    fake_mariadb(
        &root
            .join("bin")
            .join("mariadb")
            .join("mariadb-10.11.0-linux"),
        sbin,
    );
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php-cgi", phpd.join("php-cgi")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php", phpd.join("php")).unwrap();
    // Linux builds have no ext/ folder: an own php.ini (never overwritten) loads the system extensions.
    std::fs::write(
        phpd.join("php.ini"),
        "extension=mysqli\nextension=mbstring\nextension=session\n",
    )
    .unwrap();
    let cfg = Config {
        http_port: 18088,
        https_port: 18451,
        control_port: 18106,
        db_port: 18309,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let (_, v) = api(18106, t, Method::GET, "/api/phpmyadmin", None, None).await;
    assert_eq!(v["tools"].as_array().unwrap().len(), 0);
    assert_eq!(v["missing"].as_array().unwrap().len(), 3);
    assert_eq!(
        api(18106, t, Method::POST, "/api/db/start", None, None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        api(
            18106,
            t,
            Method::POST,
            "/api/phpmyadmin/install",
            None,
            None
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    let mut state = String::new();
    for _ in 0..300 {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let (_, v) = api(18106, t, Method::GET, "/api/phpmyadmin", None, None).await;
        state = v["jobs"]
            .as_array()
            .and_then(|j| j.iter().find(|j| j["id"] == "tool:phpmyadmin"))
            .map(|j| j["state"].as_str().unwrap_or("").to_string())
            .unwrap_or_default();
        if state == "error" {
            panic!("{v}");
        }
        if state == "done" {
            break;
        }
    }
    assert_eq!(state, "done");
    let (_, v) = api(18106, t, Method::GET, "/api/phpmyadmin", None, None).await;
    assert!(
        v["tools"][0]["version"]
            .as_str()
            .unwrap_or("")
            .contains('.'),
        "{v}"
    );
    assert_eq!(v["tools"][0]["name"], "phpmyadmin");
    assert_eq!(v["tools"][0]["kind"], "phpmyadmin");
    assert_eq!(v["tools"][0]["url"], "http://localhost:18088/phpmyadmin/");
    assert_eq!(
        v["tools"][0]["https_url"],
        "https://localhost:18451/phpmyadmin/"
    );
    let cfgphp =
        std::fs::read_to_string(root.join("apps").join("phpmyadmin").join("config.inc.php"))
            .unwrap();
    assert!(cfgphp.contains("['port'] = 18309;"));
    // plain HTTP on localhost: no redirect, no certificate
    let mut page = String::new();
    for _ in 0..60 {
        page = http_raw(
            18088,
            "localhost",
            "/phpmyadmin/index.php?route=/server/databases",
        )
        .await;
        if page.starts_with("HTTP/1.1 200") && page.contains("information_schema") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert!(
        page.starts_with("HTTP/1.1 200") && page.contains("information_schema"),
        "{}",
        &page[page.len().saturating_sub(1500)..]
    );
    // /phpmyadmin gets its trailing slash; other hosts still redirect to HTTPS
    let r = http_raw(18088, "localhost", "/phpmyadmin").await;
    assert!(
        r.starts_with("HTTP/1.1 301") && r.to_lowercase().contains("location: /phpmyadmin/"),
        "{r}"
    );
    let r = http_raw(18088, "localhost", "/other").await;
    assert!(
        r.starts_with("HTTP/1.1 301")
            && r.to_lowercase()
                .contains("location: https://localhost:18451/other"),
        "{r}"
    );
    // HTTPS on localhost answers too (the certificate itself is only trusted once the CA allows localhost)
    let (s, _) = https_get(
        18451,
        running.daemon.ca_pem(),
        "localhost",
        "/phpmyadmin/themes/pmahomme/img/logo_right.png",
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    // the newest version is already there: check says so, and an update is a no-op that still ends in "done"
    let (s, c) = api(
        18106,
        t,
        Method::POST,
        "/api/tools/check",
        Some(json!({"kind": "phpmyadmin"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["update"], false, "{c}");
    assert_eq!(
        api(
            18106,
            t,
            Method::POST,
            "/api/tools/update",
            Some(json!({"kind": "phpmyadmin"})),
            None
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    // changing the database account reaches phpMyAdmin without touching its files by hand
    let (s, v) = api(
        18106,
        t,
        Method::POST,
        "/api/db/account",
        Some(json!({"user": "dev", "pass": "s3'cret"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let cfgphp =
        std::fs::read_to_string(root.join("apps").join("phpmyadmin").join("config.inc.php"))
            .unwrap();
    assert!(
        cfgphp.contains("['user'] = 'dev';")
            && cfgphp.contains("s3\\'cret")
            && cfgphp.contains("AllowNoPassword'] = false"),
        "{cfgphp}"
    );
    let mut page = String::new();
    for _ in 0..40 {
        page = http_raw(
            18088,
            "localhost",
            "/phpmyadmin/index.php?route=/server/databases",
        )
        .await;
        if page.starts_with("HTTP/1.1 200") && page.contains("information_schema") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert!(
        page.contains("information_schema"),
        "{}",
        &page[page.len().saturating_sub(800)..]
    );
    // the server really changed: stop, start again and the saved account is the one that works
    api(18106, t, Method::POST, "/api/db/stop", None, None).await;
    assert_eq!(
        api(18106, t, Method::POST, "/api/db/start", None, None)
            .await
            .0,
        StatusCode::OK
    );
    let (_, v) = api(18106, t, Method::GET, "/api/db", None, None).await;
    assert!(
        v["databases"].is_array() && v["user"] == "dev" && v["pass_set"] == true,
        "{v}"
    );
    api(18106, t, Method::POST, "/api/db/stop", None, None).await;
    for t in running.tasks {
        t.abort();
    }
}

/// A bare HTTP/1.1 request; returns the raw response text.
async fn http_raw(port: u16, host: &str, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = c.read_to_end(&mut out).await;
    String::from_utf8_lossy(&out).into_owned()
}

/// Tools dropped into apps/ by hand are found: single-file Adminer, a phpMyAdmin unpacked with its top folder and no config.
#[tokio::test]
async fn tools_dropped_into_apps_are_mounted() {
    if !std::path::Path::new("/usr/bin/php-cgi").is_file() {
        return;
    }
    let dir = tmp("data9");
    let root = tmp("root9");
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php-cgi", phpd.join("php-cgi")).unwrap();
    std::fs::write(phpd.join("php.ini"), "").unwrap();
    let apps = root.join("apps");
    std::fs::create_dir_all(apps.join("adminer")).unwrap();
    std::fs::write(
        apps.join("adminer").join("adminer-5.4.1.php"),
        "<?php echo 'adminer says ' . ($_GET['username'] ?? '-') . ' ' . $_SERVER['SCRIPT_NAME'];",
    )
    .unwrap();
    let cfg = Config {
        http_port: 18089,
        https_port: 18452,
        control_port: 18107,
        db_port: 18310,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let r = http_raw(18089, "localhost", "/adminer/?username=root").await;
    assert!(
        r.starts_with("HTTP/1.1 200") && r.contains("adminer says root /adminer/adminer-5.4.1.php"),
        "{r}"
    );
    // a phpMyAdmin appears later, inside its own top folder, without config.inc.php
    let inner = apps
        .join("phpmyadmin")
        .join("phpMyAdmin-9.9.9-all-languages");
    std::fs::create_dir_all(inner.join("libraries")).unwrap();
    std::fs::write(inner.join("config.sample.inc.php"), "<?php").unwrap();
    std::fs::write(
        inner.join("index.php"),
        "<?php echo 'pma ' . (is_file(__DIR__ . '/config.inc.php') ? 'configured' : 'bare');",
    )
    .unwrap();
    let (_, v) = api(18107, t, Method::GET, "/api/phpmyadmin", None, None).await; // re-scans
    let names: Vec<_> = v["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, vec!["adminer", "phpmyadmin"], "{v}");
    assert!(
        v["tools"][0]["url"]
            .as_str()
            .unwrap()
            .contains("rustamp-login.php?rustamp-login=1"),
        "{v}"
    );
    assert!(root.join("apps/adminer/rustamp-login.php").is_file());
    let r = http_raw(18089, "localhost", "/phpmyadmin/").await;
    assert!(
        r.starts_with("HTTP/1.1 200") && r.contains("pma configured"),
        "{r}"
    );
    for t in running.tasks {
        t.abort();
    }
}

/// Request with a cookie jar of one: returns (raw response, Set-Cookie pairs).
async fn http_cookie(port: u16, path: &str, cookie: &str) -> (String, String) {
    let ck = if cookie.is_empty() {
        String::new()
    } else {
        format!("Cookie: {cookie}\r\n")
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\n{ck}Connection: close\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = c.read_to_end(&mut out).await;
    let text = String::from_utf8_lossy(&out).into_owned();
    let jar: Vec<String> = text
        .lines()
        .filter(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
        .filter_map(|l| {
            l.split_once(':')
                .map(|x| x.1.trim().split(';').next().unwrap_or("").to_string())
        })
        .collect();
    (text, jar.join("; "))
}

/// Adminer and AdminNeo open already signed in with the saved account, empty password included, and keep working after
/// the account is changed. Needs the real single-file downloads in /tmp/tools (kept out of the repo).
#[tokio::test]
async fn adminer_and_adminneo_sign_in_with_the_saved_account() {
    let (a, n) = (
        std::path::Path::new("/tmp/tools/adminer.php"),
        std::path::Path::new("/tmp/tools/adminneo.php"),
    );
    let sbin = std::path::Path::new("/usr/sbin/mariadbd");
    if !a.is_file()
        || !n.is_file()
        || !sbin.is_file()
        || !std::path::Path::new("/usr/bin/php-cgi").is_file()
    {
        eprintln!("skipped: needs /tmp/tools/adminer.php, adminneo.php, mariadbd and php-cgi");
        return;
    }
    let dir = tmp("data10");
    let root = tmp("root10");
    fake_mariadb(
        &root
            .join("bin")
            .join("mariadb")
            .join("mariadb-10.11.0-linux"),
        sbin,
    );
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php-cgi", phpd.join("php-cgi")).unwrap();
    std::fs::write(
        phpd.join("php.ini"),
        "extension=mysqli\nextension=mbstring\nextension=session\n",
    )
    .unwrap();
    for (d, f, src) in [
        ("adminer", "adminer.php", a),
        ("adminneo", "adminneo.php", n),
    ] {
        std::fs::create_dir_all(root.join("apps").join(d)).unwrap();
        std::fs::copy(src, root.join("apps").join(d).join(f)).unwrap();
    }
    let cfg = Config {
        http_port: 18090,
        https_port: 18453,
        control_port: 18108,
        db_port: 18311,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    assert_eq!(
        api(18108, t, Method::POST, "/api/db/start", None, None)
            .await
            .0,
        StatusCode::OK
    );
    let (_, v) = api(18108, t, Method::GET, "/api/phpmyadmin", None, None).await;
    let kinds: Vec<_> = v["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            format!(
                "{}:{}",
                x["name"].as_str().unwrap(),
                x["kind"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(kinds, vec!["adminer:adminer", "adminneo:adminneo"], "{v}");
    assert!(
        v["tools"][0]["version"]
            .as_str()
            .unwrap_or("")
            .contains('.')
            && v["tools"][1]["version"]
                .as_str()
                .unwrap_or("")
                .contains('.'),
        "{v}"
    );
    let signed_in = |who: &'static str| async move {
        let mut last = String::new();
        for _ in 0..3 {
            let (r1, jar) = http_cookie(
                18090,
                &format!("/{who}/rustamp-login.php?rustamp-login=1"),
                "",
            )
            .await;
            let loc = r1
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("location:"))
                .map(|l| l.split_once(':').unwrap().1.trim().to_string())
                .unwrap_or_default();
            let path = if loc.starts_with('/') {
                loc
            } else {
                format!("/{who}/{loc}")
            };
            let (r2, _) = http_cookie(18090, &path, &jar).await;
            last = format!(
                "{path} :: {} :: {}",
                r1.lines().take(6).collect::<Vec<_>>().join(" | "),
                r2.split("\r\n\r\n")
                    .nth(1)
                    .unwrap_or("")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(1500)
                    .collect::<String>()
            );
            if r2.contains("@localhost") || r2.contains("@127.0.0.1") {
                return (true, r2);
            }
        }
        (false, last)
    };
    for who in ["adminer", "adminneo"] {
        let (ok, page) = signed_in(who).await;
        assert!(ok && page.contains("root@"), "{who} empty password: {page}");
    }
    let (s, v) = api(
        18108,
        t,
        Method::POST,
        "/api/db/account",
        Some(json!({"user": "dev", "pass": "p@ss w0rd"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    for who in ["adminer", "adminneo"] {
        let (ok, page) = signed_in(who).await;
        assert!(
            ok && page.contains("dev@"),
            "{who} after the change: {page}"
        );
    }
    api(18108, t, Method::POST, "/api/db/stop", None, None).await;
    for t in running.tasks {
        t.abort();
    }
}

/// Install an older Adminer, check for an update on adminer.org, update, roll back, go forward again.
#[tokio::test]
async fn tool_update_and_rollback() {
    if std::env::var("RUSTAMP_TEST_NET").is_err()
        || !std::path::Path::new("/usr/bin/php-cgi").is_file()
    {
        eprintln!("skipped: needs RUSTAMP_TEST_NET=1 and php-cgi");
        return;
    }
    let dir = tmp("data11");
    let root = tmp("root11");
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php-cgi", phpd.join("php-cgi")).unwrap();
    std::fs::write(
        phpd.join("php.ini"),
        "extension=mysqli\nextension=mbstring\nextension=session\n",
    )
    .unwrap();
    let cfg = Config {
        http_port: 18094,
        https_port: 18459,
        control_port: 18109,
        db_port: 18312,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let wait = |what: &'static str| async move {
        for _ in 0..120 {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let (_, v) = api(18109, t, Method::GET, "/api/phpmyadmin", None, None).await;
            let st = v["jobs"]
                .as_array()
                .and_then(|j| j.iter().find(|j| j["id"] == "tool:adminer"))
                .map(|j| {
                    (
                        j["state"].as_str().unwrap_or("").to_string(),
                        j["error"].to_string(),
                    )
                })
                .unwrap_or_default();
            if st.0 == "error" {
                panic!("{what}: {}", st.1);
            }
            if st.0 == "done" {
                return v;
            }
        }
        panic!("{what}: timeout");
    };
    let (s, v) = api(
        18109,
        t,
        Method::POST,
        "/api/tools/install",
        Some(json!({"kind": "adminer", "version": "6.3.0"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let v = wait("install").await;
    assert_eq!(v["tools"][0]["version"], "6.3.0", "{v}");
    assert_eq!(v["tools"][0]["kind"], "adminer");
    let (s, c) = api(
        18109,
        t,
        Method::POST,
        "/api/tools/check",
        Some(json!({"kind": "adminer"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert!(
        c["update"] == true
            && c["installed"] == "6.3.0"
            && c["latest"].as_str().unwrap().contains('.'),
        "{c}"
    );
    let latest = c["latest"].as_str().unwrap().to_string();
    assert_eq!(
        api(
            18109,
            t,
            Method::POST,
            "/api/tools/update",
            Some(json!({"kind": "adminer"})),
            None
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    let v = wait("update").await;
    assert_eq!(v["tools"][0]["version"], latest.as_str(), "{v}");
    assert_eq!(v["tools"][0]["saved"], json!(["6.3.0"]), "{v}");
    let (s, v) = api(
        18109,
        t,
        Method::POST,
        "/api/tools/rollback",
        Some(json!({"name": "adminer", "version": "6.3.0"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, v) = api(18109, t, Method::GET, "/api/phpmyadmin", None, None).await;
    assert_eq!(v["tools"][0]["version"], "6.3.0", "{v}");
    assert_eq!(v["tools"][0]["saved"], json!([latest]), "{v}");
    // still served after the swap
    let r = http_raw(18091, "localhost", "/adminer/").await;
    assert!(r.starts_with("HTTP/1.1 200"), "{}", &r[..r.len().min(300)]);
    assert_eq!(
        api(
            18109,
            t,
            Method::POST,
            "/api/tools/rollback",
            Some(json!({"name": "adminer", "version": "../x"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for t in running.tasks {
        t.abort();
    }
}

/// The gateway ports can be moved from Settings while running; a busy port is refused and the old ones keep working.
#[tokio::test]
async fn gateway_ports_can_be_changed_live() {
    let dir = tmp("data12");
    let cfg = Config {
        http_port: 18092,
        https_port: 18455,
        control_port: 18110,
        db_port: 18313,
        data_root: Some(tmp("root12")),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let r = http_raw(18092, "x.local", "/").await;
    assert!(
        r.to_lowercase()
            .contains("location: https://x.local:18455/"),
        "{r}"
    );
    // a busy port is reported and nothing changes
    let busy = std::net::TcpListener::bind(("127.0.0.1", 18457)).unwrap();
    let (_, c) = api(
        18110,
        t,
        Method::POST,
        "/api/settings/port-check",
        Some(json!({"port": 18457})),
        None,
    )
    .await;
    assert_eq!(c["free"], false, "{c}");
    let (s, v) = api(
        18110,
        t,
        Method::PUT,
        "/api/settings",
        Some(json!({"http_port": 18456, "https_port": 18457})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert!(
        http_raw(18092, "x.local", "/").await.contains("18455"),
        "old ports must be restored"
    );
    drop(busy);
    // bad input
    assert_eq!(
        api(
            18110,
            t,
            Method::PUT,
            "/api/settings",
            Some(json!({"http_port": 18456, "https_port": 18456})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18110,
            t,
            Method::PUT,
            "/api/settings",
            Some(json!({"http_port": 18110})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    // move both
    let (s, v) = api(
        18110,
        t,
        Method::PUT,
        "/api/settings",
        Some(json!({"http_port": 18456, "https_port": 18457})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        (v["http_port"].as_u64(), v["https_port"].as_u64()),
        (Some(18456), Some(18457))
    );
    let r = http_raw(18456, "x.local", "/").await;
    assert!(
        r.to_lowercase()
            .contains("location: https://x.local:18457/"),
        "{r}"
    );
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", 18092)).is_err(),
        "old HTTP port should be closed"
    );
    assert_eq!(rustamp_core::load(&dir).unwrap().https_port, 18457);
    // only HTTPS moves (HTTP keeps its port)
    let (s, v) = api(
        18110,
        t,
        Method::PUT,
        "/api/settings",
        Some(json!({"https_port": 18458})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(http_raw(18456, "x.local", "/").await.contains("18458"));
    // database port: busy -> refused, same as another RUSTAMP port -> refused, free -> saved
    let busy = std::net::TcpListener::bind(("127.0.0.1", 18314)).unwrap();
    assert_eq!(
        api(
            18110,
            t,
            Method::PUT,
            "/api/settings",
            Some(json!({"db_port": 18314})),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    drop(busy);
    assert_eq!(
        api(
            18110,
            t,
            Method::PUT,
            "/api/settings",
            Some(json!({"db_port": 18110})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, v) = api(
        18110,
        t,
        Method::PUT,
        "/api/settings",
        Some(json!({"db_port": 18314})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["db_port"], 18314);
    assert_eq!(rustamp_core::load(&dir).unwrap().db_port, 18314);
    for t in running.tasks {
        t.abort();
    }
}

/// The database starts with the app; when its port is held by another program it moves to a free one by itself.
#[tokio::test]
async fn database_autostarts_and_moves_off_a_busy_port() {
    let sbin = std::path::Path::new("/usr/sbin/mariadbd");
    if !sbin.is_file() {
        eprintln!("skipped: no system mariadbd");
        return;
    }
    let dir = tmp("data13");
    let root = tmp("root13");
    fake_mariadb(
        &root
            .join("bin")
            .join("mariadb")
            .join("mariadb-10.11.0-linux"),
        sbin,
    );
    let busy = std::net::TcpListener::bind(("127.0.0.1", 18330)).unwrap();
    let cfg = Config {
        http_port: 18093,
        https_port: 18458,
        control_port: 18111,
        db_port: 18330,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let mut v = json!({});
    for _ in 0..120 {
        v = api(18111, t, Method::GET, "/api/db", None, None).await.1;
        if v["running"] == true {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert_eq!(v["running"], true, "{v}");
    assert_eq!(v["port"], 3307, "{v}");
    assert_eq!(rustamp_core::load(&dir).unwrap().db_port, 3307);
    let _ = api(18111, t, Method::POST, "/api/db/stop", None, None).await;
    drop(busy);
    for t in running.tasks {
        t.abort();
    }
}

/// Front-page preview. Needs a real browser: run with RUSTAMP_BROWSER=/path/to/chrome (skipped otherwise).
#[tokio::test]
async fn site_screenshot_is_taken_and_served() {
    if std::env::var("RUSTAMP_BROWSER").is_err() {
        eprintln!("skipped: set RUSTAMP_BROWSER to a Chrome/Edge binary");
        return;
    }
    let dir = tmp("data9");
    let root = tmp("root9");
    let cfg = Config {
        http_port: 18094,
        https_port: 18459,
        control_port: 18112,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let site = root.join("www").join("shot");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(
        site.join("index.html"),
        "<h1 style='font:48px sans-serif;color:#c00'>Hello preview</h1>",
    )
    .unwrap();
    assert_eq!(
        api(
            18112,
            t,
            Method::POST,
            "/api/sites",
            Some(json!({"domain": "shot", "kind": "static", "root": site})),
            None
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        api(
            18112,
            t,
            Method::GET,
            "/api/sites/nope.local/screenshot",
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (s, v) = api(
        18112,
        t,
        Method::GET,
        "/api/sites/shot.local/screenshot",
        None,
        None,
    )
    .await;
    assert_eq!((s, &v["exists"]), (StatusCode::OK, &json!(false)));
    let (s, v) = api(
        18112,
        t,
        Method::POST,
        "/api/sites/shot.local/screenshot",
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["exists"], json!(true));
    assert!(
        v["data"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,iVBOR")
    );
    assert!(dir.join("screenshots").join("shot.local.png").is_file());
    let (_, v) = api(
        18112,
        t,
        Method::GET,
        "/api/sites/shot.local/screenshot",
        None,
        None,
    )
    .await;
    assert_eq!(v["exists"], json!(true));
}

/// Real Laravel (Composer) and OpenCart installs on a real MariaDB. Needs internet: RUSTAMP_TEST_NET=1.
#[tokio::test]
async fn laravel_and_opencart_install_end_to_end() {
    let sbin = std::path::Path::new("/usr/sbin/mariadbd");
    if std::env::var("RUSTAMP_TEST_NET").is_err()
        || !sbin.is_file()
        || !std::path::Path::new("/usr/bin/php").is_file()
    {
        eprintln!("skipped: needs RUSTAMP_TEST_NET=1, mariadbd and php");
        return;
    }
    let dir = tmp("data12");
    let root = tmp("root12");
    fake_mariadb(
        &root
            .join("bin")
            .join("mariadb")
            .join("mariadb-10.11.0-linux"),
        sbin,
    );
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php", phpd.join("php")).unwrap();
    let cfg = Config {
        http_port: 18095,
        https_port: 18460,
        control_port: 18113,
        db_port: 18313,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    assert_eq!(
        api(18113, t, Method::POST, "/api/db/start", None, None)
            .await
            .0,
        StatusCode::OK
    );
    for (app, name) in [("laravel", "shop1"), ("opencart", "shop2")] {
        let (s, v) = api(
            18113,
            t,
            Method::POST,
            "/api/sites",
            Some(json!({"domain": name, "kind": "php", "php_dir": phpd, "public": true})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        let project = root.join("www").join(name);
        assert!(
            project.join("website").join("index.php").is_file(),
            "{app}: placeholder lives in <project>/website"
        );
        let body = json!({"app": app, "domain": format!("{name}.local"), "admin_user": "boss", "admin_pass": "s3cret-pass", "admin_email": "boss@example.local"});
        let (s, v) = api(
            18113,
            t,
            Method::POST,
            "/api/apps/install",
            Some(body),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::ACCEPTED, "{v}");
        let mut state = String::new();
        let mut last = json!(null);
        for _ in 0..900 {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let (_, v) = api(18113, t, Method::GET, "/api/apps/jobs", None, None).await;
            last = v["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["id"] == format!("app:{app}:{name}.local"))
                .cloned()
                .unwrap_or(json!(null));
            state = last["state"].as_str().unwrap_or("").to_string();
            if state == "done" || state == "error" {
                break;
            }
        }
        if app == "laravel"
            && state == "error"
            && last["error"]
                .as_str()
                .unwrap_or("")
                .contains("Failed to download")
        {
            eprintln!("laravel: Composer ran but cannot download from GitHub here; skipped");
            continue;
        }
        assert_eq!(state, "done", "{app}: {last}");
        let c = running.daemon.config().await;
        let rustamp_core::SiteKind::Php { root: r, .. } =
            c.site(&format!("{name}.local")).cloned().unwrap().kind
        else {
            panic!()
        };
        if app == "laravel" {
            assert_eq!(r, project.join("website").join("public"));
            assert!(project.join("website").join("artisan").is_file());
            assert!(
                std::fs::read_to_string(project.join("website").join(".env"))
                    .unwrap()
                    .contains("DB_DATABASE=laravel_shop1")
            );
        } else {
            assert_eq!(r, project.join("website"));
            assert!(
                project
                    .join("website")
                    .join("config.php")
                    .metadata()
                    .unwrap()
                    .len()
                    > 50
            );
            assert!(!project.join("website").join("install").exists());
        }
        let (_, st) = api(18113, t, Method::GET, "/api/status", None, None).await;
        assert!(
            st["sites"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["domain"] == format!("{name}.local") && x["app"] == app),
            "{st}"
        );
    }
}

/// Per-site cron jobs: shell, PHP CLI and URL jobs run by hand and by the schedule, results stored, validation, cleanup.
#[tokio::test]
async fn cron_jobs_run_by_hand_and_by_schedule() {
    let dir = tmp("data14");
    let root = tmp("root14");
    let cfg = Config {
        http_port: 18096,
        https_port: 18461,
        control_port: 18114,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let site = root.join("www").join("cr");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), "hello cron").unwrap();
    std::fs::write(site.join("job.php"), "<?php echo 'php-ok:' . getcwd();").unwrap();
    assert_eq!(
        api(
            18114,
            t,
            Method::POST,
            "/api/sites",
            Some(json!({"domain": "cr", "kind": "static", "root": site})),
            None
        )
        .await
        .0,
        StatusCode::CREATED
    );
    let add =
        |v: Value| async move { api(18114, t, Method::POST, "/api/cron", Some(v), None).await };

    // validation
    for bad in [
        json!({"domain": "nope.local", "kind": "shell", "command": "echo hi", "schedule": "* * * * *"}),
        json!({"domain": "cr.local", "kind": "shell", "command": "", "schedule": "* * * * *"}),
        json!({"domain": "cr.local", "kind": "shell", "command": "echo hi", "schedule": "61 * * * *"}),
        json!({"domain": "cr.local", "kind": "shell", "command": "echo hi", "schedule": "* * * *"}),
        json!({"domain": "cr.local", "kind": "php", "command": "job.php", "schedule": "* * * * *"}),
        json!({"domain": "cr.local", "kind": "url", "command": "wp-cron.php", "schedule": "* * * * *"}),
        json!({"domain": "cr.local", "kind": "shell", "command": "echo a\necho b", "schedule": "* * * * *"}),
        json!({"domain": "cr.local", "kind": "shell", "command": "echo hi", "schedule": "* * * * *", "timeout": 0}),
        json!({"domain": "cr.local", "kind": "other", "command": "x", "schedule": "* * * * *"}),
    ] {
        let (s, v) = add(bad.clone()).await;
        assert!(
            s == StatusCode::BAD_REQUEST || s == StatusCode::NOT_FOUND,
            "{bad} -> {s} {v}"
        );
    }

    // by hand: a good job, a failing one, a slow one, a URL one
    let (s, v) = add(json!({"domain": "cr.local", "name": "hello", "kind": "shell", "command": "echo hello-cron && pwd", "schedule": "@daily"})).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let ok_id = v["id"].as_str().unwrap().to_string();
    let (s, v) = api(
        18114,
        t,
        Method::POST,
        &format!("/api/cron/{ok_id}/run"),
        None,
        None,
    )
    .await;
    assert!(
        s == StatusCode::OK && v["ok"] == true && v["code"] == 0,
        "{v}"
    );
    let out = v["output"].as_str().unwrap();
    assert!(
        out.contains("hello-cron") && out.contains("cr"),
        "runs in the site folder: {out}"
    );

    let (_, v) = add(json!({"domain": "cr.local", "kind": "shell", "command": "echo oops >&2; exit 3", "schedule": "0 3 * * *"})).await;
    let bad_id = v["id"].as_str().unwrap().to_string();
    let (_, v) = api(
        18114,
        t,
        Method::POST,
        &format!("/api/cron/{bad_id}/run"),
        None,
        None,
    )
    .await;
    assert!(
        v["ok"] == false && v["code"] == 3 && v["output"].as_str().unwrap().contains("oops"),
        "{v}"
    );

    let (_, v) = add(json!({"domain": "cr.local", "kind": "shell", "command": "sleep 20", "schedule": "0 4 * * *", "timeout": 1})).await;
    let slow_id = v["id"].as_str().unwrap().to_string();
    let started = std::time::Instant::now();
    let (_, v) = api(
        18114,
        t,
        Method::POST,
        &format!("/api/cron/{slow_id}/run"),
        None,
        None,
    )
    .await;
    assert!(
        v["ok"] == false
            && v["output"].as_str().unwrap().contains("timeout")
            && started.elapsed().as_secs() < 10,
        "{v}"
    );

    let (_, v) = add(json!({"domain": "cr.local", "kind": "url", "command": "/index.html", "schedule": "*/10 * * * *"})).await;
    let url_id = v["id"].as_str().unwrap().to_string();
    let (_, v) = api(
        18114,
        t,
        Method::POST,
        &format!("/api/cron/{url_id}/run"),
        None,
        None,
    )
    .await;
    assert!(
        v["ok"] == true && v["code"] == 200 && v["output"].as_str().unwrap().contains("hello cron"),
        "{v}"
    );
    let (_, v) = add(json!({"domain": "cr.local", "kind": "url", "command": "/missing-page", "schedule": "*/10 * * * *"})).await;
    let miss_id = v["id"].as_str().unwrap().to_string();
    let (_, v) = api(
        18114,
        t,
        Method::POST,
        &format!("/api/cron/{miss_id}/run"),
        None,
        None,
    )
    .await;
    assert!(v["ok"] == false && v["code"] == 404, "{v}");

    // the list keeps the last result of every job
    let (_, v) = api(18114, t, Method::GET, "/api/cron", None, None).await;
    let jobs = v["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 5, "{v}");
    let hello = jobs.iter().find(|j| j["id"] == ok_id.as_str()).unwrap();
    assert!(
        hello["last"]["ok"] == true && hello["running"] == false && hello["site_stopped"] == false,
        "{hello}"
    );
    assert!(
        v["sites"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["domain"] == "cr.local" && s["kind"] == "static")
    );

    // edit and switch off
    let (s, v) = api(
        18114,
        t,
        Method::PUT,
        &format!("/api/cron/{ok_id}"),
        Some(json!({"enabled": false, "schedule": "*/15 * * * *", "name": "renamed"})),
        None,
    )
    .await;
    assert!(
        s == StatusCode::OK
            && v["enabled"] == false
            && v["schedule"] == "*/15 * * * *"
            && v["name"] == "renamed",
        "{v}"
    );
    assert_eq!(
        api(
            18114,
            t,
            Method::PUT,
            &format!("/api/cron/{ok_id}"),
            Some(json!({"schedule": "nonsense"})),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        api(
            18114,
            t,
            Method::PUT,
            "/api/cron/zzzz",
            Some(json!({"enabled": true})),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(18114, t, Method::POST, "/api/cron/zzzz/run", None, None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // PHP jobs use the site's own PHP CLI, in the site folder
    if std::path::Path::new("/usr/bin/php").is_file() {
        let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
        std::fs::create_dir_all(&phpd).unwrap();
        std::os::unix::fs::symlink("/usr/bin/php", phpd.join("php")).unwrap();
        std::fs::write(phpd.join("php-cgi"), "").unwrap();
        let psite = root.join("www").join("pp");
        std::fs::create_dir_all(&psite).unwrap();
        std::fs::write(
            psite.join("job.php"),
            "<?php echo 'php-ok:' . basename(getcwd()) . ':' . ($argv[1] ?? '');",
        )
        .unwrap();
        let (s, v) = api(
            18114,
            t,
            Method::POST,
            "/api/sites",
            Some(json!({"domain": "pp", "kind": "php", "php_dir": phpd, "root": psite})),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        let (s, v) = add(json!({"domain": "pp.local", "kind": "php", "command": "job.php \"two words\"", "schedule": "0 5 * * *"})).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        let pid = v["id"].as_str().unwrap().to_string();
        let (_, v) = api(
            18114,
            t,
            Method::POST,
            &format!("/api/cron/{pid}/run"),
            None,
            None,
        )
        .await;
        assert!(
            v["ok"] == true
                && v["output"]
                    .as_str()
                    .unwrap()
                    .contains("php-ok:pp:two words"),
            "{v}"
        );
    }

    // the clock: a job due every minute is started by the scheduler on its own
    let marker = root.join("scheduled.txt");
    let (s, v) = add(json!({"domain": "cr.local", "name": "tick", "kind": "shell", "command": format!("echo ticked > \"{}\"", marker.display()), "schedule": "* * * * *"})).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let tick_id = v["id"].as_str().unwrap().to_string();
    for _ in 0..80 {
        if marker.is_file() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    assert!(marker.is_file(), "the scheduler did not run the job");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let (_, v) = api(18114, t, Method::GET, "/api/cron", None, None).await;
    let tick = v["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"] == tick_id.as_str())
        .unwrap()
        .clone();
    assert!(tick["last"]["ok"] == true, "{tick}");
    // the switched-off job did not run on its own and stays as it was
    assert!(
        v["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"] == ok_id.as_str())
            .unwrap()["enabled"]
            == false
    );

    // a stopped site runs nothing
    assert_eq!(
        api(
            18114,
            t,
            Method::POST,
            "/api/sites/cr.local/power",
            Some(json!({"on": false})),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (s, _) = api(
        18114,
        t,
        Method::POST,
        &format!("/api/cron/{url_id}/run"),
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (_, v) = api(18114, t, Method::GET, "/api/cron", None, None).await;
    assert!(
        v["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"] == url_id.as_str())
            .unwrap()["site_stopped"]
            == true
    );

    // delete one job; removing the site takes its jobs along
    assert_eq!(
        api(
            18114,
            t,
            Method::DELETE,
            &format!("/api/cron/{miss_id}"),
            None,
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        api(
            18114,
            t,
            Method::DELETE,
            &format!("/api/cron/{miss_id}"),
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api(18114, t, Method::DELETE, "/api/sites/cr.local", None, None)
            .await
            .0,
        StatusCode::OK
    );
    let (_, v) = api(18114, t, Method::GET, "/api/cron", None, None).await;
    assert!(
        v["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|j| j["domain"] != "cr.local"),
        "{v}"
    );
    for tk in running.tasks {
        tk.abort();
    }
}

/// A throw-away SMTP server that records every RCPT TO it is given.
async fn smtp_sink(port: u16) -> Arc<std::sync::Mutex<Vec<String>>> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let got = Arc::new(std::sync::Mutex::new(Vec::new()));
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .unwrap();
    let g = got.clone();
    tokio::spawn(async move {
        loop {
            let Ok((s, _)) = l.accept().await else {
                continue;
            };
            let g = g.clone();
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut r = BufReader::new(r);
                let _ = w.write_all(b"220 sink ready\r\n").await;
                let mut data = false;
                let mut l = String::new();
                loop {
                    l.clear();
                    if r.read_line(&mut l).await.unwrap_or(0) == 0 {
                        break;
                    }
                    let u = l.trim_end().to_ascii_uppercase();
                    if data {
                        if u == "." {
                            data = false;
                            let _ = w.write_all(b"250 queued\r\n").await;
                        }
                        continue;
                    }
                    let reply: &[u8] = if u.starts_with("EHLO") || u.starts_with("HELO") {
                        b"250 sink\r\n"
                    } else if u.starts_with("RCPT TO:") {
                        let a = l.trim_end()[8..]
                            .trim()
                            .trim_matches(|c| c == '<' || c == '>')
                            .to_string();
                        g.lock().unwrap().push(a.to_ascii_lowercase());
                        b"250 ok\r\n"
                    } else if u == "DATA" {
                        data = true;
                        b"354 go\r\n"
                    } else if u == "QUIT" {
                        let _ = w.write_all(b"221 bye\r\n").await;
                        break;
                    } else {
                        b"250 ok\r\n"
                    };
                    let _ = w.write_all(reply).await;
                }
            });
        }
    });
    got
}

#[tokio::test(flavor = "multi_thread")]
async fn mail_is_caught_and_passed_on_only_when_asked() {
    // Needs the real Mailpit binary: MAILPIT_BIN=/path/to/mailpit cargo test ... (skipped otherwise).
    let Some(bin) = std::env::var_os("MAILPIT_BIN")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    else {
        eprintln!("MAILPIT_BIN not set: skipping the Mailpit test");
        return;
    };
    let dir = tmp("data15");
    let root = tmp("root15");
    let cfg = Config {
        http_port: 18097,
        https_port: 18462,
        control_port: 18115,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let call = |m: Method, p: &'static str, b: Option<Value>| async move {
        api(18115, t, m, p, b, None).await
    };

    let (s, v) = call(Method::GET, "/api/mail", None).await;
    assert!(
        s == StatusCode::OK
            && v["installed"] == false
            && v["running"] == false
            && v["enabled"] == false,
        "{v}"
    );
    assert_eq!(
        call(Method::POST, "/api/mail/start", None).await.0,
        StatusCode::CONFLICT,
        "not installed yet"
    );
    assert_eq!(
        call(Method::POST, "/api/mail/install", None).await.0,
        StatusCode::NOT_IMPLEMENTED,
        "download is Windows only"
    );

    let dest = root.join("bin").join("mailpit").join("v1.34.1");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::copy(&bin, dest.join("mailpit")).unwrap();
    for bad in [
        json!({"smtp_port": 80}),
        json!({"ui_port": 99999}),
        json!({"smtp_port": 18126, "ui_port": 18126}),
        json!({"smtp_port": 18125, "ui_port": 18127}),
    ] {
        assert_eq!(
            call(Method::PUT, "/api/mail/settings", Some(bad)).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        call(
            Method::PUT,
            "/api/mail/settings",
            Some(json!({"smtp_port": 18125, "ui_port": 18128}))
        )
        .await
        .0,
        StatusCode::OK
    );

    // the installed version is known; asking GitHub answers with a version or an error, and never breaks the page
    let (s, v) = call(Method::POST, "/api/mail/check", None).await;
    assert!(
        s == StatusCode::OK
            && v["version"] == "1.34.1"
            && v["versions"] == json!(["1.34.1"])
            && v["latest"].is_object(),
        "{v}"
    );
    assert_eq!(
        call(Method::POST, "/api/mail/update", None).await.0,
        StatusCode::NOT_IMPLEMENTED,
        "download is Windows only"
    );

    // 1) catch only
    let (s, v) = call(Method::POST, "/api/mail/start", None).await;
    assert!(
        s == StatusCode::OK
            && v["running"] == true
            && v["installed"] == true
            && v["smtp_port"] == 18125,
        "{v}"
    );
    let (s, v) = call(
        Method::POST,
        "/api/mail/test",
        Some(json!({"to": "me@shop.test"})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        call(
            Method::POST,
            "/api/mail/test",
            Some(json!({"to": "not an address"}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, v) = call(Method::GET, "/api/mail", None).await;
    assert_eq!(v["total"], 1, "the test mail sits in the inbox: {v}");
    assert_eq!(v["relay"]["mode"], "off");

    // 2) relay rules are validated, and the password never comes back
    assert_eq!(call(Method::PUT, "/api/mail/settings", Some(json!({"relay": {"mode": "matching", "host": "127.0.0.1", "port": 18130, "security": "none", "auth": "none", "only": ""}}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        call(
            Method::PUT,
            "/api/mail/settings",
            Some(json!({"relay": {"mode": "all", "host": ""}}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let sink = smtp_sink(18130).await;
    let (s, v) = call(Method::PUT, "/api/mail/settings", Some(json!({"relay": {"mode": "matching", "host": "127.0.0.1", "port": 18130, "security": "none", "auth": "none", "user": "", "pass": "s3cret", "only": "me@shop.test, example.com"}}))).await;
    assert!(
        s == StatusCode::OK
            && v["running"] == true
            && v["relay"]["mode"] == "matching"
            && !v.to_string().contains("s3cret"),
        "{v}"
    );
    assert_eq!(
        call(
            Method::PUT,
            "/api/mail/settings",
            Some(json!({"relay": {"mode": "off"}}))
        )
        .await
        .0,
        StatusCode::OK
    );
    let saved = std::fs::read_to_string(dir.join("mail.json")).unwrap();
    assert!(
        !saved.contains("s3cret") || saved.contains("hex:"),
        "password is sealed on disk"
    );

    // "Test connection": the saved account is tried without sending anything, and every step lands in the Logs
    let (st, t) = call(Method::POST, "/api/mail/relay-test", None).await;
    assert!(
        st == StatusCode::OK
            && t["ok"] == true
            && t["steps"][0]["id"] == "connect"
            && !t.to_string().contains("s3cret"),
        "{t}"
    );
    let (_, status) = call(Method::GET, "/api/mail", None).await;
    assert_eq!(status["relay_test"]["ok"], true, "{status}");
    assert_eq!(
        call(
            Method::PUT,
            "/api/mail/settings",
            Some(json!({"relay": {"port": 18131}}))
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, status) = call(Method::GET, "/api/mail", None).await;
    assert!(
        status["relay_test"].is_null(),
        "an old result is dropped when the account changes: {status}"
    );
    let (st, t) = call(Method::POST, "/api/mail/relay-test", None).await;
    assert!(
        st == StatusCode::OK
            && t["ok"] == false
            && t["steps"][0]["id"] == "connect"
            && t["steps"][0]["ok"] == false
            && !t["hint"].as_str().unwrap_or("").is_empty(),
        "{t}"
    );
    let (_, logs) = call(
        Method::GET,
        "/api/logs?source=mail&level=error&limit=50",
        None,
    )
    .await;
    let text = logs["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["msg"].as_str().unwrap_or("").to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains("SMTP test") && text.contains("not working"),
        "failed steps are in the log: {text}"
    );
    assert_eq!(
        call(
            Method::PUT,
            "/api/mail/settings",
            Some(json!({"relay": {"port": 18130}}))
        )
        .await
        .0,
        StatusCode::OK
    );

    // the "test mail" button goes through the door of the chosen mode: matching = listed recipients only
    for to in ["me@shop.test", "buyer@elsewhere.org", "ann@example.com"] {
        assert_eq!(
            call(
                Method::POST,
                "/api/mail/test",
                Some(json!({"to": to, "mode": "matching"}))
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let mut out = sink.lock().unwrap().clone();
    out.sort();
    assert_eq!(
        out,
        vec!["ann@example.com".to_string(), "me@shop.test".to_string()],
        "only the listed recipients were passed on"
    );

    // all: everything leaves
    sink.lock().unwrap().clear();
    assert_eq!(
        call(
            Method::POST,
            "/api/mail/test",
            Some(json!({"to": "buyer@elsewhere.org", "mode": "all"}))
        )
        .await
        .0,
        StatusCode::OK
    );
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert_eq!(
        sink.lock().unwrap().clone(),
        vec!["buyer@elsewhere.org".to_string()]
    );

    // off (the default test): nothing leaves
    sink.lock().unwrap().clear();
    assert_eq!(
        call(
            Method::POST,
            "/api/mail/test",
            Some(json!({"to": "buyer@elsewhere.org"}))
        )
        .await
        .0,
        StatusCode::OK
    );
    tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
    assert!(sink.lock().unwrap().is_empty());
    assert_eq!(
        call(
            Method::POST,
            "/api/mail/test",
            Some(json!({"to": "a@b.co", "mode": "bogus"}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    // the three SMTP ports must stay clear of the web port, and the default can only be "matching"/"all" with something to send through
    assert_eq!(
        call(
            Method::PUT,
            "/api/mail/settings",
            Some(json!({"ui_port": 18126}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    // per site: a PHP site follows the default until it picks its own mode
    if std::path::Path::new("/usr/bin/php-cgi").is_file() {
        let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
        std::fs::create_dir_all(&phpd).unwrap();
        std::os::unix::fs::symlink("/usr/bin/php-cgi", phpd.join("php-cgi")).unwrap();
        std::fs::write(phpd.join("php.ini"), "").unwrap();
        let www = root.join("www").join("shop");
        std::fs::create_dir_all(&www).unwrap();
        std::fs::write(www.join("port.php"), "<?php echo ini_get('smtp_port');").unwrap();
        std::fs::write(www.join("mail.php"), "<?php echo mail($_GET['to'], 'Order', 'Thanks', 'From: shop@shop.local') ? 'sent' : 'failed';").unwrap();
        let (s, v) = call(
            Method::POST,
            "/api/sites",
            Some(json!({"domain": "shop", "kind": "php", "root": www, "php_dir": phpd})),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        let ca = running.daemon.ca_pem().to_string();
        let get = |p: &'static str| {
            let ca = ca.clone();
            async move { https_get(18462, &ca, "shop.local", p).await.1 }
        };
        let site_mail = |mode: &'static str| async move {
            call(
                Method::POST,
                "/api/sites/shop.local/mail",
                Some(json!({"mode": mode})),
            )
            .await
        };
        let inbox = || async {
            call(Method::GET, "/api/mail", None).await.1["total"]
                .as_u64()
                .unwrap()
        };

        // default = off here, so a new site's PHP talks to Mailpit's own port
        assert_eq!(get("/port.php").await, "18125");
        let (_, v) = call(Method::GET, "/api/status", None).await;
        assert!(
            v["sites"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["domain"] == "shop.local" && x["mail"].is_null()),
            "{v}"
        );

        // the default moves to "matching": the site follows it without being touched
        assert_eq!(
            call(
                Method::PUT,
                "/api/mail/settings",
                Some(json!({"relay": {"mode": "matching"}}))
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(get("/port.php").await, "18126");
        let before = inbox().await;
        sink.lock().unwrap().clear();
        assert_eq!(get("/mail.php?to=buyer@elsewhere.org").await, "sent");
        assert_eq!(get("/mail.php?to=ann@example.com").await, "sent");
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        assert_eq!(
            sink.lock().unwrap().clone(),
            vec!["ann@example.com".to_string()],
            "matching: only the listed domain left"
        );
        assert_eq!(inbox().await, before + 2, "both mails are in the inbox");

        // this site needs everything to leave, whatever the default says
        assert_eq!(site_mail("all").await.0, StatusCode::OK);
        assert_eq!(get("/port.php").await, "18127");
        sink.lock().unwrap().clear();
        assert_eq!(get("/mail.php?to=buyer@elsewhere.org").await, "sent");
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        assert_eq!(
            sink.lock().unwrap().clone(),
            vec!["buyer@elsewhere.org".to_string()]
        );

        // or nothing at all
        assert_eq!(site_mail("off").await.0, StatusCode::OK);
        assert_eq!(get("/port.php").await, "18125");
        sink.lock().unwrap().clear();
        assert_eq!(get("/mail.php?to=ann@example.com").await, "sent");
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        assert!(sink.lock().unwrap().is_empty());

        assert_eq!(site_mail("default").await.0, StatusCode::OK);
        assert_eq!(
            get("/port.php").await,
            "18126",
            "back to following the default"
        );
        assert_eq!(site_mail("sometimes").await.0, StatusCode::BAD_REQUEST);
        assert_eq!(
            call(
                Method::POST,
                "/api/sites/nope.local/mail",
                Some(json!({"mode": "off"}))
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );

        // switching Mail off hands the PHP back to its php.ini
        assert_eq!(
            call(Method::POST, "/api/mail/stop", None).await.0,
            StatusCode::OK
        );
        assert_ne!(get("/port.php").await, "18126");
        assert_eq!(
            call(Method::POST, "/api/mail/start", None).await.0,
            StatusCode::OK
        );
        assert_eq!(get("/port.php").await, "18126");
    }
    // nothing to send through: a site cannot be told to pass mail on
    assert_eq!(
        call(
            Method::PUT,
            "/api/mail/settings",
            Some(json!({"relay": {"mode": "off", "host": "", "auth": "none"}}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            Method::POST,
            "/api/sites/nope.local/mail",
            Some(json!({"mode": "all"}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (s, v) = call(Method::DELETE, "/api/mail/messages", None).await;
    assert!(s == StatusCode::OK && v["total"] == 0, "{v}");

    // stop frees the ports and is remembered
    let (s, v) = call(Method::POST, "/api/mail/stop", None).await;
    assert!(
        s == StatusCode::OK && v["running"] == false && v["enabled"] == false,
        "{v}"
    );
    assert!(
        [18125, 18126, 18127, 18128]
            .iter()
            .all(|p| std::net::TcpStream::connect(("127.0.0.1", *p)).is_err()),
        "every mail port is free again"
    );
    for tk in running.tasks {
        tk.abort();
    }
}

/// Composer as an app next to phpMyAdmin: a fake `php` stands in, so no network and no real Composer is needed.
#[tokio::test]
async fn composer_app_shows_its_version_and_updates() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp("data20");
    let root = tmp("root20");
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    let fake = phpd.join("php");
    std::fs::write(&fake, "#!/bin/sh\ncase \"$2\" in\n  --version) echo \"Composer version 2.8.0 2025-01-01 10:00:00\" ;;\n  self-update) echo \"Upgrading to 2.9.0\"; echo \"$COMPOSER_HOME\" > \"$(dirname \"$1\")/ran.txt\" ;;\n  *) exit 3 ;;\nesac\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    // a phar from the older bin/composer location
    std::fs::create_dir_all(root.join("bin").join("composer")).unwrap();
    std::fs::write(
        root.join("bin").join("composer").join("composer.phar"),
        vec![b'x'; 600_000],
    )
    .unwrap();
    let cfg = Config {
        http_port: 18097,
        https_port: 18462,
        control_port: 18120,
        db_port: 18320,
        data_root: Some(root.clone()),
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let (s, v) = api(
        18120,
        t,
        Method::POST,
        "/api/sites",
        Some(json!({"domain": "cp", "kind": "php", "php_dir": phpd})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");

    let (_, v) = api(18120, t, Method::GET, "/api/composer", None, None).await;
    assert_eq!(v["installed"], true, "{v}");
    assert_eq!(v["version"], "2.8.0", "{v}");
    // the phar moved next to phpMyAdmin; its cache and credentials stay outside the served apps folder
    assert!(
        root.join("apps")
            .join("composer")
            .join("composer.phar")
            .is_file(),
        "{v}"
    );
    assert!(
        !root
            .join("bin")
            .join("composer")
            .join("composer.phar")
            .exists(),
        "{v}"
    );
    assert!(
        v["path"]
            .as_str()
            .unwrap()
            .replace('\\', "/")
            .contains("apps/composer/composer.phar"),
        "{v}"
    );
    assert!(
        !v["home"]
            .as_str()
            .unwrap()
            .replace('\\', "/")
            .contains("/apps/"),
        "{v}"
    );

    let (s, v) = api(18120, t, Method::POST, "/api/composer/update", None, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let ran = std::fs::read_to_string(root.join("apps").join("composer").join("ran.txt")).unwrap();
    assert!(
        ran.replace('\\', "/").contains("bin/composer/home"),
        "{ran}"
    );
}
