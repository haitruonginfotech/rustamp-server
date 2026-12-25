//! phpMyAdmin: downloaded from files.phpmyadmin.net into `<root>/apps/phpmyadmin`, configured for RUSTAMP's own
//! database server (auto login as root, port from the config) and mounted at `/phpmyadmin` on localhost.

use std::path::{Path, PathBuf};

use crate::wpman;

/// phpMyAdmin answers at http(s)://localhost[:port]/phpmyadmin/, like Laragon: no hosts entry or certificate needed over HTTP.
pub const PREFIX: &str = "/phpmyadmin";

pub fn dir(root: &Path) -> PathBuf {
    root.join("apps").join("phpmyadmin")
}

pub fn installed(root: &Path) -> bool {
    crate::dbtools::scan(root)
        .iter()
        .any(|t| t.name == "phpmyadmin")
}

pub fn version(root: &Path) -> Option<String> {
    let base = crate::dbtools::scan(root)
        .into_iter()
        .find(|t| t.name == "phpmyadmin")
        .map(|t| t.root)
        .unwrap_or_else(|| dir(root));
    std::fs::read_to_string(base.join(".rustamp-version"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Writes config.inc.php if the folder has none; rewrites ours (marked) when the port or the account changed.
pub fn ensure_config(dir: &Path, db_port: u16, user: &str, pass: &str) {
    let f = dir.join("config.inc.php");
    match std::fs::read_to_string(&f) {
        Ok(t) => {
            if t.contains("// Written by RUSTAMP Server.") {
                let secret = t
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("$cfg['blowfish_secret'] = '")
                            .and_then(|r| r.split('\'').next())
                    })
                    .map(str::to_string);
                let want = config(db_port, user, pass, secret);
                if want != t {
                    let _ = std::fs::write(&f, want);
                }
            }
        }
        Err(_) => {
            let _ = std::fs::create_dir_all(dir.join("tmp"));
            let _ = std::fs::write(&f, config(db_port, user, pass, None));
        }
    }
}

fn config(db_port: u16, user: &str, pass: &str, secret: Option<String>) -> String {
    let secret = secret.unwrap_or_else(|| {
        let mut b = [0u8; 16];
        let _ = getrandom::fill(&mut b);
        b.iter().map(|x| format!("{x:02x}")).collect()
    });
    let allow_empty = if pass.is_empty() { "true" } else { "false" };
    format!(
        "<?php\n// Written by RUSTAMP Server.\n$cfg['blowfish_secret'] = '{secret}';\n$i = 1;\n$cfg['Servers'][$i]['auth_type'] = 'config';\n$cfg['Servers'][$i]['host'] = '127.0.0.1';\n$cfg['Servers'][$i]['port'] = {db_port};\n$cfg['Servers'][$i]['user'] = {u};\n$cfg['Servers'][$i]['password'] = {p};\n$cfg['Servers'][$i]['AllowNoPassword'] = {allow_empty};\n$cfg['TempDir'] = __DIR__ . '/tmp';\n$cfg['UploadDir'] = '';\n$cfg['SaveDir'] = '';\n$cfg['PmaNoRelation_DisableWarning'] = true;\n",
        u = wpman::php_str(user),
        p = wpman::php_str(pass)
    )
}
