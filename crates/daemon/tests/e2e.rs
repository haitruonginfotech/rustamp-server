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
    let cfg = Config { http_port: 18081, https_port: 18444, control_port: 18099, sites: vec![], ..Config::default() };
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
    assert_eq!(st["sites"][0]["domain"], "demo.local");
    assert_eq!(st["sites"][0]["url"], "https://demo.local:18444");
    assert_eq!(st["sites"][0]["running"], true);

    // served over TLS with the daemon's CA
    let (s, b) = https_get(18444, &ca_pem, "demo.local", "/").await;
    assert_eq!((s, b.as_str()), (StatusCode::OK, "hello from rustamp"));

    // the std-only client used by the CLI/desktop app works against the live daemon
    let d2 = dir.clone();
    let v = tokio::task::spawn_blocking(move || rustamp_core::control::call_with(&d2, "GET", "/api/status", None)).await.unwrap().unwrap();
    assert_eq!(v["sites"][0]["domain"], "demo.local");

    // persisted: a fresh load sees the site
    assert_eq!(rustamp_core::load(&dir).unwrap().sites.len(), 1);

    // remove: registry only, files stay
    assert_eq!(api(18099, &token, Method::DELETE, "/api/sites/demo.local", None, None).await.0, StatusCode::OK);
    assert!(www.join("index.html").exists());
    assert_eq!(api(18099, &token, Method::DELETE, "/api/sites/demo.local", None, None).await.0, StatusCode::NOT_FOUND);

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

#[tokio::test]
async fn php_manager_and_default_site_folder() {
    let dir = tmp("data2");
    let root = tmp("root2");
    let cfg = Config { http_port: 18082, https_port: 18445, control_port: 18100, data_root: Some(root.clone()), ..Config::default() };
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
    assert!(root.join("bin").join("php").is_dir() && root.join("bin").join("nodejs").is_dir() && root.join("www").is_dir());

    // adding a php site before any PHP exists is a clear error
    let (s, v) = api(18100, t, Method::POST, "/api/sites", Some(json!({"domain": "blog", "kind": "php"})), None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("no PHP installed"));

    // a build dropped in by hand is picked up
    let b1 = root.join("bin").join("php").join("php-8.2.1-nts");
    let b2 = root.join("bin").join("php").join("php-8.4.2-nts");
    for b in [&b1, &b2] {
        std::fs::create_dir_all(b.join("ext")).unwrap();
        std::fs::write(b.join(rustamp_daemon::php::php_cgi_name()), "").unwrap();
        std::fs::write(b.join("php.ini-development"), ";extension=curl\n;extension=mbstring\nmemory_limit = 128M\n").unwrap();
    }
    let (_, v) = api(18100, t, Method::GET, "/api/php", None, None).await;
    assert_eq!(v["installed"][0]["version"], "8.4.2");
    assert_eq!(v["default"], "php-8.4.2-nts"); // newest until one is ticked

    // tick a default
    let (s, v) = api(18100, t, Method::POST, "/api/php/default", Some(json!({"id": "php-8.2.1-nts"})), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["default"], "php-8.2.1-nts");
    assert_eq!(api(18100, t, Method::POST, "/api/php/default", Some(json!({"id": "../x"})), None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api(18100, t, Method::POST, "/api/php/default", Some(json!({"id": "nope"})), None).await.0, StatusCode::NOT_FOUND);

    // php.ini is created on first use; extensions and quick settings edit it
    let (_, v) = api(18100, t, Method::GET, "/api/php/php-8.2.1-nts/ini", None, None).await;
    assert!(v["content"].as_str().unwrap().contains("memory_limit"));
    assert!(b1.join("php.ini").is_file());
    let (s, v) = api(18100, t, Method::POST, "/api/php/php-8.2.1-nts/extensions", Some(json!({"name": "curl", "enabled": true})), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v["extensions"].as_array().unwrap().iter().any(|e| e["name"] == "curl" && e["enabled"] == true));
    let (s, _) = api(18100, t, Method::PUT, "/api/php/php-8.2.1-nts/settings", Some(json!({"settings": {"memory_limit": "512M"}})), None).await;
    assert_eq!(s, StatusCode::OK);
    let (_, v) = api(18100, t, Method::GET, "/api/php/php-8.2.1-nts/settings", None, None).await;
    assert_eq!(v["settings"]["memory_limit"], "512M");
    assert_eq!(api(18100, t, Method::PUT, "/api/php/php-8.2.1-nts/settings", Some(json!({"settings": {"memory_limit": "1;evil"}})), None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api(18100, t, Method::PUT, "/api/php/php-8.2.1-nts/settings", Some(json!({"settings": {"auto_prepend_file": "x"}})), None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api(18100, t, Method::GET, "/api/php/..%2f..%2fx/ini", None, None).await.0, StatusCode::BAD_REQUEST);
    let (s, _) = api(18100, t, Method::PUT, "/api/php/php-8.2.1-nts/ini", Some(json!({"content": "memory_limit = 64M\n"})), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(std::fs::read_to_string(b1.join("php.ini")).unwrap(), "memory_limit = 64M\n");

    // new php site without a folder or runtime: gets <root>/www/<name> and the default PHP
    let (s, v) = api(18100, t, Method::POST, "/api/sites", Some(json!({"domain": "blog", "kind": "php"})), None).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(v["domain"], "blog.local");
    assert!(root.join("www").join("blog").join("index.php").is_file());
    let (_, st) = api(18100, t, Method::GET, "/api/status", None, None).await;
    assert_eq!(st["sites"][0]["php_dir"], json!(b1));
    // static site, default folder
    let (s, _) = api(18100, t, Method::POST, "/api/sites", Some(json!({"domain": "docs", "kind": "static"})), None).await;
    assert_eq!(s, StatusCode::CREATED);
    assert!(root.join("www").join("docs").join("index.html").is_file());

    for t in running.tasks { t.abort(); }
}

#[tokio::test]
async fn stack_move_from_localwp_into_bin() {
    let dir = tmp("data3");
    let root = tmp("root3");
    let appdata = tmp("appdata3");
    // SAFETY: test-only; only this test reads APPDATA-dependent discovery for mysql.
    unsafe { std::env::set_var("APPDATA", &appdata) };
    let build = appdata.join("Local").join("lightning-services").join("mysql-8.0.35+4");
    let exe_dir = build.join("bin").join("win64").join("bin");
    std::fs::create_dir_all(&exe_dir).unwrap();
    let mysqld = rustamp_daemon::stack::kind("mysql").unwrap().exe_name();
    std::fs::write(exe_dir.join(&mysqld), "").unwrap();
    let cfg = Config { http_port: 18083, https_port: 18446, control_port: 18101, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();

    let (s, v) = api(18101, t, Method::GET, "/api/stack/mysql", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["installed"].as_array().unwrap().len(), 0);
    assert_eq!(v["external"][0]["origin"], "LocalWP");
    assert!(root.join("bin").join("mysql").is_dir() && root.join("bin").join("nginx").is_dir() && root.join("bin").join("apache").is_dir());
    assert_eq!(api(18101, t, Method::GET, "/api/stack/redis", None, None).await.0, StatusCode::NOT_FOUND);
    // not something the scan reported
    assert_eq!(api(18101, t, Method::POST, "/api/stack/mysql/import", Some(json!({"build": "/etc"})), None).await.0, StatusCode::NOT_FOUND);

    let (s, v) = api(18101, t, Method::POST, "/api/stack/mysql/import", Some(json!({"build": build})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["id"], "mysql-8.0.35-4");
    assert!(root.join("bin").join("mysql").join("mysql-8.0.35-4").join("bin").join("win64").join("bin").join(&mysqld).is_file());
    assert!(!build.exists());
    assert_eq!(v["overview"]["installed"][0]["version"], "8.0.35");
    // Default: the only build is marked; picking an unknown or invalid one is refused; a valid pick sticks.
    assert_eq!(v["overview"]["installed"][0]["is_default"], true);
    assert_eq!(api(18101, t, Method::POST, "/api/stack/mysql/default", Some(json!({"id": "nope"})), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api(18101, t, Method::POST, "/api/stack/mysql/default", Some(json!({"id": "../x"})), None).await.0, StatusCode::BAD_REQUEST);
    let (s, v) = api(18101, t, Method::POST, "/api/stack/mysql/default", Some(json!({"id": "mysql-8.0.35-4"})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["installed"][0]["is_default"], true);
    assert_eq!(running.daemon.config().await.defaults.get("mysql").map(String::as_str), Some("mysql-8.0.35-4"));
    for t in running.tasks { t.abort(); }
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
    let build = root.join("bin").join("mariadb").join("mariadb-10.11.0-linux");
    fake_mariadb(&build, sbin);
    let cfg = Config { http_port: 18084, https_port: 18447, control_port: 18102, db_port: 18307, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();

    let (s, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["engines"][0]["key"], "mariadb/mariadb-10.11.0-linux", "{v}");
    let (s, v) = api(18102, t, Method::POST, "/api/db/stop", None, None).await; // it started by itself with the app
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = api(18102, t, Method::POST, "/api/db/start", None, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(root.join("data").join("mariadb-10.11").join("mysql").is_dir());
    let (_, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    assert_eq!(v["running"], true);
    assert_eq!(v["port"], 18307);
    // create a database; bad names are refused
    assert_eq!(api(18102, t, Method::POST, "/api/db/databases", Some(json!({"name": "a`; drop"})), None).await.0, StatusCode::BAD_REQUEST);
    let (s, v) = api(18102, t, Method::POST, "/api/db/databases", Some(json!({"name": "shop_1"})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    assert_eq!(v["databases"], json!(["shop_1"]));
    assert_eq!(v["database_details"][0]["name"], "shop_1", "{v}");
    assert_eq!(v["database_details"][0]["collation"], "utf8mb4_unicode_ci", "{v}");
    // update (collation), create with another collation, drop; the server's own schemas are untouchable
    let (s, v) = api(18102, t, Method::POST, "/api/db/databases/alter", Some(json!({"name": "shop_1", "collation": "utf8mb4_general_ci"})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(api(18102, t, Method::POST, "/api/db/databases/alter", Some(json!({"name": "mysql", "collation": "utf8mb4_general_ci"})), None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api(18102, t, Method::POST, "/api/db/databases/drop", Some(json!({"name": "mysql"})), None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api(18102, t, Method::POST, "/api/db/databases", Some(json!({"name": "blog", "collation": "utf8mb4_bin"})), None).await.0, StatusCode::OK);
    let (_, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    let d = v["database_details"].as_array().unwrap();
    assert_eq!(d.iter().find(|x| x["name"] == "shop_1").unwrap()["collation"], "utf8mb4_general_ci", "{v}");
    assert_eq!(d.iter().find(|x| x["name"] == "blog").unwrap()["collation"], "utf8mb4_bin", "{v}");
    assert_eq!(api(18102, t, Method::POST, "/api/db/databases/drop", Some(json!({"name": "blog"})), None).await.0, StatusCode::OK);
    let (_, v) = api(18102, t, Method::GET, "/api/db", None, None).await;
    assert_eq!(v["databases"], json!(["shop_1"]));
    assert_eq!(running.daemon.config().await.db_engine.as_deref(), Some("mariadb/mariadb-10.11.0-linux"));
    // switching engine: refused while running, unknown engines refused, then remembered after a stop
    assert_eq!(api(18102, t, Method::POST, "/api/db/engine", Some(json!({"engine": "mariadb/mariadb-10.11.0-linux"})), None).await.0, StatusCode::CONFLICT);
    // stop: the port is released
    assert_eq!(api(18102, t, Method::POST, "/api/db/stop", None, None).await.0, StatusCode::OK);
    assert!(std::net::TcpStream::connect(("127.0.0.1", 18307)).is_err());
    assert_eq!(api(18102, t, Method::POST, "/api/db/databases", Some(json!({"name": "x"})), None).await.0, StatusCode::CONFLICT);
    assert_eq!(api(18102, t, Method::POST, "/api/db/engine", Some(json!({"engine": "mysql/mysql-8.4.3-winx64"})), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(api(18102, t, Method::POST, "/api/db/engine", Some(json!({"engine": "mariadb/mariadb-10.11.0-linux"})), None).await.0, StatusCode::OK);
    for t in running.tasks { t.abort(); }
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
    if std::env::var("RUSTAMP_TEST_NET").is_err() || !sbin.is_file() || !std::path::Path::new("/usr/bin/php").is_file() {
        eprintln!("skipped: needs RUSTAMP_TEST_NET=1, mariadbd and php");
        return;
    }
    let dir = tmp("data5");
    let root = tmp("root5");
    fake_mariadb(&root.join("bin").join("mariadb").join("mariadb-10.11.0-linux"), sbin);
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php", phpd.join("php")).unwrap();
    let cfg = Config { http_port: 18085, https_port: 18448, control_port: 18103, db_port: 18308, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let (s, v) = api(18103, t, Method::POST, "/api/sites", Some(json!({"domain": "blog", "kind": "php", "php_dir": phpd})), None).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let body = json!({"domain": "blog.local", "admin_user": "boss", "admin_pass": "s3cret-pass", "admin_email": "boss@example.local", "title": "My Blog"});
    // refused while the database server is down
    assert_eq!(api(18103, t, Method::POST, "/api/wordpress/install", Some(body.clone()), None).await.0, StatusCode::CONFLICT);
    assert_eq!(api(18103, t, Method::POST, "/api/db/start", None, None).await.0, StatusCode::OK);
    // bad input
    assert_eq!(api(18103, t, Method::POST, "/api/wordpress/install", Some(json!({"domain": "blog.local", "admin_user": "a b", "admin_pass": "s3cret-pass"})), None).await.0, StatusCode::BAD_REQUEST);
    let (s, v) = api(18103, t, Method::POST, "/api/wordpress/install", Some(body), None).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    assert_eq!(v["database"], "wp_blog");
    let mut state = String::new();
    for _ in 0..240 {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let (_, st) = api(18103, t, Method::GET, "/api/wordpress/jobs", None, None).await;
        if let Some(j) = st["jobs"].as_array().and_then(|a| a.iter().find(|j| j["id"] == "wp:blog.local")) {
            state = j["state"].as_str().unwrap_or("").to_string();
            if state == "error" { panic!("{j}"); }
            if state == "done" { break; }
        }
    }
    assert_eq!(state, "done");
    let site = root.join("www").join("blog");
    assert!(site.join("wp-config.php").is_file() && site.join("wp-admin").is_dir() && !site.join(".rustamp-install.php").exists());
    // random 2-3 letter table prefix, not the default wp_
    let cfgtxt = std::fs::read_to_string(site.join("wp-config.php")).unwrap();
    let prefix = cfgtxt.split("$table_prefix = '").nth(1).and_then(|r| r.split('\'').next()).unwrap().to_string();
    let letters = prefix.strip_suffix('_').unwrap();
    assert!((2..=3).contains(&letters.len()) && letters.chars().all(|c| c.is_ascii_lowercase()), "{prefix}");
    let q = format!("select option_value from wp_blog.{prefix}options where option_name in ('siteurl','blogname') order by option_name");
    let out = std::process::Command::new("mariadb").args(["-h127.0.0.1", "-P18308", "-uroot", "-N", "-e", &q]).output().unwrap();
    let out = String::from_utf8_lossy(&out.stdout);
    assert!(out.contains("https://blog.local:18448") && out.contains("My Blog"), "{out}");
    // a second install into the same folder is refused
    assert_eq!(api(18103, t, Method::POST, "/api/wordpress/install", Some(json!({"domain": "blog.local", "admin_pass": "s3cret-pass"})), None).await.0, StatusCode::CONFLICT);
    // one-click login: lists the administrators, then makes a single-use link
    let (s, v) = api(18103, t, Method::GET, "/api/sites/blog.local/wp-users", None, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["users"][0]["login"], "boss", "{v}");
    let uid = v["users"][0]["id"].as_u64().unwrap();
    let (s, v) = api(18103, t, Method::POST, "/api/sites/blog.local/wp-login", Some(json!({ "user": uid })), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let url = v["url"].as_str().unwrap();
    assert!(url.starts_with("https://blog.local:18448/wp-auto-login-") && url.ends_with(".php"), "{url}");
    let page = site.join(url.rsplit('/').next().unwrap());
    assert!(page.is_file(), "the login page must exist until it is opened");
    let _ = page;
    api(18103, t, Method::POST, "/api/db/stop", None, None).await;
    for t in running.tasks { t.abort(); }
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
    let cfg = Config { http_port: 18086, https_port: 18449, control_port: 18104, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    // no runtime picked / unknown runtime
    assert_eq!(api(18104, t, Method::POST, "/api/sites", Some(json!({"domain": "x", "kind": "app", "root": app, "runtime": "ruby"})), None).await.0, StatusCode::BAD_REQUEST);
    let (s, v) = api(18104, t, Method::POST, "/api/sites", Some(json!({"domain": "py", "kind": "app", "root": app, "runtime": "python"})), None).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let site = running.daemon.config().await.site("py.local").cloned().unwrap();
    let rustamp_core::SiteKind::App { cmd, port, .. } = site.kind else { panic!("not an app") };
    assert_eq!(cmd, "python app.py");
    let mut body = String::new();
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let (st, b) = https_get(18449, running.daemon.ca_pem(), "py.local", "/").await;
        if st == StatusCode::OK { body = b; break; }
    }
    assert_eq!(body, format!("hello from python {port}"));
    let (_, v) = api(18104, t, Method::GET, "/api/status", None, None).await;
    assert_eq!(v["sites"][0]["kind"], "app");
    // Laravel: the document root becomes public/
    let (s, v) = api(18104, t, Method::POST, "/api/sites", Some(json!({"domain": "lv", "kind": "php", "root": lv, "php_dir": phpd})), None).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let lsite = running.daemon.config().await.site("lv.local").cloned().unwrap();
    let rustamp_core::SiteKind::Php { root: r, .. } = lsite.kind else { panic!() };
    assert_eq!(r, lv.join("public"));
    // removing the site stops the app
    assert_eq!(api(18104, t, Method::DELETE, "/api/sites/py.local", None, None).await.0, StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
    for t in running.tasks { t.abort(); }
}

/// Real nginx and apache (system packages mimicking Windows-style builds) behind the gateway.
#[tokio::test]
async fn nginx_and_apache_backends() {
    let (ng, ap, pc) = (std::path::Path::new("/usr/sbin/nginx"), std::path::Path::new("/usr/sbin/apache2"), std::path::Path::new("/usr/bin/php-cgi"));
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
    std::fs::write(site.join("index.php"), "<?php echo 'php ' . ($_SERVER['HTTPS'] ?? '-') . ' ' . ($_SERVER['REQUEST_URI'] ?? '');").unwrap();
    let st = root.join("www").join("st");
    std::fs::create_dir_all(&st).unwrap();
    std::fs::write(st.join("index.html"), "static page").unwrap();
    let cfg = Config { http_port: 18087, https_port: 18450, control_port: 18105, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    assert_eq!(api(18105, t, Method::POST, "/api/sites", Some(json!({"domain": "wp", "kind": "php", "root": site, "php_dir": phpd})), None).await.0, StatusCode::CREATED);
    assert_eq!(api(18105, t, Method::POST, "/api/sites", Some(json!({"domain": "st", "kind": "static", "root": st})), None).await.0, StatusCode::CREATED);
    assert_eq!(api(18105, t, Method::POST, "/api/sites/wp.local/server", Some(json!({"server": "iis"})), None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api(18105, t, Method::POST, "/api/sites/nope.local/server", Some(json!({"server": "nginx"})), None).await.0, StatusCode::NOT_FOUND);
    let ca = running.daemon.ca_pem().to_string();
    let get = |host: &'static str, path: &'static str| {
        let ca = ca.clone();
        async move {
            let mut last = String::new();
            for _ in 0..60 {
                let (s, b) = https_get(18450, &ca, host, path).await;
                if s == StatusCode::OK { return b; }
                last = format!("{s} {b}");
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            format!("(timeout: {last})")
        }
    };
    assert!(get("wp.local", "/").await.starts_with("php "));
    for server in ["nginx", "apache"] {
        let (s, v) = api(18105, t, Method::POST, "/api/sites/wp.local/server", Some(json!({"server": server})), None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        api(18105, t, Method::POST, "/api/sites/st.local/server", Some(json!({"server": server})), None).await;
        let body = get("wp.local", "/some/pretty/url?x=1").await;
        assert_eq!(body, "php on /some/pretty/url?x=1", "{server}: {body}");
        assert_eq!(get("st.local", "/").await, "static page", "{server}");
        let (_, st) = api(18105, t, Method::GET, "/api/status", None, None).await;
        assert!(st["sites"].as_array().unwrap().iter().any(|x| x["domain"] == "wp.local" && x["server"] == server));
    }
    // back to the gateway
    assert_eq!(api(18105, t, Method::POST, "/api/sites/wp.local/server", Some(json!({"server": "gateway"})), None).await.0, StatusCode::OK);
    assert_eq!(api(18105, t, Method::POST, "/api/sites/st.local/server", Some(json!({"server": null})), None).await.0, StatusCode::OK);
    assert_eq!(get("st.local", "/").await, "static page");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    for t in running.tasks { t.abort(); }
}

/// phpMyAdmin: downloaded, configured for the RUSTAMP database server and served as phpmyadmin.local.
#[tokio::test]
async fn phpmyadmin_installs_and_opens() {
    let sbin = std::path::Path::new("/usr/sbin/mariadbd");
    if std::env::var("RUSTAMP_TEST_NET").is_err() || !sbin.is_file() || !std::path::Path::new("/usr/bin/php-cgi").is_file() {
        eprintln!("skipped: needs RUSTAMP_TEST_NET=1, mariadbd and php-cgi");
        return;
    }
    let dir = tmp("data8");
    let root = tmp("root8");
    fake_mariadb(&root.join("bin").join("mariadb").join("mariadb-10.11.0-linux"), sbin);
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php-cgi", phpd.join("php-cgi")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php", phpd.join("php")).unwrap();
    // Linux builds have no ext/ folder: an own php.ini (never overwritten) loads the system extensions.
    std::fs::write(phpd.join("php.ini"), "extension=mysqli\nextension=mbstring\nextension=session\n").unwrap();
    let cfg = Config { http_port: 18088, https_port: 18451, control_port: 18106, db_port: 18309, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let (_, v) = api(18106, t, Method::GET, "/api/phpmyadmin", None, None).await;
    assert_eq!(v["tools"].as_array().unwrap().len(), 0);
    assert_eq!(v["missing"].as_array().unwrap().len(), 3);
    assert_eq!(api(18106, t, Method::POST, "/api/db/start", None, None).await.0, StatusCode::OK);
    assert_eq!(api(18106, t, Method::POST, "/api/phpmyadmin/install", None, None).await.0, StatusCode::ACCEPTED);
    let mut state = String::new();
    for _ in 0..300 {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let (_, v) = api(18106, t, Method::GET, "/api/phpmyadmin", None, None).await;
        state = v["jobs"].as_array().and_then(|j| j.iter().find(|j| j["id"] == "tool:phpmyadmin")).map(|j| j["state"].as_str().unwrap_or("").to_string()).unwrap_or_default();
        if state == "error" { panic!("{v}"); }
        if state == "done" { break; }
    }
    assert_eq!(state, "done");
    let (_, v) = api(18106, t, Method::GET, "/api/phpmyadmin", None, None).await;
    assert!(v["tools"][0]["version"].as_str().unwrap_or("").contains('.'), "{v}");
    assert_eq!(v["tools"][0]["name"], "phpmyadmin");
    assert_eq!(v["tools"][0]["kind"], "phpmyadmin");
    assert_eq!(v["tools"][0]["url"], "http://localhost:18088/phpmyadmin/");
    assert_eq!(v["tools"][0]["https_url"], "https://localhost:18451/phpmyadmin/");
    let cfgphp = std::fs::read_to_string(root.join("apps").join("phpmyadmin").join("config.inc.php")).unwrap();
    assert!(cfgphp.contains("['port'] = 18309;"));
    // plain HTTP on localhost: no redirect, no certificate
    let mut page = String::new();
    for _ in 0..60 {
        page = http_raw(18088, "localhost", "/phpmyadmin/index.php?route=/server/databases").await;
        if page.starts_with("HTTP/1.1 200") && page.contains("information_schema") { break; }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("information_schema"), "{}", &page[page.len().saturating_sub(1500)..]);
    // /phpmyadmin gets its trailing slash; other hosts still redirect to HTTPS
    let r = http_raw(18088, "localhost", "/phpmyadmin").await;
    assert!(r.starts_with("HTTP/1.1 301") && r.to_lowercase().contains("location: /phpmyadmin/"), "{r}");
    let r = http_raw(18088, "localhost", "/other").await;
    assert!(r.starts_with("HTTP/1.1 301") && r.to_lowercase().contains("location: https://localhost:18451/other"), "{r}");
    // HTTPS on localhost answers too (the certificate itself is only trusted once the CA allows localhost)
    let (s, _) = https_get(18451, &running.daemon.ca_pem().to_string(), "localhost", "/phpmyadmin/themes/pmahomme/img/logo_right.png").await;
    assert_eq!(s, StatusCode::OK);
    // the newest version is already there: check says so, and an update is a no-op that still ends in "done"
    let (s, c) = api(18106, t, Method::POST, "/api/tools/check", Some(json!({"kind": "phpmyadmin"})), None).await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["update"], false, "{c}");
    assert_eq!(api(18106, t, Method::POST, "/api/tools/update", Some(json!({"kind": "phpmyadmin"})), None).await.0, StatusCode::ACCEPTED);
    // changing the database account reaches phpMyAdmin without touching its files by hand
    let (s, v) = api(18106, t, Method::POST, "/api/db/account", Some(json!({"user": "dev", "pass": "s3'cret"})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let cfgphp = std::fs::read_to_string(root.join("apps").join("phpmyadmin").join("config.inc.php")).unwrap();
    assert!(cfgphp.contains("['user'] = 'dev';") && cfgphp.contains("s3\\'cret") && cfgphp.contains("AllowNoPassword'] = false"), "{cfgphp}");
    let mut page = String::new();
    for _ in 0..40 {
        page = http_raw(18088, "localhost", "/phpmyadmin/index.php?route=/server/databases").await;
        if page.starts_with("HTTP/1.1 200") && page.contains("information_schema") { break; }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert!(page.contains("information_schema"), "{}", &page[page.len().saturating_sub(800)..]);
    // the server really changed: stop, start again and the saved account is the one that works
    api(18106, t, Method::POST, "/api/db/stop", None, None).await;
    assert_eq!(api(18106, t, Method::POST, "/api/db/start", None, None).await.0, StatusCode::OK);
    let (_, v) = api(18106, t, Method::GET, "/api/db", None, None).await;
    assert!(v["databases"].is_array() && v["user"] == "dev" && v["pass_set"] == true, "{v}");
    api(18106, t, Method::POST, "/api/db/stop", None, None).await;
    for t in running.tasks { t.abort(); }
}

/// A bare HTTP/1.1 request; returns the raw response text.
async fn http_raw(port: u16, host: &str, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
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
    std::fs::write(apps.join("adminer").join("adminer-5.4.1.php"), "<?php echo 'adminer says ' . ($_GET['username'] ?? '-') . ' ' . $_SERVER['SCRIPT_NAME'];").unwrap();
    let cfg = Config { http_port: 18089, https_port: 18452, control_port: 18107, db_port: 18310, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let r = http_raw(18089, "localhost", "/adminer/?username=root").await;
    assert!(r.starts_with("HTTP/1.1 200") && r.contains("adminer says root /adminer/adminer-5.4.1.php"), "{r}");
    // a phpMyAdmin appears later, inside its own top folder, without config.inc.php
    let inner = apps.join("phpmyadmin").join("phpMyAdmin-9.9.9-all-languages");
    std::fs::create_dir_all(inner.join("libraries")).unwrap();
    std::fs::write(inner.join("config.sample.inc.php"), "<?php").unwrap();
    std::fs::write(inner.join("index.php"), "<?php echo 'pma ' . (is_file(__DIR__ . '/config.inc.php') ? 'configured' : 'bare');").unwrap();
    let (_, v) = api(18107, t, Method::GET, "/api/phpmyadmin", None, None).await; // re-scans
    let names: Vec<_> = v["tools"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, vec!["adminer", "phpmyadmin"], "{v}");
    assert!(v["tools"][0]["url"].as_str().unwrap().contains("rustamp-login.php?rustamp-login=1"), "{v}");
    assert!(root.join("apps/adminer/rustamp-login.php").is_file());
    let r = http_raw(18089, "localhost", "/phpmyadmin/").await;
    assert!(r.starts_with("HTTP/1.1 200") && r.contains("pma configured"), "{r}");
    for t in running.tasks { t.abort(); }
}


/// Request with a cookie jar of one: returns (raw response, Set-Cookie pairs).
async fn http_cookie(port: u16, path: &str, cookie: &str) -> (String, String) {
    let ck = if cookie.is_empty() { String::new() } else { format!("Cookie: {cookie}\r\n") };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\n{ck}Connection: close\r\n\r\n").as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = c.read_to_end(&mut out).await;
    let text = String::from_utf8_lossy(&out).into_owned();
    let jar: Vec<String> = text.lines().filter(|l| l.to_ascii_lowercase().starts_with("set-cookie:")).filter_map(|l| l.split_once(':').map(|x| x.1.trim().split(';').next().unwrap_or("").to_string())).collect();
    (text, jar.join("; "))
}

/// Adminer and AdminNeo open already signed in with the saved account, empty password included, and keep working after
/// the account is changed. Needs the real single-file downloads in /tmp/tools (kept out of the repo).
#[tokio::test]
async fn adminer_and_adminneo_sign_in_with_the_saved_account() {
    let (a, n) = (std::path::Path::new("/tmp/tools/adminer.php"), std::path::Path::new("/tmp/tools/adminneo.php"));
    let sbin = std::path::Path::new("/usr/sbin/mariadbd");
    if !a.is_file() || !n.is_file() || !sbin.is_file() || !std::path::Path::new("/usr/bin/php-cgi").is_file() {
        eprintln!("skipped: needs /tmp/tools/adminer.php, adminneo.php, mariadbd and php-cgi");
        return;
    }
    let dir = tmp("data10");
    let root = tmp("root10");
    fake_mariadb(&root.join("bin").join("mariadb").join("mariadb-10.11.0-linux"), sbin);
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php-cgi", phpd.join("php-cgi")).unwrap();
    std::fs::write(phpd.join("php.ini"), "extension=mysqli\nextension=mbstring\nextension=session\n").unwrap();
    for (d, f, src) in [("adminer", "adminer.php", a), ("adminneo", "adminneo.php", n)] {
        std::fs::create_dir_all(root.join("apps").join(d)).unwrap();
        std::fs::copy(src, root.join("apps").join(d).join(f)).unwrap();
    }
    let cfg = Config { http_port: 18090, https_port: 18453, control_port: 18108, db_port: 18311, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    assert_eq!(api(18108, t, Method::POST, "/api/db/start", None, None).await.0, StatusCode::OK);
    let (_, v) = api(18108, t, Method::GET, "/api/phpmyadmin", None, None).await;
    let kinds: Vec<_> = v["tools"].as_array().unwrap().iter().map(|x| format!("{}:{}", x["name"].as_str().unwrap(), x["kind"].as_str().unwrap())).collect();
    assert_eq!(kinds, vec!["adminer:adminer", "adminneo:adminneo"], "{v}");
    assert!(v["tools"][0]["version"].as_str().unwrap_or("").contains('.') && v["tools"][1]["version"].as_str().unwrap_or("").contains('.'), "{v}");
    let signed_in = |who: &'static str| async move {
        let mut last = String::new();
        for _ in 0..3 {
            let (r1, jar) = http_cookie(18090, &format!("/{who}/rustamp-login.php?rustamp-login=1"), "").await;
            let loc = r1.lines().find(|l| l.to_ascii_lowercase().starts_with("location:")).map(|l| l.split_once(':').unwrap().1.trim().to_string()).unwrap_or_default();
            let path = if loc.starts_with('/') { loc } else { format!("/{who}/{loc}") };
            let (r2, _) = http_cookie(18090, &path, &jar).await;
            last = format!("{path} :: {} :: {}", r1.lines().take(6).collect::<Vec<_>>().join(" | "), r2.split("\r\n\r\n").nth(1).unwrap_or("").chars().filter(|c| !c.is_control()).take(1500).collect::<String>());
            if r2.contains("@localhost") || r2.contains("@127.0.0.1") { return (true, r2); }
        }
        (false, last)
    };
    for who in ["adminer", "adminneo"] {
        let (ok, page) = signed_in(who).await;
        assert!(ok && page.contains("root@"), "{who} empty password: {page}");
    }
    let (s, v) = api(18108, t, Method::POST, "/api/db/account", Some(json!({"user": "dev", "pass": "p@ss w0rd"})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    for who in ["adminer", "adminneo"] {
        let (ok, page) = signed_in(who).await;
        assert!(ok && page.contains("dev@"), "{who} after the change: {page}");
    }
    api(18108, t, Method::POST, "/api/db/stop", None, None).await;
    for t in running.tasks { t.abort(); }
}

/// Install an older Adminer, check for an update on adminer.org, update, roll back, go forward again.
#[tokio::test]
async fn tool_update_and_rollback() {
    if std::env::var("RUSTAMP_TEST_NET").is_err() || !std::path::Path::new("/usr/bin/php-cgi").is_file() {
        eprintln!("skipped: needs RUSTAMP_TEST_NET=1 and php-cgi");
        return;
    }
    let dir = tmp("data11");
    let root = tmp("root11");
    let phpd = root.join("bin").join("php").join("php-8.3.6-linux");
    std::fs::create_dir_all(&phpd).unwrap();
    std::os::unix::fs::symlink("/usr/bin/php-cgi", phpd.join("php-cgi")).unwrap();
    std::fs::write(phpd.join("php.ini"), "extension=mysqli\nextension=mbstring\nextension=session\n").unwrap();
    let cfg = Config { http_port: 18091, https_port: 18454, control_port: 18109, db_port: 18312, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let wait = |what: &'static str| async move {
        for _ in 0..120 {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let (_, v) = api(18109, t, Method::GET, "/api/phpmyadmin", None, None).await;
            let st = v["jobs"].as_array().and_then(|j| j.iter().find(|j| j["id"] == "tool:adminer")).map(|j| (j["state"].as_str().unwrap_or("").to_string(), j["error"].to_string())).unwrap_or_default();
            if st.0 == "error" { panic!("{what}: {}", st.1); }
            if st.0 == "done" { return v; }
        }
        panic!("{what}: timeout");
    };
    let (s, v) = api(18109, t, Method::POST, "/api/tools/install", Some(json!({"kind": "adminer", "version": "6.3.0"})), None).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let v = wait("install").await;
    assert_eq!(v["tools"][0]["version"], "6.3.0", "{v}");
    assert_eq!(v["tools"][0]["kind"], "adminer");
    let (s, c) = api(18109, t, Method::POST, "/api/tools/check", Some(json!({"kind": "adminer"})), None).await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert!(c["update"] == true && c["installed"] == "6.3.0" && c["latest"].as_str().unwrap().contains('.'), "{c}");
    let latest = c["latest"].as_str().unwrap().to_string();
    assert_eq!(api(18109, t, Method::POST, "/api/tools/update", Some(json!({"kind": "adminer"})), None).await.0, StatusCode::ACCEPTED);
    let v = wait("update").await;
    assert_eq!(v["tools"][0]["version"], latest.as_str(), "{v}");
    assert_eq!(v["tools"][0]["saved"], json!(["6.3.0"]), "{v}");
    let (s, v) = api(18109, t, Method::POST, "/api/tools/rollback", Some(json!({"name": "adminer", "version": "6.3.0"})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, v) = api(18109, t, Method::GET, "/api/phpmyadmin", None, None).await;
    assert_eq!(v["tools"][0]["version"], "6.3.0", "{v}");
    assert_eq!(v["tools"][0]["saved"], json!([latest]), "{v}");
    // still served after the swap
    let r = http_raw(18091, "localhost", "/adminer/").await;
    assert!(r.starts_with("HTTP/1.1 200"), "{}", &r[..r.len().min(300)]);
    assert_eq!(api(18109, t, Method::POST, "/api/tools/rollback", Some(json!({"name": "adminer", "version": "../x"})), None).await.0, StatusCode::BAD_REQUEST);
    for t in running.tasks { t.abort(); }
}

/// The gateway ports can be moved from Settings while running; a busy port is refused and the old ones keep working.
#[tokio::test]
async fn gateway_ports_can_be_changed_live() {
    let dir = tmp("data12");
    let cfg = Config { http_port: 18092, https_port: 18455, control_port: 18110, db_port: 18313, data_root: Some(tmp("root12")), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let r = http_raw(18092, "x.local", "/").await;
    assert!(r.to_lowercase().contains("location: https://x.local:18455/"), "{r}");
    // a busy port is reported and nothing changes
    let busy = std::net::TcpListener::bind(("127.0.0.1", 18457)).unwrap();
    let (_, c) = api(18110, t, Method::POST, "/api/settings/port-check", Some(json!({"port": 18457})), None).await;
    assert_eq!(c["free"], false, "{c}");
    let (s, v) = api(18110, t, Method::PUT, "/api/settings", Some(json!({"http_port": 18456, "https_port": 18457})), None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert!(http_raw(18092, "x.local", "/").await.contains("18455"), "old ports must be restored");
    drop(busy);
    // bad input
    assert_eq!(api(18110, t, Method::PUT, "/api/settings", Some(json!({"http_port": 18456, "https_port": 18456})), None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(api(18110, t, Method::PUT, "/api/settings", Some(json!({"http_port": 18110})), None).await.0, StatusCode::BAD_REQUEST);
    // move both
    let (s, v) = api(18110, t, Method::PUT, "/api/settings", Some(json!({"http_port": 18456, "https_port": 18457})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["http_port"].as_u64(), v["https_port"].as_u64()), (Some(18456), Some(18457)));
    let r = http_raw(18456, "x.local", "/").await;
    assert!(r.to_lowercase().contains("location: https://x.local:18457/"), "{r}");
    assert!(std::net::TcpStream::connect(("127.0.0.1", 18092)).is_err(), "old HTTP port should be closed");
    assert_eq!(rustamp_core::load(&dir).unwrap().https_port, 18457);
    // only HTTPS moves (HTTP keeps its port)
    let (s, v) = api(18110, t, Method::PUT, "/api/settings", Some(json!({"https_port": 18458})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(http_raw(18456, "x.local", "/").await.contains("18458"));
    // database port: busy -> refused, same as another RUSTAMP port -> refused, free -> saved
    let busy = std::net::TcpListener::bind(("127.0.0.1", 18314)).unwrap();
    assert_eq!(api(18110, t, Method::PUT, "/api/settings", Some(json!({"db_port": 18314})), None).await.0, StatusCode::CONFLICT);
    drop(busy);
    assert_eq!(api(18110, t, Method::PUT, "/api/settings", Some(json!({"db_port": 18110})), None).await.0, StatusCode::BAD_REQUEST);
    let (s, v) = api(18110, t, Method::PUT, "/api/settings", Some(json!({"db_port": 18314})), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["db_port"], 18314);
    assert_eq!(rustamp_core::load(&dir).unwrap().db_port, 18314);
    for t in running.tasks { t.abort(); }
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
    fake_mariadb(&root.join("bin").join("mariadb").join("mariadb-10.11.0-linux"), sbin);
    let busy = std::net::TcpListener::bind(("127.0.0.1", 18330)).unwrap();
    let cfg = Config { http_port: 18093, https_port: 18458, control_port: 18111, db_port: 18330, data_root: Some(root.clone()), ..Config::default() };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    let t = running.daemon.token.clone();
    let t = t.as_str();
    let mut v = json!({});
    for _ in 0..120 {
        v = api(18111, t, Method::GET, "/api/db", None, None).await.1;
        if v["running"] == true { break; }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert_eq!(v["running"], true, "{v}");
    assert_eq!(v["port"], 3307, "{v}");
    assert_eq!(rustamp_core::load(&dir).unwrap().db_port, 3307);
    let _ = api(18111, t, Method::POST, "/api/db/stop", None, None).await;
    drop(busy);
    for t in running.tasks { t.abort(); }
}
