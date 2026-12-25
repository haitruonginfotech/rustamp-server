//! Web database tools found in `<root>/apps`: phpMyAdmin, Adminer, AdminNeo or any PHP app dropped in a folder.
//! Each folder becomes `http(s)://localhost[:port]/<folder>/`. Nothing here modifies a tool except giving a
//! phpMyAdmin folder that has no config.inc.php one that signs in to RUSTAMP's database server.

use std::path::{Path, PathBuf};

use crate::pmaman;

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    /// Folder name, also the URL prefix (`/name`).
    pub name: String,
    /// Folder that holds the entry file (the folder itself, or its single sub-folder).
    pub root: PathBuf,
    /// File PHP starts with: index.php, adminer.php, adminneo.php…
    pub entry: String,
    /// phpmyadmin | adminer | adminneo | app
    pub kind: &'static str,
}

fn url_safe(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 40
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !n.starts_with('.')
}

fn php_files(d: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(d) else {
        return vec![];
    };
    let mut v: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_ascii_lowercase().ends_with(".php"))
        .collect();
    v.sort();
    v
}

/// The file to start from in `d`: index.php, else a single-file tool (adminer*.php / adminneo*.php), else the only .php file.
fn entry_in(d: &Path) -> Option<String> {
    let files = php_files(d);
    if let Some(f) = files.iter().find(|f| f.eq_ignore_ascii_case("index.php")) {
        return Some(f.clone());
    }
    let single: Vec<&String> = files
        .iter()
        .filter(|f| {
            let l = f.to_ascii_lowercase();
            (l.starts_with("adminer") || l.starts_with("adminneo"))
                && !l.contains("config")
                && !l.contains("plugin")
        })
        .collect();
    if single.len() == 1 {
        return Some(single[0].clone());
    }
    let own: Vec<&String> = files
        .iter()
        .filter(|f| *f != WRAPPER && !f.to_ascii_lowercase().contains("config"))
        .collect();
    (own.len() == 1).then(|| own[0].clone())
}

/// Generated next to Adminer / AdminNeo: signs in with RUSTAMP's account, then hands over to the real file.
pub const WRAPPER: &str = "rustamp-login.php";

fn kind_of(dir: &Path, entry: &str) -> &'static str {
    let l = entry.to_ascii_lowercase();
    if dir.join("libraries").is_dir()
        && (dir.join("config.sample.inc.php").is_file()
            || dir.join("config.inc.php").is_file()
            || dir.join("setup").is_dir())
    {
        "phpmyadmin"
    } else if l.starts_with("adminneo") || dir.join("adminneo").is_dir() {
        "adminneo"
    } else if l.starts_with("adminer") || dir.join("adminer").is_dir() {
        "adminer"
    } else {
        // renamed single files (index.php, db.php…): look at the header
        match sniff(&dir.join(entry)) {
            Some(k) => k,
            None => "app",
        }
    }
}

fn head(p: &Path, n: usize) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; n];
    let Ok(mut f) = std::fs::File::open(p) else {
        return String::new();
    };
    let k = f.read(&mut buf).unwrap_or(0);
    String::from_utf8_lossy(&buf[..k]).into_owned()
}

fn sniff(p: &Path) -> Option<&'static str> {
    let h = head(p, 1500);
    if h.contains("AdminNeo") {
        Some("adminneo")
    } else if h.contains("Adminer - Compact database management")
        || h.contains("Adminer") && h.contains("adminer.org")
    {
        Some("adminer")
    } else {
        None
    }
}

fn locate(folder: &Path) -> Option<(PathBuf, String)> {
    if let Some(e) = entry_in(folder) {
        return Some((folder.to_path_buf(), e));
    }
    // an archive unpacked with its own top folder: apps/phpmyadmin/phpMyAdmin-5.2.3-all-languages/index.php
    let subs: Vec<PathBuf> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && !p
                    .file_name()
                    .map(|n| n.to_string_lossy().starts_with('.'))
                    .unwrap_or(true)
        })
        .collect();
    let with_entry: Vec<(PathBuf, String)> = subs
        .into_iter()
        .filter_map(|p| entry_in(&p).map(|e| (p, e)))
        .collect();
    (with_entry.len() == 1).then(|| with_entry.into_iter().next().unwrap())
}

pub fn scan(root: &Path) -> Vec<Tool> {
    let Ok(rd) = std::fs::read_dir(root.join("apps")) else {
        return vec![];
    };
    let mut v: Vec<Tool> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if !url_safe(&name) {
                return None;
            }
            let (dir, entry) = locate(&e.path())?;
            let kind = kind_of(&dir, &entry);
            Some(Tool {
                name,
                root: dir,
                entry,
                kind,
            })
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

/// Makes a tool sign in to RUSTAMP's database server with the saved account: phpMyAdmin gets its config.inc.php,
/// AdminNeo its adminneo-config.php, and Adminer / AdminNeo a small `rustamp-login.php` in front of the real file.
/// Files you wrote yourself (no RUSTAMP marker) are never overwritten.
pub fn prepare(t: &Tool, db_port: u16, user: &str, pass: &str) {
    match t.kind {
        "phpmyadmin" => pmaman::ensure_config(&t.root, db_port, user, pass),
        "adminer" => {
            write_ours(
                &t.root.join(WRAPPER),
                &adminer_wrapper(&t.entry, db_port, user, pass),
            );
        }
        "adminneo" => {
            let cfg = t.root.join("adminneo-config.php");
            let mine = match std::fs::read_to_string(&cfg) {
                Ok(x) => x.contains(MARK),
                Err(_) => true,
            };
            if mine {
                write_ours(&cfg, &neo_config(db_port, user, pass));
                write_ours(&t.root.join(WRAPPER), &neo_wrapper(&t.entry));
            }
        }
        _ => {}
    }
}

const MARK: &str = "// Written by RUSTAMP Server.";

fn write_ours(f: &Path, text: &str) {
    match std::fs::read_to_string(f) {
        Ok(old) if old == text => {}
        Ok(old) if !old.contains(MARK) => {}
        _ => {
            let _ = std::fs::write(f, text);
        }
    }
}

fn q(s: &str) -> String {
    crate::wpman::php_str(s)
}

fn adminer_wrapper(entry: &str, port: u16, user: &str, pass: &str) -> String {
    format!(
        "<?php\n{MARK} Opens Adminer already signed in. ?rustamp-login=1 starts the sign-in, anything else is plain Adminer.\n\
namespace {{\n\
    function adminer_object() {{\n\
        $base = class_exists('Adminer\\Adminer', false) ? 'Adminer\\Adminer' : 'Adminer';\n\
        if (!class_exists('RustampAdminer', false)) {{\n\
            eval('class RustampAdminer extends ' . $base . ' {{ function login($login, $password) {{ return true; }} function verifyLoginToken() {{ return false; }} }}');\n\
        }}\n\
        return new RustampAdminer;\n\
    }}\n\
    if (isset($_GET['rustamp-login'])) {{\n\
        unset($_GET['rustamp-login']);\n\
        $u = preg_replace('~([?&])rustamp-login=[^&]*&?~', '$1', $_SERVER['REQUEST_URI']);\n\
        $_SERVER['REQUEST_URI'] = rtrim($u, '?&');\n\
        $_POST['auth'] = ['driver' => 'server', 'server' => '127.0.0.1:{port}', 'username' => {u}, 'password' => {p}, 'db' => ''];\n\
        $_SERVER['REQUEST_METHOD'] = 'POST';\n\
    }}\n\
    require __DIR__ . '/' . {e};\n\
}}\n",
        u = q(user),
        p = q(pass),
        e = q(entry)
    )
}

fn neo_config(port: u16, user: &str, pass: &str) -> String {
    format!(
        "<?php\n{MARK}\nreturn [\n  'defaultPasswordHash' => '',\n  'servers' => ['rustamp' => ['driver' => 'mysql', 'server' => '127.0.0.1:{port}', 'name' => 'RUSTAMP MySQL', 'username' => {u}, 'password' => {p}]],\n];\n",
        u = q(user),
        p = q(pass)
    )
}

fn neo_wrapper(entry: &str) -> String {
    format!(
        "<?php\n{MARK} Opens AdminNeo already signed in. ?rustamp-login=1 starts the sign-in.\n\
chdir(__DIR__); // AdminNeo looks for adminneo-config.php in the current folder\n\
if (isset($_GET['rustamp-login'])) {{\n\
    unset($_GET['rustamp-login']);\n\
    $u = preg_replace('~([?&])rustamp-login=[^&]*&?~', '$1', $_SERVER['REQUEST_URI']);\n\
    $_SERVER['REQUEST_URI'] = rtrim($u, '?&');\n\
    $_POST['auth'] = ['server' => 'rustamp', 'username' => '', 'password' => ''];\n\
    $_SERVER['REQUEST_METHOD'] = 'POST';\n\
}}\n\
require __DIR__ . '/' . {e};\n",
        e = q(entry)
    )
}

/// Where to point the browser. With RUSTAMP's helper present the tool opens already signed in; otherwise the login
/// page comes with the server and user filled in.
pub fn open_path(t: &Tool, db_port: u16, user: &str) -> String {
    match t.kind {
        "adminer" | "adminneo"
            if t.root.join(WRAPPER).is_file()
                && (t.kind == "adminer"
                    || std::fs::read_to_string(t.root.join("adminneo-config.php"))
                        .map(|c| c.contains(MARK))
                        .unwrap_or(false)) =>
        {
            format!("/{}/{WRAPPER}?rustamp-login=1", t.name)
        }
        "adminer" | "adminneo" => {
            format!("/{}/?server=127.0.0.1%3A{db_port}&username={user}", t.name)
        }
        _ => format!("/{}/", t.name),
    }
}

/// Version of what is installed: RUSTAMP's own stamp, else read from the tool's files.
pub fn version_of(t: &Tool) -> Option<String> {
    if let Ok(s) = std::fs::read_to_string(t.root.join(".rustamp-version")) {
        let s = s.trim();
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    match t.kind {
        "phpmyadmin" => ["libraries/classes/Version.php", "src/Version.php"]
            .iter()
            .find_map(|f| {
                let x = std::fs::read_to_string(t.root.join(f)).ok()?;
                let i = x.find("VERSION = '")? + 11;
                x[i..].split('\'').next().map(str::to_string)
            }),
        "adminneo" => {
            let h = head(&t.root.join(&t.entry), 600);
            h.lines().find_map(|l| {
                l.trim_start_matches([' ', '*'])
                    .strip_prefix('v')
                    .filter(|v| {
                        v.chars()
                            .next()
                            .map(|c| c.is_ascii_digit())
                            .unwrap_or(false)
                    })
                    .map(|v| v.trim().to_string())
            })
        }
        "adminer" => {
            let x = std::fs::read(t.root.join(&t.entry)).ok()?;
            let x = String::from_utf8_lossy(&x);
            let i = x.find("VERSION=\"").or_else(|| x.find("VERSION = \""))?;
            let rest = &x[i..];
            let a = rest.find('"')? + 1;
            rest[a..].split('"').next().map(str::to_string)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mk(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    #[test]
    fn finds_tools_in_the_usual_layouts() {
        let r = std::env::temp_dir().join(format!("dbt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        // phpMyAdmin unpacked with its own top folder, no config yet
        mk(
            &r,
            "apps/phpmyadmin/phpMyAdmin-5.2.3-all-languages/index.php",
            "<?php",
        );
        mk(
            &r,
            "apps/phpmyadmin/phpMyAdmin-5.2.3-all-languages/libraries/x.php",
            "<?php",
        );
        mk(
            &r,
            "apps/phpmyadmin/phpMyAdmin-5.2.3-all-languages/config.sample.inc.php",
            "<?php",
        );
        // single files
        mk(&r, "apps/adminer/adminer-5.4.1.php", "<?php");
        mk(&r, "apps/adminneo/adminneo.php", "<?php");
        // junk and hidden
        mk(&r, "apps/.downloads/a.php", "<?php");
        mk(&r, "apps/empty/readme.txt", "x");
        mk(&r, "apps/two/a.php", "<?php");
        mk(&r, "apps/two/b.php", "<?php");
        let t = scan(&r);
        let names: Vec<_> = t
            .iter()
            .map(|x| (x.name.as_str(), x.kind, x.entry.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("adminer", "adminer", "adminer-5.4.1.php"),
                ("adminneo", "adminneo", "adminneo.php"),
                ("phpmyadmin", "phpmyadmin", "index.php")
            ]
        );
        assert!(t[2].root.ends_with("phpMyAdmin-5.2.3-all-languages"));
        prepare(&t[2], 3307, "root", "");
        assert!(t[2].root.join("config.inc.php").is_file());
        prepare(&t[0], 3307, "root", "");
        assert!(open_path(&t[0], 3307, "root").contains("rustamp-login=1"));
        assert!(
            std::fs::read_to_string(t[0].root.join(WRAPPER))
                .unwrap()
                .contains("127.0.0.1:3307")
        );
        // the generated helper does not become a second candidate
        assert_eq!(scan(&r)[0].entry, "adminer-5.4.1.php");
        prepare(&t[1], 3307, "bob", "p'w");
        assert!(
            std::fs::read_to_string(t[1].root.join("adminneo-config.php"))
                .unwrap()
                .contains("'bob'")
        );
        assert_eq!(scan(&r)[1].entry, "adminneo.php");
        // a config of your own is left alone
        std::fs::write(t[1].root.join("adminneo-config.php"), "<?php return [];").unwrap();
        prepare(&t[1], 3307, "x", "y");
        assert_eq!(
            std::fs::read_to_string(t[1].root.join("adminneo-config.php")).unwrap(),
            "<?php return [];"
        );
        assert!(open_path(&t[1], 3307, "bob").contains("username=bob"));
    }
}
