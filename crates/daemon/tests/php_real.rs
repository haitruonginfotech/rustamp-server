//! Runs only when RUSTAMP_TEST_PHP_DIR (dir containing php-cgi) and RUSTAMP_TEST_WWW (a folder with index.php) are set.
//! Windows example (PowerShell):
//!   $env:RUSTAMP_TEST_PHP_DIR="D:\laragon\bin\php\php-8.3.x-Win32-vs16-x64"; $env:RUSTAMP_TEST_WWW="D:\tmp\phpwww"
//!   cargo test -p rustamp-daemon --test php_real -- --nocapture
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use rustamp_core::{Config, SiteKind};
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::{CertificateDer, ServerName, pem::PemObject};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

#[tokio::test]
async fn real_php_cgi_end_to_end() {
    let (Some(php_dir), Some(www)) = (
        std::env::var_os("RUSTAMP_TEST_PHP_DIR"),
        std::env::var_os("RUSTAMP_TEST_WWW"),
    ) else {
        eprintln!("skipped: set RUSTAMP_TEST_PHP_DIR and RUSTAMP_TEST_WWW");
        return;
    };
    let www = std::path::PathBuf::from(www);
    std::fs::write(
        www.join("index.php"),
        r#"<?php header('X-Powered-By-Test: rustamp');
echo json_encode(['method'=>$_SERVER['REQUEST_METHOD'],'script'=>$_SERVER['SCRIPT_NAME'],'https'=>$_SERVER['HTTPS']??null,'post'=>$_POST,'q'=>$_GET]);"#,
    )
    .unwrap();
    let dir = std::env::temp_dir().join(format!("rustamp-phpreal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cfg = Config {
        http_port: 18082,
        https_port: 18445,
        control_port: 18098,
        sites: vec![],
        ..Config::default()
    };
    rustamp_core::save(&dir, &cfg).unwrap();
    let running = rustamp_daemon::start(&dir).await.unwrap();
    running
        .daemon
        .mutate(|c| {
            c.add_site(
                "phpapp",
                SiteKind::Php {
                    root: www,
                    php_dir: php_dir.into(),
                },
            )
            .map(|_| ())
        })
        .await
        .unwrap();

    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(running.daemon.ca_pem().as_bytes()).unwrap())
        .unwrap();
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let mut c = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    let connector = TlsConnector::from(Arc::new(c));

    let mut out = vec![];
    for (method, path, body) in [
        ("GET", "/index.php?a=1", ""),
        ("POST", "/blog/post-1?x=2", "name=rustamp&k=v"),
    ] {
        let tcp = TcpStream::connect(("127.0.0.1", 18445)).await.unwrap();
        let io = connector
            .connect(
                ServerName::try_from("phpapp.test".to_string()).unwrap(),
                tcp,
            )
            .await
            .unwrap();
        let (mut s, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io))
            .await
            .unwrap();
        tokio::spawn(conn);
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "phpapp.test:18445")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Full::new(Bytes::from(body)))
            .unwrap();
        let res = s.send_request(req).await.unwrap();
        assert_eq!(res.status(), 200);
        assert_eq!(res.headers()["x-powered-by-test"], "rustamp");
        out.push(
            String::from_utf8_lossy(&res.into_body().collect().await.unwrap().to_bytes())
                .into_owned(),
        );
    }
    println!("{}\n{}", out[0], out[1]);
    assert!(
        out[0].contains(r#""method":"GET""#)
            && out[0].contains(r#""q":{"a":"1"}"#)
            && out[0].contains(r#""https":"on""#)
    );
    assert!(
        out[1].contains(r#""method":"POST""#)
            && out[1].contains(r#""post":{"name":"rustamp","k":"v"}"#)
    );
    for t in running.tasks {
        t.abort();
    }
}
