//! Front-page screenshot of a site, taken with a browser that is already on the machine (Edge, Chrome, Brave or
//! Chromium) running headless. Nothing is uploaded anywhere; the PNG is kept under `<data dir>/screenshots`.
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// `RUSTAMP_BROWSER` wins; then the usual install places on Windows, or the first of the usual names on PATH.
pub fn find_browser() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RUSTAMP_BROWSER") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    if cfg!(windows) {
        let rel = [
            r"Microsoft\Edge\Application\msedge.exe",
            r"Google\Chrome\Application\chrome.exe",
            r"BraveSoftware\Brave-Browser\Application\brave.exe",
        ];
        for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var) {
                for r in rel {
                    let p = PathBuf::from(&base).join(r);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        None
    } else {
        let path = std::env::var_os("PATH")?;
        for name in [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
            "brave-browser",
        ] {
            for dir in std::env::split_paths(&path) {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }
}

pub fn file_for(shots: &Path, domain: &str) -> PathBuf {
    shots.join(format!(
        "{}.png",
        domain.replace(
            |c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'),
            "_"
        )
    ))
}

/// One go at the picture. `variant` picks the flags: modern headless, the classic one without a virtual-time budget,
/// and finally without the sandbox (a browser started from an elevated app can refuse to sandbox itself).
async fn attempt(
    browser: &Path,
    url: &str,
    host: &str,
    tmp: &Path,
    profile: &Path,
    variant: usize,
) -> Result<(), String> {
    let _ = std::fs::remove_file(tmp);
    let mut c = Command::new(browser);
    c.arg(if variant == 1 {
        "--headless"
    } else {
        "--headless=new"
    })
    .arg("--disable-gpu")
    .arg("--hide-scrollbars")
    .arg("--no-proxy-server")
    .arg("--mute-audio")
    .arg("--no-first-run")
    .arg("--no-default-browser-check")
    .arg("--disable-extensions")
    .arg("--disable-background-networking")
    .arg("--disable-features=Translate,msEdgeSignin,msEdgeSync")
    .arg("--ignore-certificate-errors") // the site is signed by RUSTAMP's own local CA
    .arg("--window-size=1280,800")
    .arg("--enable-logging=stderr")
    .arg("--v=0")
    .arg(format!("--host-resolver-rules=MAP {host} 127.0.0.1"))
    .arg(format!("--user-data-dir={}", profile.display()))
    .arg(format!("--screenshot={}", tmp.display()));
    if variant == 1 {
        c.arg("--run-all-compositor-stages-before-draw")
            .arg("--timeout=6000");
    } else {
        c.arg("--virtual-time-budget=8000"); // let scripts and images finish before the picture is taken
    }
    if variant == 2 || cfg!(unix) {
        c.arg("--no-sandbox"); // root in containers; the last resort elsewhere
    }
    // Some builds ignore the path and write `screenshot.png` into the working folder, so work in a folder we own.
    let work = profile.with_extension("work");
    let _ = std::fs::create_dir_all(&work);
    let stray = work.join("screenshot.png");
    c.current_dir(&work);
    c.arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let child = c.spawn().map_err(|e| {
        rustamp_core::diag::diag(
            "The browser could not be started",
            &format!("{}: {e}", browser.display()),
            "check that the browser still exists, or set RUSTAMP_BROWSER to another one",
        )
    })?;
    // Dropping the future on timeout drops the child, and kill_on_drop ends the browser.
    let waited = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output()).await;
    let (code, log) = match waited {
        Err(_) => {
            // Some builds keep running after the picture is written, so a file that is there still counts.
            if std::fs::metadata(tmp)
                .map(|m| m.len() > 1000)
                .unwrap_or(false)
            {
                let _ = std::fs::remove_dir_all(&work);
                return Ok(());
            }
            let _ = std::fs::remove_dir_all(&work);
            return Err("the browser took too long to take the picture".into());
        }
        Ok(Err(e)) => return Err(e.to_string()),
        Ok(Ok(o)) => (
            o.status.code(),
            format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stderr),
                String::from_utf8_lossy(&o.stdout)
            ),
        ),
    };
    if std::fs::metadata(tmp)
        .map(|m| m.len() > 1000)
        .unwrap_or(false)
    {
        let _ = std::fs::remove_dir_all(&work);
        return Ok(());
    }
    if std::fs::metadata(&stray)
        .map(|m| m.len() > 1000)
        .unwrap_or(false)
        && std::fs::rename(&stray, tmp)
            .or_else(|_| std::fs::copy(&stray, tmp).map(|_| ()))
            .is_ok()
    {
        let _ = std::fs::remove_dir_all(&work);
        return Ok(());
    }
    // Nothing written: say what is in the folders so the cause is visible.
    let seen = |d: &Path| {
        std::fs::read_dir(d)
            .map(|r| {
                r.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default()
    };
    let found = format!("work=[{}]", seen(&work));
    let _ = std::fs::remove_dir_all(&work);
    // Keep the lines that explain it (errors, FATAL), not the chatter.
    let mut lines: Vec<&str> = log
        .lines()
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            l.contains("error")
                || l.contains("fatal")
                || l.contains("fail")
                || l.contains("denied")
                || l.contains("cannot")
        })
        .collect();
    if lines.is_empty() {
        lines = log
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
    }
    let tail: String = lines
        .iter()
        .rev()
        .take(3)
        .rev()
        .cloned()
        .collect::<Vec<_>>()
        .join(" | ")
        .chars()
        .take(300)
        .collect();
    Err(format!(
        "exit {}{} {found}",
        code.map(|c| c.to_string()).unwrap_or("?".into()),
        if tail.is_empty() {
            String::new()
        } else {
            format!(": {tail}")
        }
    ))
}

/// Takes `url` (a site served on `host`, which is mapped to 127.0.0.1 so the hosts file does not matter) into `out`.
pub async fn capture(browser: &Path, url: &str, host: &str, out: &Path) -> Result<(), String> {
    let dir = out.parent().ok_or("bad screenshot path")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = out.with_extension("tmp.png");
    let mut why: Vec<String> = Vec::new();
    for variant in 0..3 {
        let profile = dir.join(format!(".profile-{}-{variant}", std::process::id()));
        let r = attempt(browser, url, host, &tmp, &profile, variant).await;
        let _ = std::fs::remove_dir_all(&profile);
        match r {
            Ok(()) => return std::fs::rename(&tmp, out).map_err(|e| e.to_string()),
            Err(e) => why.push(e),
        }
    }
    let _ = std::fs::remove_file(&tmp);
    let name = browser
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Err(rustamp_core::diag::diag(
        "The preview picture could not be taken",
        &format!("{name} ran but wrote no image ({})", why.join(" / ")),
        "update the browser, or set RUSTAMP_BROWSER to Chrome or Brave; if it keeps failing, send this message with the report",
    ))
}

/// Standard base64 (for a `data:` URL the UI can show directly).
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len() / 3 * 4 + 4);
    for ch in bytes.chunks(3) {
        let n = (ch[0] as u32) << 16
            | (*ch.get(1).unwrap_or(&0) as u32) << 8
            | *ch.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if ch.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        s.push(if ch.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_examples() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn file_names_cannot_escape_the_folder() {
        let p = file_for(Path::new("/x/shots"), "../../etc/passwd");
        assert_eq!(p.parent().unwrap(), Path::new("/x/shots"));
        assert_eq!(
            file_for(Path::new("/x"), "blog.local").file_name().unwrap(),
            "blog.local.png"
        );
    }
}
