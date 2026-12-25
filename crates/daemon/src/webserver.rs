//! Optional Nginx / Apache back ends behind the RUSTAMP gateway. The gateway keeps the public ports and TLS;
//! the chosen server listens on a private loopback port and gets the site's files (and PHP through the same php-cgi workers).

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{process::Command, sync::watch};

pub struct WebProc {
    pub conf_hash: u64,
    _cancel: watch::Sender<bool>,
}

#[derive(Clone)]
pub struct WebSite {
    pub domain: String,
    pub root: PathBuf,
    /// php-cgi workers (empty for static sites)
    pub php: Vec<SocketAddr>,
    /// php-cgi executable, for Apache (it runs PHP as plain CGI: no query-string trouble, works with .htaccess)
    pub php_cgi: Option<PathBuf>,
    pub port: u16,
    /// Extra php.ini folder for this site (Apache only): where its mail goes.
    pub scan_dir: Option<PathBuf>,
}

fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

const MIME_FALLBACK: &str = "types { text/html html htm; text/css css; application/javascript js mjs; application/json json; image/png png; image/jpeg jpg jpeg; image/gif gif; image/svg+xml svg; image/webp webp; image/x-icon ico; font/woff2 woff2; font/woff woff; text/plain txt; application/pdf pdf; application/xml xml; video/mp4 mp4; }";

pub fn nginx_conf(base: &Path, prefix: &Path, sites: &[WebSite]) -> String {
    let mime = ["conf/mime.types", "mime.types"]
        .iter()
        .map(|r| base.join(r))
        .find(|p| p.is_file());
    let mut s = format!(
        "worker_processes 1;\ndaemon off;\nerror_log \"{p}/logs/error.log\";\npid \"{p}/logs/nginx.pid\";\nevents {{ worker_connections 512; }}\nhttp {{\n  {mime}\n  default_type application/octet-stream;\n  access_log off;\n  sendfile off;\n  client_max_body_size 512m;\n  client_body_temp_path \"{p}/temp/body\";\n  proxy_temp_path \"{p}/temp/proxy\";\n  fastcgi_temp_path \"{p}/temp/fcgi\";\n  uwsgi_temp_path \"{p}/temp/uwsgi\";\n  scgi_temp_path \"{p}/temp/scgi\";\n",
        p = fwd(prefix),
        mime = mime
            .map(|m| format!("include \"{}\";", fwd(&m)))
            .unwrap_or_else(|| MIME_FALLBACK.to_string()),
    );
    for (i, w) in sites.iter().enumerate() {
        let root = fwd(&w.root);
        s.push_str(&format!("  server {{\n    listen 127.0.0.1:{};\n    server_name {};\n    root \"{root}\";\n    index index.php index.html index.htm;\n", w.port, w.domain));
        if w.php.is_empty() {
            s.push_str("    location / { try_files $uri $uri/ =404; }\n");
        } else {
            let members: String = w.php.iter().map(|a| format!("server {a}; ")).collect();
            s.insert_str(
                s.rfind("  server {\n").unwrap(),
                &format!("  upstream php{i} {{ {members}}}\n"),
            );
            s.push_str("    location / { try_files $uri $uri/ /index.php?$query_string; }\n    location ~ \\.php(/|$) {\n      fastcgi_split_path_info ^(.+?\\.php)(/.*)$;\n      try_files $fastcgi_script_name =404;\n");
            s.push_str(&format!("      fastcgi_pass php{i};\n"));
            for (k, v) in [
                ("SCRIPT_FILENAME", "$document_root$fastcgi_script_name"),
                ("SCRIPT_NAME", "$fastcgi_script_name"),
                ("PATH_INFO", "$fastcgi_path_info"),
                ("QUERY_STRING", "$query_string"),
                ("REQUEST_METHOD", "$request_method"),
                ("CONTENT_TYPE", "$content_type"),
                ("CONTENT_LENGTH", "$content_length"),
                ("REQUEST_URI", "$request_uri"),
                ("DOCUMENT_URI", "$document_uri"),
                ("DOCUMENT_ROOT", "$document_root"),
                ("SERVER_PROTOCOL", "$server_protocol"),
                ("REQUEST_SCHEME", "https"),
                ("HTTPS", "on"),
                ("GATEWAY_INTERFACE", "CGI/1.1"),
                ("SERVER_SOFTWARE", "nginx"),
                ("REMOTE_ADDR", "$http_x_forwarded_for"),
                ("SERVER_NAME", "$host"),
                ("SERVER_PORT", "443"),
                ("REDIRECT_STATUS", "200"),
            ] {
                s.push_str(&format!("      fastcgi_param {k} {v};\n"));
            }
            s.push_str("      fastcgi_read_timeout 300s;\n    }\n");
        }
        s.push_str("  }\n");
    }
    s.push_str("}\n");
    s
}

/// Folders above a document root (nearest first, never the drive root) whose .htaccess must be ignored.
fn ancestors_above(root: &Path) -> Vec<String> {
    root.ancestors()
        .skip(1)
        .filter(|a| a.parent().is_some())
        .take(8)
        .map(fwd)
        .collect()
}

pub fn apache_conf(base: &Path, prefix: &Path, sites: &[WebSite]) -> String {
    let p = fwd(prefix);
    let mut s = format!(
        "ServerRoot \"{}\"\nServerName localhost\nPidFile \"{p}/logs/httpd.pid\"\nErrorLog \"{p}/logs/error.log\"\nLogLevel warn\nCustomLog \"{p}/logs/access.log\" \"%h %t \\\"%r\\\" %>s %b\"\nTimeout 300\nServerTokens Prod\n# php-cgi started by Apache on Windows gets no TEMP/TMP, so PHP could not store uploads (plugin/theme/media uploads failed).\nSetEnv TMP \"{p}/temp\"\nSetEnv TEMP \"{p}/temp\"\nSetEnv TMPDIR \"{p}/temp\"\n",
        fwd(base)
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if std::fs::metadata("/proc/self")
            .map(|m| m.uid() == 0)
            .unwrap_or(false)
        {
            s.push_str("User www-data\nGroup www-data\n");
        }
        s.push_str(&format!("DefaultRuntimeDir \"{p}/run\"\n"));
    }
    let have = |m: &str| base.join("modules").join(format!("mod_{m}.so")).is_file();
    for m in [
        "mpm_event",
        "unixd",
        "authz_core",
        "log_config",
        "mime",
        "dir",
        "alias",
        "rewrite",
        "setenvif",
        "headers",
        "env",
        "actions",
        if have("cgid") { "cgid" } else { "cgi" },
    ] {
        if have(m) {
            s.push_str(&format!("LoadModule {m}_module modules/mod_{m}.so\n"));
        }
    }
    let mime = ["conf/mime.types", "mime.types"]
        .iter()
        .map(|r| base.join(r))
        .find(|p| p.is_file())
        .or_else(|| {
            Path::new("/etc/mime.types")
                .is_file()
                .then(|| PathBuf::from("/etc/mime.types"))
        });
    if let Some(m) = mime {
        s.push_str(&format!("TypesConfig \"{}\"\n", fwd(&m)));
    }
    s.push_str("DirectoryIndex index.php index.html index.htm\nSetEnvIf X-Forwarded-Proto https HTTPS=on\nSetEnvIf X-Forwarded-For \"^(.*)$\" REMOTE_ADDR_FWD=$1\n");
    for (i, w) in sites.iter().enumerate() {
        let root = fwd(&w.root);
        // A project folder above the document root (Laravel: website/ above website/public) may carry its own
        // shared-hosting .htaccess; Apache would read it for every request and answer 500. Only the document root counts.
        let above: String = ancestors_above(&w.root)
            .iter()
            .map(|a| format!("  <Directory \"{a}\">\n    AllowOverride None\n  </Directory>\n"))
            .collect();
        s.push_str(&format!("Listen 127.0.0.1:{}\n<VirtualHost 127.0.0.1:{}>\n  ServerName {}\n  DocumentRoot \"{root}\"\n  <Directory \"{root}\">\n    Options FollowSymLinks\n    AllowOverride All\n    Require all granted\n    FallbackResource {fb}\n  </Directory>\n{above}", w.port, w.port, w.domain, fb = if w.php_cgi.is_none() { "disabled" } else { "/index.php" }));
        if let Some(cgi) = &w.php_cgi {
            let dir = cgi.parent().map(fwd).unwrap_or_default();
            let name = cgi
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            s.push_str(&format!("  ScriptAlias /rustamp-php{i}/ \"{dir}/\"\n  <Directory \"{dir}\">\n    Require all granted\n    Options FollowSymLinks\n    AllowOverride None\n  </Directory>\n  AddHandler rustamp-php{i} .php\n  Action rustamp-php{i} \"/rustamp-php{i}/{name}\"\n  SetEnv REDIRECT_STATUS 200\n"));
            if let Some(sd) = &w.scan_dir {
                s.push_str(&format!("  SetEnv PHP_INI_SCAN_DIR \"{}\"\n", fwd(sd)));
            }
        }
        s.push_str("</VirtualHost>\n");
    }
    s
}

pub fn conf_hash(conf: &str, exe: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    conf.hash(&mut h);
    exe.hash(&mut h);
    h.finish()
}

/// Write the config, prepare the folders and keep the server running (restarted if it exits).
pub fn spawn(
    kind: &str,
    exe: PathBuf,
    base: PathBuf,
    prefix: PathBuf,
    conf: String,
) -> std::io::Result<WebProc> {
    for d in ["logs", "temp", "run"] {
        std::fs::create_dir_all(prefix.join(d))?;
    }
    let conf_path = prefix.join(if kind == "nginx" {
        "nginx.conf"
    } else {
        "httpd.conf"
    });
    std::fs::write(&conf_path, &conf)?;
    let hash = conf_hash(&conf, &exe);
    let (tx, mut rx) = watch::channel(false);
    let kind = kind.to_string();
    tokio::spawn(async move {
        loop {
            let mut c = Command::new(&exe);
            if kind == "nginx" {
                c.arg("-p")
                    .arg(format!("{}/", fwd(&prefix)))
                    .arg("-c")
                    .arg(&conf_path)
                    .arg("-e")
                    .arg(prefix.join("logs").join("error.log"));
            } else {
                c.arg("-d")
                    .arg(&base)
                    .arg("-f")
                    .arg(&conf_path)
                    .arg("-DFOREGROUND");
            }
            // What the server prints on start (a config error shows up here, not in error.log).
            let (out, err) = match std::fs::File::create(prefix.join("logs").join("stderr.log")) {
                Ok(f) => match f.try_clone() {
                    Ok(g) => (Stdio::from(f), Stdio::from(g)),
                    Err(_) => (Stdio::null(), Stdio::null()),
                },
                Err(_) => (Stdio::null(), Stdio::null()),
            };
            c.current_dir(&prefix)
                .stdin(Stdio::null())
                .stdout(out)
                .stderr(err)
                .kill_on_drop(true);
            #[cfg(windows)]
            c.creation_flags(0x0800_0000);
            #[cfg(unix)]
            c.process_group(0);
            let Ok(mut child) = c.spawn() else {
                tokio::time::sleep(Duration::from_secs(3)).await;
                if rx.has_changed().is_err() {
                    return;
                }
                continue;
            };
            tokio::select! {
                _ = child.wait() => {}
                _ = rx.changed() => { crate::apps::kill_tree(&mut child).await; return; }
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                _ = rx.changed() => return,
            }
        }
    });
    Ok(WebProc {
        conf_hash: hash,
        _cancel: tx,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apache_gives_php_a_temp_folder() {
        let c = apache_conf(Path::new("/b"), Path::new("/data/conf/apache"), &[]);
        assert!(
            c.contains("SetEnv TEMP \"/data/conf/apache/temp\"")
                && c.contains("SetEnv TMP \"/data/conf/apache/temp\""),
            "{c}"
        );
    }

    #[test]
    fn apache_ignores_htaccess_above_the_document_root() {
        let site = WebSite {
            domain: "a.local".into(),
            root: PathBuf::from("/www/a/website/public"),
            php: vec![],
            port: 1,
            php_cgi: None,
            scan_dir: None,
        };
        let c = apache_conf(Path::new("/b"), Path::new("/data/conf/apache"), &[site]);
        for up in ["/www/a/website", "/www/a", "/www"] {
            assert!(
                c.contains(&format!("<Directory \"{up}\">\n    AllowOverride None")),
                "{up}\n{c}"
            );
        }
        assert!(c.contains("<Directory \"/www/a/website/public\">\n    Options FollowSymLinks\n    AllowOverride All"), "{c}");
        assert!(!c.contains("<Directory \"/\">"), "{c}");
    }
}
