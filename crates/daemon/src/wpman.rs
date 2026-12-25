//! WordPress auto-install: download the official zip, unpack it into the site folder, create the database,
//! write wp-config.php and run the install with the site's own PHP (CLI), so no browser wizard is needed.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use tokio::process::Command;

use crate::{
    dbman,
    phpman::{self, Job, Jobs},
};

const ZIP_URL: &str = "https://wordpress.org/latest.zip";
const SHA1_URL: &str = "https://wordpress.org/latest.zip.sha1";

#[derive(Clone)]
pub struct Opts {
    pub domain: String,
    pub root: PathBuf,
    /// Scratch folder for the download and unpacking: outside the site, so nothing of it is ever served or left in the project.
    pub tmp: PathBuf,
    pub php_dir: PathBuf,
    pub site_url: String,
    pub db_name: String,
    pub table_prefix: String,
    pub db_host: String,
    pub db_user: String,
    pub db_pass: String,
    pub title: String,
    pub admin_user: String,
    pub admin_pass: String,
    pub admin_email: String,
}

pub fn job_id(domain: &str) -> String {
    format!("wp:{domain}")
}

/// Letters, digits and a few separators only: these values end up inside a PHP file and a command line.
pub fn clean_ident(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn php_exe(dir: &Path) -> Option<PathBuf> {
    let n = if cfg!(windows) { "php.exe" } else { "php" };
    let p = dir.join(n);
    p.is_file().then_some(p)
}

/// A folder is fine for WordPress when it is empty or holds only the placeholder RUSTAMP wrote.
pub fn folder_ready(root: &Path) -> Result<(), String> {
    if root.join("wp-config.php").exists() || root.join("wp-settings.php").exists() {
        return Err("WordPress is already in this folder".into());
    }
    for e in std::fs::read_dir(root)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let n = e.file_name().to_string_lossy().into_owned();
        if n == "index.php" {
            let t = std::fs::read_to_string(e.path()).unwrap_or_default();
            if !t.contains("is running on RUSTAMP Server") {
                return Err(
                    "the folder already has an index.php of your own; use an empty site".into(),
                );
            }
        } else if n != ".downloads" {
            return Err(format!(
                "the folder is not empty ({n}); WordPress needs an empty site"
            ));
        }
    }
    Ok(())
}

fn step(jobs: &Jobs, id: &str, state: &'static str) {
    phpman::set(jobs, id, |j| j.state = state);
}

pub async fn install(jobs: Arc<Jobs>, o: Opts) {
    let id = job_id(&o.domain);
    {
        let mut g = jobs.lock().unwrap();
        if matches!(g.get(&id), Some(j) if !matches!(j.state, "done" | "error")) {
            return;
        }
        g.insert(
            id.clone(),
            Job {
                id: id.clone(),
                version: "WordPress".into(),
                state: "downloading",
                received: 0,
                total: 0,
                error: None,
            },
        );
    }
    let res = run(&jobs, &id, &o).await;
    let _ = std::fs::remove_dir_all(&o.tmp);
    let _ = std::fs::remove_dir(o.root.join(".downloads")); // left by older versions
    match res {
        Ok(()) => step(&jobs, &id, "done"),
        Err(e) => phpman::set(&jobs, &id, |j| {
            j.state = "error";
            j.error = Some(e);
        }),
    }
}

async fn run(jobs: &Jobs, id: &str, o: &Opts) -> Result<(), String> {
    use sha1::{Digest, Sha1};
    let php = php_exe(&o.php_dir)
        .ok_or_else(|| format!("php CLI not found in {}", o.php_dir.display()))?;
    folder_ready(&o.root)?;
    let dl = o.tmp.clone();
    std::fs::create_dir_all(&dl).map_err(|e| e.to_string())?;
    let zip = dl.join("wordpress-latest.zip");
    let ok = phpman::curl()
        .args(["-fsSL", "--max-time", "600", "-o"])
        .arg(&zip)
        .arg(ZIP_URL)
        .status()
        .await
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if !ok.success() {
        return Err("download from wordpress.org failed".into());
    }
    step(jobs, id, "verifying");
    let want = phpman::curl()
        .args(["-fsSL", "--max-time", "30", SHA1_URL])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    let want = String::from_utf8_lossy(&want.stdout)
        .trim()
        .to_ascii_lowercase();
    let bytes = std::fs::read(&zip).map_err(|e| e.to_string())?;
    let got: String = Sha1::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if want.len() != 40 || got != want {
        let _ = std::fs::remove_file(&zip);
        return Err(rustamp_core::diag::diag(
            "The WordPress download was rejected",
            "it does not match its published SHA-1",
            "try again; if it repeats, the connection may be altering the file (proxy or antivirus)",
        ));
    }
    step(jobs, id, "extracting");
    let stage = dl.join("wp-stage");
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    phpman::extract(&zip, &stage).await?;
    let src = stage.join("wordpress");
    if !src.join("wp-settings.php").is_file() {
        return Err("unexpected WordPress archive layout".into());
    }
    // placeholder page out, WordPress in
    let _ = std::fs::remove_file(o.root.join("index.php"));
    move_all(&src, &o.root).map_err(|e| format!("cannot place the WordPress files: {e}"))?;
    let _ = std::fs::remove_dir_all(&stage);
    let _ = std::fs::remove_file(&zip);

    step(jobs, id, "configuring");
    let _ = phpman::ensure_ini(&o.php_dir);
    std::fs::write(o.root.join("wp-config.php"), wp_config(o)).map_err(|e| e.to_string())?;
    let script = o.root.join(".rustamp-install.php");
    std::fs::write(&script, install_script(o)).map_err(|e| e.to_string())?;
    let mut c = Command::new(php);
    c.arg(&script)
        .current_dir(&o.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let out = tokio::time::timeout(Duration::from_secs(180), c.output())
        .await
        .map_err(|_| "the WordPress install timed out".to_string())?
        .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&script);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success() || !text.contains("RUSTAMP-WP-OK") {
        let t = text.trim();
        let n = t.chars().count();
        return Err(format!(
            "WordPress install failed: {}",
            t.chars().skip(n.saturating_sub(400)).collect::<String>()
        ));
    }
    Ok(())
}

pub(crate) fn move_all(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let dest = to.join(e.file_name());
        if std::fs::rename(e.path(), &dest).is_err() {
            copy_tree(&e.path(), &dest)?;
        }
    }
    Ok(())
}

fn copy_tree(a: &Path, b: &Path) -> std::io::Result<()> {
    if a.is_dir() {
        std::fs::create_dir_all(b)?;
        for e in std::fs::read_dir(a)? {
            let e = e?;
            copy_tree(&e.path(), &b.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(a, b).map(|_| ())
    }
}

fn salt() -> String {
    let mut b = [0u8; 48];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub(crate) fn php_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Random 2-3 letter table prefix (`kx_`), so every install has its own and `wp_` is not guessable.
pub fn random_table_prefix() -> String {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    let n = 2 + (b[0] % 2) as usize;
    let letters: String = b[1..1 + n]
        .iter()
        .map(|x| (b'a' + x % 26) as char)
        .collect();
    format!("{letters}_")
}

fn wp_config(o: &Opts) -> String {
    let keys: String = [
        "AUTH_KEY",
        "SECURE_AUTH_KEY",
        "LOGGED_IN_KEY",
        "NONCE_KEY",
        "AUTH_SALT",
        "SECURE_AUTH_SALT",
        "LOGGED_IN_SALT",
        "NONCE_SALT",
    ]
    .iter()
    .map(|k| format!("define('{k}', '{}');\n", salt()))
    .collect();
    format!(
        "<?php\n// Written by RUSTAMP Server.\ndefine('DB_NAME', {});\ndefine('DB_USER', {});\ndefine('DB_PASSWORD', {});\ndefine('DB_HOST', {});\ndefine('DB_CHARSET', 'utf8mb4');\ndefine('DB_COLLATE', '');\n{keys}$table_prefix = {};\ndefine('WP_DEBUG', false);\ndefine('WP_HOME', {});\ndefine('WP_SITEURL', {});\nif (!defined('ABSPATH')) {{ define('ABSPATH', __DIR__ . '/'); }}\nrequire_once ABSPATH . 'wp-settings.php';\n",
        php_str(&o.db_name),
        php_str(&o.db_user),
        php_str(&o.db_pass),
        php_str(&o.db_host),
        php_str(&o.table_prefix),
        php_str(&o.site_url),
        php_str(&o.site_url),
    )
}

fn install_script(o: &Opts) -> String {
    format!(
        "<?php\ndefine('WP_INSTALLING', true);\n$_SERVER['HTTP_HOST'] = {host};\n$_SERVER['SERVER_NAME'] = {host};\nrequire_once __DIR__ . '/wp-load.php';\nrequire_once ABSPATH . 'wp-admin/includes/upgrade.php';\nif (is_blog_installed()) {{ echo 'RUSTAMP-WP-OK already'; exit(0); }}\n$r = wp_install({title}, {user}, {email}, true, '', {pass});\nif (is_wp_error($r)) {{ fwrite(STDERR, $r->get_error_message()); exit(1); }}\necho 'RUSTAMP-WP-OK';\n",
        host = php_str(&o.domain),
        title = php_str(&o.title),
        user = php_str(&o.admin_user),
        email = php_str(&o.admin_email),
        pass = php_str(&o.admin_pass),
    )
}

/// Points a wp-config.php that RUSTAMP wrote at a new database account. Files you edited yourself (no RUSTAMP marker) are left alone.
pub fn update_wp_config(root: &Path, user: &str, pass: &str, port: u16) -> bool {
    let f = root.join("wp-config.php");
    let Ok(t) = std::fs::read_to_string(&f) else {
        return false;
    };
    if !t.contains("// Written by RUSTAMP Server.") {
        return false;
    }
    let mut changed = false;
    let out: Vec<String> = t
        .lines()
        .map(|l| {
            let l2 = if l.starts_with("define('DB_USER',") {
                format!("define('DB_USER', {});", php_str(user))
            } else if l.starts_with("define('DB_HOST',") {
                format!(
                    "define('DB_HOST', {});",
                    php_str(&format!("127.0.0.1:{port}"))
                )
            } else if l.starts_with("define('DB_PASSWORD',") {
                format!("define('DB_PASSWORD', {});", php_str(pass))
            } else {
                l.to_string()
            };
            changed |= l2 != l;
            l2
        })
        .collect();
    changed && std::fs::write(&f, out.join("\n") + "\n").is_ok()
}

/// Used by the API: make sure the database exists before the install runs.
pub async fn prepare_db(r: &dbman::Running, name: &str) -> Result<(), String> {
    r.create_database(name, None).await
}

/// The `$table_prefix` a wp-config.php declares.
pub fn table_prefix(root: &Path) -> Option<String> {
    let t = std::fs::read_to_string(root.join("wp-config.php")).ok()?;
    let rest = &t[t.find("$table_prefix")? + 13..];
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let q = rest.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let v = rest[1..].split(q).next()?;
    (!v.is_empty() && v.len() <= 40 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .then(|| v.to_string())
}

/// SQL that lists a WordPress site's administrators (id, login, email).
pub fn admins_sql(db: &str, prefix: &str) -> String {
    let db = db.replace('`', "");
    format!(
        "SELECT u.ID, u.user_login, u.user_email FROM `{db}`.`{prefix}users` u JOIN `{db}`.`{prefix}usermeta` m ON m.user_id = u.ID WHERE m.meta_key = '{prefix}capabilities' AND m.meta_value LIKE '%\"administrator\"%' ORDER BY u.ID"
    )
}

pub fn parse_admins(out: &str) -> Vec<(u64, String, String)> {
    out.lines()
        .filter_map(|l| {
            let mut c = l.split('\t');
            Some((
                c.next()?.trim().parse().ok()?,
                c.next()?.to_string(),
                c.next().unwrap_or("").to_string(),
            ))
        })
        .collect()
}

/// The one-click login page: a one-minute, single-use PHP file in the site root that loads WordPress, signs the chosen
/// administrator in and goes to the dashboard (the same approach Local's auto-login uses). It deletes itself first.
fn login_script(user_id: u64, exp: u64) -> String {
    format!(
        r#"<?php
// RUSTAMP one-click login. Written by RUSTAMP Server for local development: valid for one minute, works once, then deletes itself.
$rustamp_exp = {exp};
$rustamp_uid = {user_id};
@unlink(__FILE__);
register_shutdown_function(function () {{ @unlink(__FILE__); }});
if (time() > $rustamp_exp) {{
    http_response_code(410);
    exit('This RUSTAMP login link has expired. Click the login button in RUSTAMP again.');
}}
define('WP_USE_THEMES', false);
require_once __DIR__ . '/wp-load.php';
$rustamp_user = get_user_by('id', $rustamp_uid);
if (!$rustamp_user) {{
    wp_die('That user no longer exists.', 'RUSTAMP login', array('response' => 404));
}}
wp_set_current_user($rustamp_user->ID, $rustamp_user->user_login);
wp_set_auth_cookie($rustamp_user->ID);
wp_redirect(admin_url());
exit;
"#
    )
}

/// Writes the login page for `user_id` into the site root and returns its file name (it goes in the URL).
pub fn write_login_page(root: &Path, user_id: u64) -> Result<String, String> {
    if !root.join("wp-load.php").is_file() {
        return Err("this folder has no wp-load.php: it is not a WordPress site".into());
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Tidy up: expired pages nobody opened, and the helper plugin an earlier RUSTAMP version put in wp-content.
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|d| d.as_secs() > 300)
                .unwrap_or(false);
            if (n.starts_with("wp-auto-login-") || n.starts_with("rustamp-login-"))
                && n.ends_with(".php")
                && old
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = std::fs::remove_file(
        root.join("wp-content")
            .join("mu-plugins")
            .join("rustamp-login.php"),
    );
    let _ = std::fs::remove_dir_all(
        root.join("wp-content")
            .join("mu-plugins")
            .join("rustamp-login"),
    );
    let mut b = [0u8; 24];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let name = format!("wp-auto-login-{token}.php");
    std::fs::write(root.join(&name), login_script(user_id, now + 60))
        .map_err(|e| format!("cannot write {name} in the site folder: {e}"))?;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idents_and_folders() {
        assert!(
            clean_ident("admin_1", 60)
                && !clean_ident("a b", 60)
                && !clean_ident("", 60)
                && !clean_ident("x'y", 60)
        );
        let d = std::env::temp_dir().join(format!("wpf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(folder_ready(&d).is_ok());
        std::fs::write(
            d.join("index.php"),
            "<?php echo 'x is running on RUSTAMP Server.';",
        )
        .unwrap();
        assert!(folder_ready(&d).is_ok());
        std::fs::write(d.join("index.php"), "<?php mine").unwrap();
        assert!(folder_ready(&d).is_err());
        assert_eq!(php_str("a'b\\"), "'a\\'b\\\\'");
        std::fs::write(d.join("wp-config.php"), "<?php\n// Written by RUSTAMP Server.\ndefine('DB_NAME', 'x');\ndefine('DB_USER', 'root');\ndefine('DB_PASSWORD', '');\ndefine('DB_HOST', '127.0.0.1:3307');\n").unwrap();
        assert!(update_wp_config(&d, "bob", "p'w", 3306));
        let t = std::fs::read_to_string(d.join("wp-config.php")).unwrap();
        assert!(
            t.contains("define('DB_USER', 'bob');")
                && t.contains("define('DB_PASSWORD', 'p\\'w');")
                && t.contains("DB_NAME', 'x'")
                && t.contains("DB_HOST', '127.0.0.1:3306'")
        );
        std::fs::write(d.join("wp-config.php"), "<?php define('DB_USER', 'root');").unwrap();
        assert!(!update_wp_config(&d, "bob", "x", 3306));
    }
}

#[cfg(test)]
mod prefix_tests {
    #[test]
    fn table_prefix_is_two_or_three_letters_and_underscore() {
        for _ in 0..200 {
            let p = super::random_table_prefix();
            let l = p.strip_suffix('_').unwrap();
            assert!(
                (2..=3).contains(&l.len()) && l.chars().all(|c| c.is_ascii_lowercase()),
                "{p}"
            );
        }
    }

    #[test]
    fn login_helpers() {
        let d = std::env::temp_dir().join(format!("rustamp-wplogin-{}", std::process::id()));
        std::fs::create_dir_all(d.join("wp-content")).unwrap();
        std::fs::write(d.join("wp-config.php"), "<?php\n$table_prefix = 'kx_';\n").unwrap();
        assert_eq!(super::table_prefix(&d).as_deref(), Some("kx_"));
        assert!(super::write_login_page(&d, 7).is_err(), "needs wp-load.php");
        std::fs::write(d.join("wp-load.php"), "<?php").unwrap();
        let n = super::write_login_page(&d, 7).unwrap();
        assert!(
            n.starts_with("wp-auto-login-") && n.ends_with(".php") && n.len() == 14 + 48 + 4,
            "{n}"
        );
        let f = std::fs::read_to_string(d.join(&n)).unwrap();
        assert!(
            f.contains("$rustamp_uid = 7;")
                && f.contains("wp_set_auth_cookie")
                && f.contains("unlink")
        );
        assert_eq!(
            super::parse_admins("1\tadmin\ta@b.c\n4\tbob\t\n"),
            vec![
                (1, "admin".into(), "a@b.c".into()),
                (4, "bob".into(), "".into())
            ]
        );
        assert!(super::admins_sql("wp_x", "kx_").contains("`wp_x`.`kx_usermeta`"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
