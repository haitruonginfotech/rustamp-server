//! Other runtimes kept under `<root>/bin/<kind>`: MySQL, Nginx, Apache, Node.js, Python. Listing, discovery in Laragon/LocalWP
//! (read-only) and moving a build into RUSTAMP's folder. Downloading and running them comes in later milestones.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::phpman::{self, Job, Jobs, version_key, version_of};

pub struct Kind {
    pub id: &'static str,
    pub exe: &'static str,
    /// Folders under `<drive>:\laragon\bin\` to scan.
    pub laragon: &'static [&'static str],
    /// Folder-name prefix of LocalWP's `lightning-services\<prefix>-<version>`; empty when LocalWP does not ship this runtime.
    pub local_prefix: &'static str,
    /// Prefix of the folder names this kind downloads as (also how its download jobs are told apart).
    pub dl_prefix: &'static str,
    /// Laragon keeps MariaDB next to MySQL: only folders starting with `include` (when set) and not with `exclude` (when set) count.
    pub include: &'static str,
    pub exclude: &'static str,
}

pub const KINDS: [Kind; 6] = [
    Kind {
        id: "mysql",
        exe: "mysqld.exe",
        laragon: &["mysql"],
        local_prefix: "mysql-",
        dl_prefix: "mysql-",
        include: "",
        exclude: "mariadb",
    },
    Kind {
        id: "mariadb",
        exe: "mariadbd.exe",
        laragon: &["mariadb", "mysql"],
        local_prefix: "mariadb-",
        dl_prefix: "mariadb-",
        include: "mariadb",
        exclude: "",
    },
    Kind {
        id: "nginx",
        exe: "nginx.exe",
        laragon: &["nginx"],
        local_prefix: "nginx-",
        dl_prefix: "nginx-",
        include: "",
        exclude: "",
    },
    Kind {
        id: "apache",
        exe: "httpd.exe",
        laragon: &["apache"],
        local_prefix: "apache-",
        dl_prefix: "httpd-",
        include: "",
        exclude: "",
    },
    // LocalWP ships neither of these, so only Laragon is scanned.
    Kind {
        id: "nodejs",
        exe: "node.exe",
        laragon: &["nodejs"],
        local_prefix: "",
        dl_prefix: "node-",
        include: "",
        exclude: "",
    },
    Kind {
        id: "python",
        exe: "python.exe",
        laragon: &["python"],
        local_prefix: "",
        dl_prefix: "python-",
        include: "",
        exclude: "",
    },
];

impl Kind {
    /// `mysqld.exe` on Windows, `mysqld` elsewhere (lets the same code run in Linux tests).
    pub fn exe_name(&self) -> String {
        if cfg!(windows) {
            self.exe.to_string()
        } else {
            self.exe.trim_end_matches(".exe").to_string()
        }
    }
}

pub fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.id == id)
}

#[derive(Debug, Serialize, Clone)]
pub struct Item {
    pub id: String,
    /// The build's folder.
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub version: String,
    /// The build used when a site does not name one: the configured default, else the newest.
    pub is_default: bool,
}

#[derive(Debug, Serialize, Clone)]
pub struct External {
    pub build: PathBuf,
    pub exe: PathBuf,
    pub version: String,
    pub origin: &'static str,
}

/// Where the executable sits inside a build folder (Laragon: root or `bin`; LocalWP: `bin\win64\bin`...).
pub fn find_exe(build: &Path, exe: &str) -> Option<PathBuf> {
    [
        "",
        "bin",
        "bin/win64",
        "bin/win64/bin",
        "bin/win32",
        "bin/win32/bin",
    ]
    .iter()
    .map(|s| build.join(s).join(exe))
    .find(|p| p.is_file())
}

fn subdirs(p: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(p)
        .map(|r| {
            r.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default()
}

pub fn installed(bin_dir: &Path, k: &Kind, default: Option<&str>) -> Vec<Item> {
    let mut out: Vec<Item> = subdirs(bin_dir)
        .into_iter()
        .filter_map(|p| {
            let id = p.file_name()?.to_str()?.to_string();
            if id.starts_with('.') || id.ends_with(".installing") {
                return None;
            }
            let exe = find_exe(&p, &k.exe_name())?;
            Some(Item {
                version: version_of(&id),
                id,
                dir: p,
                exe,
                is_default: false,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        version_key(&b.version)
            .cmp(&version_key(&a.version))
            .then(a.id.cmp(&b.id))
    });
    let pick = default
        .and_then(|d| out.iter().position(|i| i.id == d))
        .unwrap_or(0);
    if let Some(i) = out.get_mut(pick) {
        i.is_default = true;
    }
    out
}

/// Builds of `k` that Laragon or LocalWP keep. Only lists; never modifies.
pub fn discover(k: &Kind) -> Vec<External> {
    let mut roots: Vec<(PathBuf, &'static str, Option<&'static str>)> = vec![];
    for d in ["C", "D", "E"] {
        for l in k.laragon {
            roots.push((
                PathBuf::from(format!("{d}:\\laragon\\bin\\{l}")),
                "Laragon",
                None,
            ));
        }
    }
    if let (Some(a), false) = (std::env::var_os("APPDATA"), k.local_prefix.is_empty()) {
        roots.push((
            PathBuf::from(a).join("Local").join("lightning-services"),
            "LocalWP",
            Some(k.local_prefix),
        ));
    }
    let mut out = vec![];
    for (root, origin, prefix) in roots {
        for p in subdirs(&root) {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if prefix.is_some_and(|pre| !name.starts_with(pre)) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            if (!k.include.is_empty() && !lower.starts_with(k.include))
                || (!k.exclude.is_empty() && lower.starts_with(k.exclude))
            {
                continue;
            }
            if let Some(exe) = find_exe(&p, &k.exe_name()) {
                out.push(External {
                    version: version_of(name),
                    build: p,
                    exe,
                    origin,
                });
            }
        }
    }
    out
}

// ---------------------------------------------------------------- downloads from the official sources

/// How a download is verified. Whatever the publisher offers is used; nginx.org offers nothing machine-checkable.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Check {
    #[default]
    None,
    Sha256(String),
    Md5(String),
    /// A `SHASUMS256.txt`-style file listing `<hex>  <name>` lines.
    Sums {
        url: String,
        name: String,
    },
    /// A NuGet package: the SHA-512 is in the package's catalog entry, reached through the registration URL.
    Nuget {
        registration: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Algo {
    Sha256,
    Sha512,
    Md5,
}

/// One downloadable build.
#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    /// e.g. "Mainline", "Stable", "Legacy", "LTS Jod", "Current", "8.4 LTS".
    pub channel: String,
    /// Install folder name.
    pub id: String,
    pub url: String,
    /// Human readable size when the publisher says (e.g. "268.3M"); empty otherwise.
    pub size: String,
    #[serde(skip)]
    pub check: Check,
}

impl Release {
    pub fn verifiable(&self) -> bool {
        self.check != Check::None
    }
}

/// Which kinds can be downloaded from their publisher today (Apache has no official Windows build).
pub fn can_download(k: &Kind) -> bool {
    matches!(k.id, "nginx" | "nodejs" | "python" | "mysql" | "mariadb")
}

/// nginx.org/en/download.html: the Windows zip of the Mainline and Stable versions and a few Legacy ones.
pub fn parse_nginx(html: &str) -> Vec<Release> {
    let mut out: Vec<Release> = vec![];
    let mut legacy = 0;
    for part in html.split("<h4>").skip(1) {
        let head = part.split("</h4>").next().unwrap_or("");
        let channel = if head.starts_with("Mainline") {
            "Mainline"
        } else if head.starts_with("Stable") {
            "Stable"
        } else if head.starts_with("Legacy") {
            "Legacy"
        } else {
            continue;
        };
        let mut rest = part;
        while let Some(i) = rest.find("/download/nginx-") {
            rest = &rest[i + "/download/nginx-".len()..];
            let Some(end) = rest.find(".zip\"") else {
                break;
            };
            let v = &rest[..end];
            if !v.chars().all(|c| c.is_ascii_digit() || c == '.')
                || v.matches('.').count() < 2
                || v.starts_with('.')
            {
                continue;
            }
            if channel == "Legacy" {
                if legacy >= 3 {
                    break;
                }
                legacy += 1;
            }
            if out.iter().any(|r| r.version == v) {
                continue;
            }
            out.push(Release {
                version: v.to_string(),
                channel: channel.into(),
                id: format!("nginx-{v}"),
                url: format!("https://nginx.org/download/nginx-{v}.zip"),
                size: String::new(),
                check: Check::None,
            });
            if channel != "Legacy" {
                break; // one build per Mainline / Stable section
            }
        }
    }
    out
}

/// nodejs.org/dist/index.json: the newest build of each LTS line (4 of them), plus the newest overall when it is not LTS yet.
pub fn parse_node(json: &str) -> Result<Vec<Release>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("bad Node.js list: {e}"))?;
    let arr = v.as_array().ok_or("bad Node.js list")?;
    let mut seen_major: Vec<u32> = vec![];
    let mut out: Vec<Release> = vec![];
    for e in arr {
        let Some(ver) = e["version"].as_str().and_then(|s| s.strip_prefix('v')) else {
            continue;
        };
        let plain = ver.split('.').count() == 3
            && ver
                .split('.')
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        let has_zip = e["files"]
            .as_array()
            .is_some_and(|f| f.iter().any(|x| x == "win-x64-zip"));
        if !plain || !has_zip {
            continue;
        }
        let major: u32 = ver
            .split('.')
            .next()
            .and_then(|m| m.parse().ok())
            .unwrap_or(0);
        if seen_major.contains(&major) {
            continue;
        }
        let lts = e["lts"].as_str();
        let newest = seen_major.is_empty();
        if lts.is_none() && !newest {
            continue; // an old odd-numbered line
        }
        if lts.is_some() && out.iter().filter(|r| r.channel.starts_with("LTS")).count() >= 4 {
            continue;
        }
        seen_major.push(major);
        let id = format!("node-v{ver}-win-x64");
        out.push(Release {
            version: ver.to_string(),
            channel: lts
                .map(|n| format!("LTS {n}"))
                .unwrap_or_else(|| "Current".into()),
            url: format!("https://nodejs.org/dist/v{ver}/{id}.zip"),
            size: String::new(),
            check: Check::Sums {
                url: format!("https://nodejs.org/dist/v{ver}/SHASUMS256.txt"),
                name: format!("{id}.zip"),
            },
            id,
        });
    }
    out.sort_by_key(|a| std::cmp::Reverse(version_key(&a.version)));
    Ok(out)
}

/// The series offered on dev.mysql.com (`value="8.4"` ... `8.4.13.1 LTS`): LTS lines plus 8.0, which many apps still expect.
pub fn parse_mysql_series(html: &str) -> Vec<String> {
    let mut out = vec![];
    let head = html.split("Select Operating System").next().unwrap_or(html);
    let mut rest = head;
    while let Some(i) = rest.find("<option value=\"") {
        rest = &rest[i + "<option value=\"".len()..];
        let Some(q) = rest.find('"') else { break };
        let series = &rest[..q];
        let label = rest[q..].split("</option>").next().unwrap_or("");
        if series.split('.').count() == 2
            && series.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && (label.contains("LTS") || series == "8.0")
        {
            out.push(series.to_string());
        }
    }
    out
}

/// One series page of dev.mysql.com/downloads/mysql: the Windows x64 ZIP row (not the debug-symbols one) and its MD5.
pub fn parse_mysql_page(html: &str, series: &str) -> Option<Release> {
    let flat: String = html.split_whitespace().collect::<Vec<_>>().join(" ");
    let row = flat.find("ZIP Archive</b></td>")?;
    let after = &flat[row..];
    let ver = after
        .split("<td class=\"col3\">")
        .nth(1)?
        .split('<')
        .next()?
        .trim()
        .to_string();
    let size = after
        .split("<td class=\"col4\">")
        .nth(1)?
        .split('<')
        .next()?
        .trim()
        .to_string();
    if ver.is_empty() || !ver.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let file = format!("mysql-{ver}-winx64.zip");
    let md5 = after
        .split(&format!("({file})"))
        .nth(1)?
        .split("class=\"md5\">")
        .nth(1)?
        .split('<')
        .next()?
        .trim()
        .to_ascii_lowercase();
    if md5.len() != 32 {
        return None;
    }
    let lts = flat.contains(&format!("{ver} LTS"));
    Some(Release {
        channel: if lts {
            format!("{series} LTS")
        } else {
            series.to_string()
        },
        id: format!("mysql-{ver}-winx64"),
        url: format!("https://cdn.mysql.com/Downloads/MySQL-{series}/{file}"),
        version: ver,
        size,
        check: Check::Md5(md5),
    })
}

/// downloads.mariadb.org REST API: the newest Windows zip of each Long Term Support series (4 of them), with its SHA-256.
pub fn parse_mariadb_series(json: &str) -> Result<Vec<String>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("bad MariaDB list: {e}"))?;
    let arr = v["major_releases"].as_array().ok_or("bad MariaDB list")?;
    let mut out: Vec<String> = arr
        .iter()
        .filter(|r| {
            r["release_status"] == "Stable" && r["release_support_type"] == "Long Term Support"
        })
        .filter_map(|r| r["release_id"].as_str().map(String::from))
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(version_key(a)));
    out.truncate(4);
    Ok(out)
}

pub fn parse_mariadb_release(json: &str, series: &str) -> Option<Release> {
    let v: Value = serde_json::from_str(json).ok()?;
    let rels = v["releases"].as_object()?;
    let mut best: Option<(Vec<u32>, String, String, String)> = None;
    for (ver, r) in rels {
        let want = format!("mariadb-{ver}-winx64.zip");
        let Some(f) = r["files"]
            .as_array()
            .and_then(|a| a.iter().find(|f| f["file_name"] == want.as_str()))
        else {
            continue;
        };
        let (Some(sha), Some(url)) = (
            f["checksum"]["sha256sum"].as_str(),
            f["file_download_url"].as_str(),
        ) else {
            continue;
        };
        let key = version_key(ver);
        if best.as_ref().is_none_or(|b| key > b.0) {
            best = Some((
                key,
                ver.clone(),
                sha.to_ascii_lowercase(),
                url.replacen("http://", "https://", 1),
            ));
        }
    }
    let (_, ver, sha, url) = best?;
    Some(Release {
        id: format!("mariadb-{ver}-winx64"),
        channel: format!("{series} LTS"),
        version: ver,
        url,
        size: String::new(),
        check: Check::Sha256(sha),
    })
}

/// The newest patch of each of the 4 newest Python 3.x lines, from the NuGet `python` package (published by the Python Software Foundation).
/// Unlike the embeddable zip it holds a full CPython with pip and venv, which is what a dev server needs.
pub fn parse_python(json: &str) -> Result<Vec<Release>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("bad Python list: {e}"))?;
    let all = v["versions"].as_array().ok_or("bad Python list")?;
    let mut best: std::collections::BTreeMap<u32, Vec<u32>> = Default::default();
    for x in all.iter().filter_map(Value::as_str) {
        let parts: Vec<&str> = x.split('.').collect();
        if parts.len() != 3
            || !parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            || parts[0] != "3"
        {
            continue; // pre-releases ("3.14.0-rc1") and the old 4-part builds are skipped
        }
        let k = version_key(x);
        let e = best.entry(k[1]).or_default();
        if k > *e {
            *e = k;
        }
    }
    let mut out: Vec<Release> = best
        .into_iter()
        .rev()
        .take(4)
        .map(|(minor, k)| {
            let ver = k.iter().map(u32::to_string).collect::<Vec<_>>().join(".");
            Release {
                id: format!("python-{ver}"),
                channel: format!("3.{minor}"),
                url: format!(
                    "https://api.nuget.org/v3-flatcontainer/python/{ver}/python.{ver}.nupkg"
                ),
                size: String::new(),
                check: Check::Nuget {
                    registration: format!(
                        "https://api.nuget.org/v3/registration5-semver1/python/{ver}.json"
                    ),
                },
                version: ver,
            }
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(version_key(&a.version)));
    Ok(out)
}

async fn get_text(url: &str) -> Result<String, String> {
    let out = phpman::curl()
        .args(["-fsSL", "--max-time", "60", url])
        .output()
        .await
        .map_err(|e| format!("cannot run curl ({e}). Windows 10+ ships curl.exe."))?;
    if !out.status.success() {
        return Err(format!(
            "cannot reach {url}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub async fn fetch_releases(k: &Kind) -> Result<Vec<Release>, String> {
    let list = match k.id {
        "nginx" => parse_nginx(&get_text("https://nginx.org/en/download.html").await?),
        "nodejs" => parse_node(&get_text("https://nodejs.org/dist/index.json").await?)?,
        "python" => parse_python(
            &get_text("https://api.nuget.org/v3-flatcontainer/python/index.json").await?,
        )?,
        "mysql" => {
            let first = get_text("https://dev.mysql.com/downloads/mysql/?os=3").await?;
            let mut out = vec![];
            for series in parse_mysql_series(&first) {
                let html = get_text(&format!(
                    "https://dev.mysql.com/downloads/mysql/?version={series}&os=3"
                ))
                .await?;
                if let Some(r) = parse_mysql_page(&html, &series) {
                    out.push(r);
                }
            }
            out
        }
        "mariadb" => {
            let mut out = vec![];
            for series in parse_mariadb_series(
                &get_text("https://downloads.mariadb.org/rest-api/mariadb/").await?,
            )? {
                let body = get_text(&format!(
                    "https://downloads.mariadb.org/rest-api/mariadb/{series}/"
                ))
                .await?;
                if let Some(r) = parse_mariadb_release(&body, &series) {
                    out.push(r);
                }
            }
            out
        }
        _ => return Err("downloads for this runtime are not available yet".into()),
    };
    if list.is_empty() {
        Err("the publisher's list was empty or its layout changed".into())
    } else {
        Ok(list)
    }
}

/// The hash for `name` out of a `SHASUMS256.txt` body (`<hex>  <file>` per line).
pub fn sha_from_sums(body: &str, name: &str) -> Option<String> {
    body.lines().find_map(|l| {
        let mut p = l.split_whitespace();
        let (h, f) = (p.next()?, p.next()?);
        (f.trim_start_matches('*') == name && h.len() == 64).then(|| h.to_ascii_lowercase())
    })
}

/// Standard base64 to lowercase hex (NuGet publishes its SHA-512 as base64).
pub fn b64_to_hex(s: &str) -> Option<String> {
    let mut bytes = vec![];
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.trim().bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

async fn expected_hash(check: &Check) -> Result<Option<(Algo, String)>, String> {
    Ok(match check {
        Check::None => None,
        Check::Sha256(h) => Some((Algo::Sha256, h.clone())),
        Check::Md5(h) => Some((Algo::Md5, h.clone())),
        Check::Sums { url, name } => Some((
            Algo::Sha256,
            sha_from_sums(&get_text(url).await?, name)
                .ok_or("the publisher's checksum list has no entry for this file")?,
        )),
        Check::Nuget { registration } => {
            let reg: Value =
                serde_json::from_str(&get_text(registration).await?).map_err(|e| e.to_string())?;
            let entry = reg["catalogEntry"]
                .as_str()
                .ok_or("NuGet has no catalog entry for this package")?;
            let cat: Value =
                serde_json::from_str(&get_text(entry).await?).map_err(|e| e.to_string())?;
            if cat["packageHashAlgorithm"] != "SHA512" {
                return Err("NuGet reports an unexpected hash type".into());
            }
            Some((
                Algo::Sha512,
                b64_to_hex(
                    cat["packageHash"]
                        .as_str()
                        .ok_or("NuGet has no package hash")?,
                )
                .ok_or("bad NuGet hash")?,
            ))
        }
    })
}

fn hash_file(p: &Path, algo: Algo) -> std::io::Result<String> {
    use sha2::Digest;
    use std::io::Read;
    fn run<D: Digest>(p: &Path) -> std::io::Result<String> {
        let mut f = std::fs::File::open(p)?;
        let mut h = D::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }
    match algo {
        Algo::Sha256 => run::<sha2::Sha256>(p),
        Algo::Sha512 => run::<sha2::Sha512>(p),
        Algo::Md5 => run::<md5::Md5>(p),
    }
}

/// Download one release into `bin_dir/<id>`, with progress in `jobs[id]`. A second call for the same id while it runs is ignored.
pub async fn install(jobs: std::sync::Arc<Jobs>, bin_dir: PathBuf, k: &'static Kind, rel: Release) {
    {
        let mut g = jobs.lock().unwrap();
        if matches!(g.get(&rel.id), Some(j) if !matches!(j.state, "done" | "error")) {
            return;
        }
        g.insert(
            rel.id.clone(),
            Job {
                id: rel.id.clone(),
                version: rel.version.clone(),
                state: "downloading",
                received: 0,
                total: 0,
                error: None,
            },
        );
    }
    match install_inner(&jobs, &bin_dir, k, &rel).await {
        Ok(()) => phpman::set(&jobs, &rel.id, |j| j.state = "done"),
        Err(e) => phpman::set(&jobs, &rel.id, |j| {
            j.state = "error";
            j.error = Some(e);
        }),
    }
}

async fn install_inner(jobs: &Jobs, bin_dir: &Path, k: &Kind, rel: &Release) -> Result<(), String> {
    if !phpman::valid_id(&rel.id) {
        return Err("bad folder name".into());
    }
    let final_dir = bin_dir.join(&rel.id);
    if final_dir.exists() {
        return Err(format!("{} already exists", final_dir.display()));
    }
    // The checksum comes from the publisher, fetched before the download so a failure costs nothing.
    let want = expected_hash(&rel.check).await?;
    let tmp = bin_dir.parent().unwrap_or(bin_dir).join(".downloads");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(bin_dir).map_err(|e| e.to_string())?;
    let part = tmp.join(format!("{}.zip.part", rel.id));
    let _ = std::fs::remove_file(&part);

    let mut child = phpman::curl()
        .args(["-fL", "--retry", "2", "--connect-timeout", "15", "-o"])
        .arg(&part)
        .arg(&rel.url)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    let status = loop {
        tokio::select! {
            st = child.wait() => break st.map_err(|e| e.to_string())?,
            _ = tokio::time::sleep(Duration::from_millis(300)) => {
                let n = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                phpman::set(jobs, &rel.id, |j| { j.received = n; j.total = n; });
            }
        }
    };
    if !status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("download failed from {}", rel.url));
    }

    if let Some((algo, want)) = want {
        phpman::set(jobs, &rel.id, |j| j.state = "verifying");
        let p2 = part.clone();
        let got = tokio::task::spawn_blocking(move || hash_file(&p2, algo))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        if got != want {
            let _ = std::fs::remove_file(&part);
            return Err(format!(
                "checksum mismatch (expected {want}, got {got}); file discarded"
            ));
        }
    }

    phpman::set(jobs, &rel.id, |j| j.state = "extracting");
    let staging = bin_dir.join(format!("{}.installing", rel.id));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let res = async {
        phpman::extract(&part, &staging).await?;
        // The archives hold one top-level folder (`nginx-1.30.8`, `mysql-8.4.13.1-winx64`, NuGet's `tools`); fall back to the root itself.
        let top = subdirs(&staging)
            .into_iter()
            .find(|d| find_exe(d, &k.exe_name()).is_some());
        let src = match top {
            Some(d) => d,
            None if find_exe(&staging, &k.exe_name()).is_some() => staging.clone(),
            None => return Err(format!("archive does not contain {}", k.exe_name())),
        };
        std::fs::rename(&src, &final_dir).map_err(|e| e.to_string())
    }
    .await;
    let _ = std::fs::remove_dir_all(&staging);
    res?;
    let _ = std::fs::remove_file(&part);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_official_lists() {
        let html = r#"<h4>Mainline version</h4><table><tr><td><a href="/download/nginx-1.31.10.tar.gz">x</a></td><td><a href="/download/nginx-1.31.10.zip">w</a> <a href="/download/nginx-1.31.10.zip.asc">pgp</a></td></tr></table>
<h4>Stable version</h4><table><tr><td><a href="/download/nginx-1.30.8.zip">w</a></td></tr></table>
<h4>Legacy versions</h4><table><tr><td><a href="/download/nginx-1.28.3.zip">w</a></td></tr></table><table><tr><td><a href="/download/nginx-1.26.3.zip">w</a></td></tr></table>
<table><tr><td><a href="/download/nginx-1.24.0.zip">w</a></td></tr></table><table><tr><td><a href="/download/nginx-1.22.1.zip">w</a></td></tr></table><h4>Source Code</h4>"#;
        let n = parse_nginx(html);
        let got: Vec<_> = n
            .iter()
            .map(|r| (r.version.as_str(), r.channel.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("1.31.10", "Mainline"),
                ("1.30.8", "Stable"),
                ("1.28.3", "Legacy"),
                ("1.26.3", "Legacy"),
                ("1.24.0", "Legacy")
            ]
        );
        assert_eq!(n[0].url, "https://nginx.org/download/nginx-1.31.10.zip");
        assert!(!n[0].verifiable());

        let js = r#"[{"version":"v27.0.0-alpha.1","lts":false,"files":["win-x64-zip"]},
{"version":"v26.14.0","lts":"Lithium","files":["win-x64-zip"]},{"version":"v26.13.0","lts":"Lithium","files":["win-x64-zip"]},
{"version":"v25.9.0","lts":false,"files":["win-x64-zip"]},{"version":"v24.23.0","lts":"Krypton","files":["win-x64-zip"]},
{"version":"v22.23.5","lts":"Jod","files":["win-x64-7z"]},{"version":"v22.23.4","lts":"Jod","files":["win-x64-zip"]}]"#;
        let l = parse_node(js).unwrap();
        let got: Vec<_> = l
            .iter()
            .map(|r| (r.version.as_str(), r.channel.as_str()))
            .collect();
        // alpha skipped; v26 is the newest and LTS; v25 is an old non-LTS line; v22 falls back to the build that has a zip.
        assert_eq!(
            got,
            [
                ("26.14.0", "LTS Lithium"),
                ("24.23.0", "LTS Krypton"),
                ("22.23.4", "LTS Jod")
            ]
        );
        assert_eq!(l[0].id, "node-v26.14.0-win-x64");
        assert_eq!(
            l[0].check,
            Check::Sums {
                url: "https://nodejs.org/dist/v26.14.0/SHASUMS256.txt".into(),
                name: "node-v26.14.0-win-x64.zip".into()
            }
        );
        let sums = format!(
            "{}  node-v26.14.0-win-x64.zip\n{}  other.zip\n",
            "a".repeat(64),
            "b".repeat(64)
        );
        assert_eq!(
            sha_from_sums(&sums, "node-v26.14.0-win-x64.zip"),
            Some("a".repeat(64))
        );
        assert_eq!(sha_from_sums(&sums, "missing.zip"), None);
    }

    #[test]
    fn parse_database_and_python_lists() {
        let first = r#"<select><option value="26.10"  selected="selected">26.10.0.1</option><option value="9.7">9.7.4.1 LTS</option>
<option value="8.4">8.4.13.1 LTS</option><option value="8.0">8.0.46</option></select><option value="0">Select Operating System&hellip;</option><option value="3.1">x</option>"#;
        assert_eq!(parse_mysql_series(first), ["9.7", "8.4", "8.0"]);
        let page = r#"<tr><td class="col1"><b>Windows (x86, 64-bit), MSI Installer</b></td><td class="col3">8.4.13.1</td></tr>
<tr > <td class="col1"><b>Windows (x86, 64-bit), ZIP Archive</b></td>
   <td class="col3">8.4.13.1</td> <td class="col4">268.3M</td> <td class="col5"><a href="/downloads/file/?id=1">Download</a></td></tr>
<tr > <td class="sub-text">(mysql-8.4.13.1-winx64.zip)</td> <td class="sub-text"> MD5: <code class="md5">D05E97A33B1BB0F49D88F09447BC3F9C</code> | sig</td></tr>
<tr class="alt"> <td class="col1"><b>Windows (x86, 64-bit), ZIP Archive<br/>Debug Binaries</b></td><td class="col3">8.4.13.1</td>"#;
        let r = parse_mysql_page(&format!("{page} 8.4.13.1 LTS"), "8.4").unwrap();
        assert_eq!(
            (
                r.version.as_str(),
                r.id.as_str(),
                r.size.as_str(),
                r.channel.as_str()
            ),
            ("8.4.13.1", "mysql-8.4.13.1-winx64", "268.3M", "8.4 LTS")
        );
        assert_eq!(
            r.url,
            "https://cdn.mysql.com/Downloads/MySQL-8.4/mysql-8.4.13.1-winx64.zip"
        );
        assert_eq!(
            r.check,
            Check::Md5("d05e97a33b1bb0f49d88f09447bc3f9c".into())
        );
        assert!(parse_mysql_page("<html>nothing</html>", "8.4").is_none());

        let top = r#"{"major_releases":[{"release_id":"13.2","release_status":"RC","release_support_type":"Rolling"},{"release_id":"12.3","release_status":"Stable","release_support_type":"Long Term Support"},{"release_id":"11.8","release_status":"Stable","release_support_type":"Long Term Support"},{"release_id":"10.11","release_status":"Stable","release_support_type":"Long Term Support"}]}"#;
        assert_eq!(
            parse_mariadb_series(top).unwrap(),
            ["12.3", "11.8", "10.11"]
        );
        let rel = r#"{"releases":{"11.8.9":{"files":[{"file_name":"mariadb-11.8.9-winx64.zip","checksum":{"sha256sum":"AA"},"file_download_url":"http://downloads.mariadb.org/x/9.zip"}]},
"11.8.10":{"files":[{"file_name":"mariadb-11.8.10-winx64-debugsymbols.zip","checksum":{"sha256sum":"CC"},"file_download_url":"http://d/dbg.zip"},{"file_name":"mariadb-11.8.10-winx64.zip","checksum":{"sha256sum":"BB"},"file_download_url":"http://downloads.mariadb.org/x/10.zip"}]}}}"#;
        let m = parse_mariadb_release(rel, "11.8").unwrap();
        assert_eq!(
            (m.version.as_str(), m.id.as_str(), m.url.as_str()),
            (
                "11.8.10",
                "mariadb-11.8.10-winx64",
                "https://downloads.mariadb.org/x/10.zip"
            )
        );
        assert_eq!(m.check, Check::Sha256("bb".into()));

        let py = r#"{"versions":["3.12.9","3.13.0-rc1","3.13.0","3.13.1","3.14.10","3.14.9","3.15.0-b1","3.5.2.1","3.11.9","3.10.5","3.9.1"]}"#;
        let p = parse_python(py).unwrap();
        let got: Vec<_> = p.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(got, ["3.14.10", "3.13.1", "3.12.9", "3.11.9"]);
        assert_eq!(p[0].id, "python-3.14.10");
        assert_eq!(
            p[0].url,
            "https://api.nuget.org/v3-flatcontainer/python/3.14.10/python.3.14.10.nupkg"
        );
        assert_eq!(b64_to_hex("AQID/w=="), Some("010203ff".into()));
        assert_eq!(b64_to_hex("A$"), None);
    }

    #[test]
    fn mariadb_and_mysql_do_not_mix() {
        let root = std::env::temp_dir().join(format!("rustamp-mix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("laragon").join("bin").join("mysql");
        for (d, exe) in [
            ("mysql-8.0.30-winx64", "mysqld.exe"),
            ("mariadb-10.11.2-winx64", "mariadbd.exe"),
        ] {
            std::fs::create_dir_all(bin.join(d).join("bin")).unwrap();
            std::fs::write(bin.join(d).join("bin").join(exe), "").unwrap();
            // MariaDB also ships a mysqld.exe; MySQL must still not claim that folder.
            std::fs::write(bin.join(d).join("bin").join("mysqld.exe"), "").unwrap();
        }
        let (my, ma) = (kind("mysql").unwrap(), kind("mariadb").unwrap());
        let names = |k: &Kind| -> Vec<String> {
            subdirs(&bin)
                .iter()
                .filter(|p| {
                    let n = p
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    find_exe(p, k.exe).is_some()
                        && (k.include.is_empty() || n.starts_with(k.include))
                        && (k.exclude.is_empty() || !n.starts_with(k.exclude))
                })
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names(my), ["mysql-8.0.30-winx64"]);
        assert_eq!(names(ma), ["mariadb-10.11.2-winx64"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_layouts() {
        let root = std::env::temp_dir().join(format!("rustamp-stack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let k = kind("mysql").unwrap();
        let a = root.join("mysql-8.4.3-winx64").join("bin");
        let b = root
            .join("mysql-8.0.1")
            .join("bin")
            .join("win64")
            .join("bin");
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join(k.exe_name()), "").unwrap();
        }
        std::fs::create_dir_all(root.join("junk")).unwrap();
        let l = installed(&root, k, None);
        assert_eq!(
            l.iter().map(|i| i.version.as_str()).collect::<Vec<_>>(),
            ["8.4.3", "8.0.1"]
        );
        // No configured default: the newest is marked. A configured one wins; an unknown one falls back to the newest.
        assert_eq!(
            l.iter().map(|i| i.is_default).collect::<Vec<_>>(),
            [true, false]
        );
        let picked = installed(&root, k, Some("mysql-8.0.1"));
        assert_eq!(
            picked.iter().map(|i| i.is_default).collect::<Vec<_>>(),
            [false, true]
        );
        assert!(installed(&root, k, Some("gone"))[0].is_default);
        assert!(
            kind("redis").is_none()
                && kind("nginx").unwrap().exe == "nginx.exe"
                && cfg!(windows) == kind("nginx").unwrap().exe_name().ends_with(".exe")
        );
        let n = root.join("node-v22.11.0-win-x64");
        std::fs::create_dir_all(&n).unwrap();
        std::fs::write(n.join(kind("nodejs").unwrap().exe_name()), "").unwrap();
        assert_eq!(
            installed(&root, kind("nodejs").unwrap(), None)[0].version,
            "22.11.0"
        );
        assert!(
            can_download(kind("nginx").unwrap())
                && can_download(kind("python").unwrap())
                && !can_download(kind("apache").unwrap())
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
