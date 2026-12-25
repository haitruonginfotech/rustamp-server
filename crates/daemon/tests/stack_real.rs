//! Hits the real nginx.org and nodejs.org. Runs only when RUSTAMP_TEST_NET=1 (needs curl, plus unzip on Linux / tar on Windows).
//!   cargo test -p rustamp-daemon --test stack_real -- --nocapture
use std::sync::Arc;

use rustamp_daemon::stack;

async fn list(kind: &'static str) -> Vec<stack::Release> {
    let k = stack::kind(kind).unwrap();
    let list = stack::fetch_releases(k).await.expect("release list");
    assert!(!list.is_empty());
    eprintln!(
        "{kind}: {:?}",
        list.iter()
            .map(|r| format!("{} ({}) {}", r.version, r.channel, r.size))
            .collect::<Vec<_>>()
    );
    // The file must exist where the list says (HEAD request, follows redirects).
    let out = std::process::Command::new("curl")
        .args([
            "-sIL",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "--max-time",
            "30",
            &list[0].url,
        ])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "200",
        "{}",
        list[0].url
    );
    list
}

async fn download(kind: &'static str) {
    let k = stack::kind(kind).unwrap();
    let list = list(kind).await;
    let root =
        std::env::temp_dir().join(format!("rustamp-stackreal-{kind}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bin = root.join("bin").join(kind);
    let jobs: Arc<rustamp_daemon::phpman::Jobs> = Arc::new(Default::default());
    let rel = list[0].clone();
    stack::install(jobs.clone(), bin.clone(), k, rel.clone()).await;
    let j = jobs.lock().unwrap().get(&rel.id).cloned().unwrap();
    assert_eq!(j.state, "done", "job: {j:?}");
    let have = stack::installed(&bin, k, None);
    assert_eq!(have.len(), 1, "{have:?}");
    assert_eq!(have[0].id, rel.id);
    assert!(
        !root
            .join("bin")
            .join(kind)
            .join(format!("{}.installing", rel.id))
            .exists()
    );
    // A second run refuses to overwrite.
    stack::install(jobs.clone(), bin.clone(), k, rel.clone()).await;
    assert_eq!(jobs.lock().unwrap().get(&rel.id).unwrap().state, "error");
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn nginx_and_node_download_from_official_sources() {
    if std::env::var("RUSTAMP_TEST_NET").is_err() {
        eprintln!("skipped: set RUSTAMP_TEST_NET=1");
        return;
    }
    download("nginx").await;
    download("nodejs").await;
    download("python").await;
    list("mysql").await;
    list("mariadb").await;
}

/// The big ones (hundreds of MB): also RUSTAMP_TEST_BIG=1.
#[tokio::test]
async fn mysql_and_mariadb_full_download() {
    if std::env::var("RUSTAMP_TEST_NET").is_err() || std::env::var("RUSTAMP_TEST_BIG").is_err() {
        eprintln!("skipped: set RUSTAMP_TEST_NET=1 and RUSTAMP_TEST_BIG=1");
        return;
    }
    download("mariadb").await;
    download("mysql").await;
}
