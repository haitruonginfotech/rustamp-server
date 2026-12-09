//! Control API (loopback only, bearer token, Host header pinned against DNS rebinding).

use std::{path::PathBuf, sync::Arc};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Method, Request, Response, StatusCode, body::Incoming, header, service::service_fn};
use hyper_util::rt::TokioIo;
use rustamp_core::{Site, SiteKind};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::TcpListener;

use crate::{Daemon, apps, doctor, php, phpman, stack, wpman};

type Resp = Response<Full<Bytes>>;

fn json_resp(status: StatusCode, v: serde_json::Value) -> Resp {
    let mut r = Response::new(Full::new(Bytes::from(v.to_string())));
    *r.status_mut() = status;
    r.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    r.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    r
}

fn err(status: StatusCode, msg: impl ToString) -> Resp {
    json_resp(status, json!({ "error": msg.to_string() }))
}

pub async fn serve(l: TcpListener, d: Arc<Daemon>) {
    let port = l.local_addr().map(|a| a.port()).unwrap_or(0);
    loop {
        let Ok((tcp, _)) = l.accept().await else { continue };
        let d = d.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req| {
                let d = d.clone();
                async move { Ok::<_, hyper::Error>(handle(req, d, port).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(tcp), svc).await;
        });
    }
}

#[derive(Deserialize)]
struct AddSite {
    domain: String,
    kind: String,
    root: Option<PathBuf>,
    php_dir: Option<PathBuf>,
    port: Option<u16>,
    runtime: Option<String>,
    cmd: Option<String>,
}

#[derive(Deserialize)]
struct SettingsIn {
    data_root: Option<PathBuf>,
    http_port: Option<u16>,
    https_port: Option<u16>,
    db_port: Option<u16>,
}

#[derive(Deserialize)]
struct IdIn {
    id: Option<String>,
    version: Option<String>,
}

#[derive(Deserialize)]
struct ExtIn {
    name: String,
    enabled: bool,
}

#[derive(Serialize)]
struct SiteView {
    domain: String,
    url: String,
    kind: &'static str,
    root: Option<PathBuf>,
    php_dir: Option<PathBuf>,
    port: Option<u16>,
    server: Option<String>,
    /// What the folder holds, so the UI can show the right icon: wordpress | laravel | nodejs | python | php | static | proxy.
    app: &'static str,
    /// The site's database when its config names one (wp-config.php DB_NAME, Laravel .env DB_DATABASE).
    database: Option<String>,
    running: bool,
    error: Option<String>,
}

fn php_site_root(cfg: &rustamp_core::Config, domain: &str) -> Option<PathBuf> {
    cfg.sites.iter().find(|s| s.domain == domain).and_then(|s| if let SiteKind::Php { root, .. } = &s.kind { Some(root.clone()) } else { None })
}

fn detect_database(root: &std::path::Path) -> Option<String> {
    if let Ok(t) = std::fs::read_to_string(root.join("wp-config.php")) {
        let i = t.find("'DB_NAME'")?;
        return t[i + 9..].split('\'').nth(1).filter(|n| !n.is_empty() && n.len() < 80).map(str::to_string);
    }
    let t = std::fs::read_to_string(root.join(".env")).ok()?;
    t.lines().find_map(|l| l.strip_prefix("DB_DATABASE=")).map(|v| v.trim().trim_matches('"').trim_matches('\'').to_string()).filter(|n| !n.is_empty() && n.len() < 80)
}

fn detect_app(kind: &str, root: Option<&std::path::Path>, runtime: Option<&str>) -> &'static str {
    if let Some(r) = root {
        if r.join("wp-config.php").is_file() || r.join("wp-includes").is_dir() || r.join("wp-content").is_dir() {
            return "wordpress";
        }
        if r.join("artisan").is_file() && r.join("bootstrap").is_dir() {
            return "laravel";
        }
    }
    match (kind, runtime) {
        ("app", Some("python")) => "python",
        ("app", _) => "nodejs",
        ("php", _) => "php",
        ("proxy", _) => "proxy",
        _ => "static",
    }
}

async fn handle(req: Request<Incoming>, d: Arc<Daemon>, port: u16) -> Resp {
    // DNS-rebinding guard: only accept our own loopback authority.
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return err(StatusCode::FORBIDDEN, "bad host");
    }
    let auth_ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| constant_time_eq(t.as_bytes(), d.token.as_bytes()));
    if !auth_ok {
        return err(StatusCode::UNAUTHORIZED, "missing or invalid token");
    }
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let body = if matches!(method, Method::POST | Method::PUT) {
        match Limited::new(req.into_body(), 512 * 1024).collect().await {
            Ok(b) => b.to_bytes(),
            Err(_) => return err(StatusCode::PAYLOAD_TOO_LARGE, "body too large"),
        }
    } else {
        Bytes::new()
    };
    match (method, path.as_str()) {
        (Method::GET, "/api/status") => status(&d).await,
        (Method::GET, "/api/doctor") => {
            let c = d.config().await;
            let ports = [(80, "standard HTTP"), (443, "standard HTTPS"), (c.http_port, "gateway HTTP"), (c.https_port, "gateway HTTPS"), (c.control_port, "control API"), (3306, "MySQL")];
            json_resp(StatusCode::OK, json!({ "ports": doctor::report(&ports, std::process::id()) }))
        }
        (Method::GET, "/api/ports") => {
            let c = d.config().await;
            let roles = [
                (c.http_port, "Gateway HTTP", true),
                (c.https_port, "Gateway HTTPS", true),
                (c.control_port, "Control API", true),
                (80, "Standard HTTP", false),
                (443, "Standard HTTPS", false),
                (3306, "MySQL", false),
            ];
            json_resp(StatusCode::OK, json!({ "ports": doctor::rows(std::process::id(), &roles) }))
        }
        (Method::GET, "/api/php") => php_overview(&d).await,
        (Method::GET, "/api/settings") => settings(&d).await,
        (Method::PUT, "/api/settings") => {
            let a: SettingsIn = match serde_json::from_slice(&body) {
                Ok(a) => a,
                Err(e) => return err(StatusCode::BAD_REQUEST, e),
            };
            if let Some(root) = a.data_root {
                if !root.is_absolute() {
                    return err(StatusCode::BAD_REQUEST, "data_root must be an absolute path");
                }
                if let Err(e) = d.mutate(|c| { c.data_root = Some(root.clone()); Ok(()) }).await {
                    return err(StatusCode::BAD_REQUEST, e);
                }
                if let Err(e) = d.config().await.ensure_layout() {
                    return err(StatusCode::BAD_REQUEST, format!("cannot create folders: {e}"));
                }
            }
            if a.http_port.is_some() || a.https_port.is_some() {
                let cur = d.config().await;
                let (http, https) = (a.http_port.unwrap_or(cur.http_port), a.https_port.unwrap_or(cur.https_port));
                if http == 0 || https == 0 || http == https {
                    return err(StatusCode::BAD_REQUEST, "HTTP and HTTPS need two different ports between 1 and 65535");
                }
                if [cur.control_port, cur.db_port].contains(&http) || [cur.control_port, cur.db_port].contains(&https) {
                    return err(StatusCode::BAD_REQUEST, format!("ports {} and {} are used by RUSTAMP itself (control API, database)", cur.control_port, cur.db_port));
                }
                if (http, https) != (cur.http_port, cur.https_port) {
                    if let Err(e) = crate::rebind_gateway(&d, http, https).await {
                        return err(StatusCode::CONFLICT, e);
                    }
                    if let Err(e) = d.mutate(|c| { c.http_port = http; c.https_port = https; Ok(()) }).await {
                        return err(StatusCode::INTERNAL_SERVER_ERROR, format!("the ports changed but saving failed: {e}"));
                    }
                }
            }
            if let Some(port) = a.db_port {
                let cur = d.config().await;
                if port != cur.db_port {
                    if port == 0 || [cur.http_port, cur.https_port, cur.control_port].contains(&port) {
                        return err(StatusCode::BAD_REQUEST, "the database port must be between 1 and 65535 and different from the other RUSTAMP ports");
                    }
                    if d.db.lock().await.as_mut().map(|r| r.alive()).unwrap_or(false) {
                        return err(StatusCode::CONFLICT, "stop the database server first, then change its port");
                    }
                    if crate::bind_loopback(port).is_err() {
                        let h = crate::port_holders(port);
                        return err(StatusCode::CONFLICT, format!("port {port} is not free{}", if h.is_empty() { String::new() } else { format!(": held by {}", h.join(", ")) }));
                    }
                    if let Err(e) = d.mutate(|c| { c.db_port = port; Ok(()) }).await {
                        return err(StatusCode::INTERNAL_SERVER_ERROR, e);
                    }
                    d.sync_account().await; // phpMyAdmin / Adminer / AdminNeo configs and WordPress sites follow the port
                }
            }
            settings(&d).await
        }
        (Method::POST, "/api/settings/port-check") => {
            // Is this port free (or already ours)? Used by the Settings page before saving.
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let Some(port) = v["port"].as_u64().filter(|p| (1..=65535).contains(p)).map(|p| p as u16) else { return err(StatusCode::BAD_REQUEST, "port: 1-65535") };
            let cur = d.config().await;
            if port == cur.http_port || port == cur.https_port || port == cur.db_port {
                return json_resp(StatusCode::OK, json!({ "port": port, "free": true, "ours": true, "holders": [] }));
            }
            let free = crate::bind_loopback(port).is_ok();
            json_resp(StatusCode::OK, json!({ "port": port, "free": free, "ours": false, "holders": if free { vec![] } else { crate::port_holders(port) } }))
        }
        (Method::GET, "/api/php/releases") => php_releases(&d).await,
        (Method::POST, "/api/php/download") => {
            let a: IdIn = match serde_json::from_slice(&body) {
                Ok(a) => a,
                Err(e) => return err(StatusCode::BAD_REQUEST, e),
            };
            let Some(version) = a.version else { return err(StatusCode::BAD_REQUEST, "version required") };
            let list = match cached_releases(&d).await {
                Ok(l) => l,
                Err(e) => return err(StatusCode::BAD_GATEWAY, e),
            };
            // The URL and hash come from the official list, never from the request.
            let Some(rel) = list.into_iter().find(|r| r.version == version) else { return err(StatusCode::NOT_FOUND, "no such PHP release") };
            let cfg = d.config().await;
            if let Err(e) = cfg.ensure_layout() {
                return err(StatusCode::INTERNAL_SERVER_ERROR, format!("cannot create {}: {e}", cfg.root().display()));
            }
            let id = rel.id.clone();
            tokio::spawn(phpman::install(d.downloads.clone(), cfg.bin_dir("php"), rel));
            json_resp(StatusCode::ACCEPTED, json!({ "ok": true, "id": id }))
        }
        (m, p) if p.starts_with("/api/stack/") => stack_api(&d, m, p, &body).await,
        (Method::GET, "/api/wordpress/jobs") => {
            let jobs: Vec<phpman::Job> = d.downloads.lock().unwrap().values().filter(|j| j.id.starts_with("wp:")).cloned().collect();
            json_resp(StatusCode::OK, json!({ "jobs": jobs }))
        }
        (Method::POST, "/api/wordpress/install") => wp_install_api(&d, &body).await,
        (Method::GET, "/api/phpmyadmin") => pma_status(&d).await,
        (Method::POST, "/api/phpmyadmin/install") => tool_install_api(&d, &serde_json::json!({ "kind": "phpmyadmin" })).await,
        (Method::POST, "/api/tools/install") | (Method::POST, "/api/tools/update") => tool_install_api(&d, &serde_json::from_slice(&body).unwrap_or_default()).await,
        (Method::POST, "/api/tools/check") => tool_check_api(&d, &serde_json::from_slice(&body).unwrap_or_default()).await,
        (Method::POST, "/api/tools/rollback") => tool_rollback_api(&d, &serde_json::from_slice(&body).unwrap_or_default()).await,
        (m, p) if p == "/api/db" || p.starts_with("/api/db/") => db_api(&d, m, p, &body).await,
        (Method::POST, "/api/php/import") => {
            // Move a PHP build found in Laragon/LocalWP into bin\php. Only folders the scan itself reported are accepted.
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let Some(want) = v["build"].as_str().map(PathBuf::from) else { return err(StatusCode::BAD_REQUEST, "build required") };
            let Some(found) = php::discover(&[]).into_iter().find(|r| r.build == want) else { return err(StatusCode::NOT_FOUND, "that PHP was not found by the scan") };
            let keep = v["copy"].as_bool().unwrap_or(false);
            let cfg = d.config().await;
            let (name, warn) = match tokio::task::spawn_blocking({ let (b, to) = (found.build.clone(), cfg.bin_dir("php")); move || phpman::import_build(&b, &to, keep) }).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => return err(StatusCode::BAD_REQUEST, e),
                Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, e),
            };
            let _ = phpman::installed(&cfg.bin_dir("php"), None).iter().find(|i| i.id == name).map(|i| phpman::ensure_ini(&i.dir));
            let mut r = json!({ "ok": true, "id": name, "warning": warn });
            r["overview"] = serde_json::from_slice(&php_overview(&d).await.into_body().collect().await.map(|b| b.to_bytes()).unwrap_or_default()).unwrap_or_default();
            json_resp(StatusCode::OK, r)
        }
        (Method::POST, "/api/php/default") => {
            let a: IdIn = match serde_json::from_slice(&body) {
                Ok(a) => a,
                Err(e) => return err(StatusCode::BAD_REQUEST, e),
            };
            let Some(id) = a.id.filter(|i| phpman::valid_id(i)) else { return err(StatusCode::BAD_REQUEST, "bad id") };
            let cfg = d.config().await;
            if !phpman::installed(&cfg.bin_dir("php"), None).iter().any(|i| i.id == id) {
                return err(StatusCode::NOT_FOUND, "that PHP is not installed");
            }
            match d.mutate(|c| { c.default_php = Some(id.clone()); Ok(()) }).await {
                Ok(()) => php_overview(&d).await,
                Err(e) => err(StatusCode::BAD_REQUEST, e),
            }
        }
        (Method::GET, "/api/php/defaults") => json_resp(StatusCode::OK, json!({ "defaults": phpman::load_defaults(), "built_in": phpman::BUILT_IN_DEFAULTS.iter().cloned().collect::<std::collections::BTreeMap<_, _>>() })),
        (Method::PUT, "/api/php/defaults") => {
            let v: std::collections::BTreeMap<String, String> = match serde_json::from_slice::<serde_json::Value>(&body).ok().and_then(|v| serde_json::from_value(v["settings"].clone()).ok()) {
                Some(m) => m,
                None => return err(StatusCode::BAD_REQUEST, "settings{key:value} required"),
            };
            match phpman::save_defaults(&v) {
                Ok(()) => json_resp(StatusCode::OK, json!({ "defaults": phpman::load_defaults() })),
                Err(e) => err(StatusCode::BAD_REQUEST, e),
            }
        }
        (m, p) if p.starts_with("/api/php/") => php_item(&d, m, p, &body).await,
        (Method::POST, "/api/shutdown") => {
            // Graceful stop (used by the app before an update): replies first, then run() tears everything down.
            d.shutdown.notify_one();
            json_resp(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::POST, "/api/reload") => {
            d.reconcile().await;
            json_resp(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::POST, "/api/sites") => {
            let a: AddSite = match serde_json::from_slice(&body) {
                Ok(a) => a,
                Err(e) => return err(StatusCode::BAD_REQUEST, e),
            };
            let domain = a.domain;
            let cfg = d.config().await;
            let host = match rustamp_core::normalize_domain(&domain) {
                Ok(h) => h,
                Err(e) => return err(StatusCode::BAD_REQUEST, e),
            };
            // No folder given → <root>/www/<name>, created on demand with a tiny placeholder page.
            let mut created_root: Option<PathBuf> = None;
            let mut root = a.root;
            if matches!(a.kind.as_str(), "static" | "php" | "app") && root.is_none() {
                let r = cfg.www_dir().join(rustamp_core::strip_tld(&host));
                if let Err(e) = std::fs::create_dir_all(&r) {
                    return err(StatusCode::BAD_REQUEST, format!("cannot create {}: {e}", r.display()));
                }
                let empty = std::fs::read_dir(&r).map(|mut i| i.next().is_none()).unwrap_or(false);
                if empty {
                    let (file, text) = if a.kind == "app" {
                        ("README.txt", format!("Put your app here. RUSTAMP starts it for {host} and sets the PORT environment variable.\n"))
                    } else if a.kind == "php" {
                        ("index.php", format!("<?php echo '<h1>{host}</h1><p>PHP ' . PHP_VERSION . ' is running on RUSTAMP Server.</p>';\n"))
                    } else {
                        ("index.html", format!("<!doctype html><meta charset=utf-8><title>{host}</title><h1>{host}</h1><p>Static site served by RUSTAMP Server.</p>\n"))
                    };
                    let _ = std::fs::write(r.join(file), text);
                }
                created_root = Some(r.clone());
                root = Some(r);
            }
            let kind = match (a.kind.as_str(), root, a.php_dir, a.port) {
                ("static", Some(root), _, _) => SiteKind::Static { root },
                ("app", Some(root), _, port) => {
                    let rt = a.runtime.as_deref().unwrap_or("");
                    let Some(k) = stack::kind(rt).filter(|k| matches!(k.id, "nodejs" | "python")) else { return err(StatusCode::BAD_REQUEST, "runtime must be nodejs or python") };
                    let def = cfg.defaults.get(k.id).map(String::as_str);
                    let Some(item) = stack::installed(&cfg.bin_dir(k.id), k, def).into_iter().find(|i| i.is_default) else {
                        return err(StatusCode::BAD_REQUEST, format!("no {} installed yet: download one on its page first", k.id));
                    };
                    let port = port.unwrap_or_else(|| php::free_ports(1)[0]);
                    let cmd = match a.cmd.filter(|c| !c.trim().is_empty()) {
                        Some(c) => c,
                        None => match apps::detect(&root, k.id, port) {
                            Some(c) => c,
                            None => return err(StatusCode::BAD_REQUEST, "could not guess how to start this project: give a start command"),
                        },
                    };
                    SiteKind::App { root, runtime: k.id.to_string(), runtime_dir: item.exe.parent().map(|p| p.to_path_buf()), cmd, port }
                }
                ("php", Some(root), php_dir, _) => {
                    // Laravel / Symfony style projects serve from public/.
                    let root = if root.join("artisan").is_file() && root.join("public").join("index.php").is_file() { root.join("public") } else { root };
                    let php_dir = match php_dir {
                        Some(p) => p,
                        None => match phpman::preferred(&phpman::installed(&cfg.bin_dir("php"), cfg.default_php.as_deref())) {
                            Some(i) => i.dir.clone(),
                            None => return err(StatusCode::BAD_REQUEST, "no PHP installed yet: open the PHP page and download a version first"),
                        },
                    };
                    SiteKind::Php { root, php_dir }
                }
                ("proxy", _, _, Some(port)) => SiteKind::Proxy { port },
                _ => return err(StatusCode::BAD_REQUEST, "kind must be static{root?} | php{root?,php_dir?} | proxy{port} | app{root?,runtime,cmd?}"),
            };
            match d.mutate(|c| c.add_site(&domain, kind).map(|_| ())).await {
                Ok(()) => json_resp(StatusCode::CREATED, json!({ "ok": true, "domain": host, "root": created_root })),
                Err(e @ rustamp_core::Error::Duplicate(_)) => err(StatusCode::CONFLICT, e),
                Err(e) => err(StatusCode::BAD_REQUEST, e),
            }
        }
        (Method::GET, p) if p.starts_with("/api/sites/") && p.ends_with("/wp-users") => {
            let domain = p.trim_start_matches("/api/sites/").trim_end_matches("/wp-users");
            let cfg = d.config().await;
            let Some(root) = php_site_root(&cfg, domain) else { return err(StatusCode::NOT_FOUND, "no such PHP site") };
            let (Some(db), Some(prefix)) = (detect_database(&root), wpman::table_prefix(&root)) else { return err(StatusCode::BAD_REQUEST, "this site has no wp-config.php with a database: is WordPress installed?") };
            let g = d.db.lock().await;
            let Some(r) = g.as_ref() else { return err(StatusCode::CONFLICT, "the database server is not running") };
            match r.sql(&wpman::admins_sql(&db, &prefix)).await {
                Ok(out) => {
                    let users: Vec<_> = wpman::parse_admins(&out).into_iter().map(|(id, login, email)| json!({ "id": id, "login": login, "email": email })).collect();
                    json_resp(StatusCode::OK, json!({ "users": users }))
                }
                Err(x) => err(StatusCode::BAD_GATEWAY, format!("cannot read the users of {db}: {x}")),
            }
        }
        (Method::POST, p) if p.starts_with("/api/sites/") && p.ends_with("/wp-login") => {
            let domain = p.trim_start_matches("/api/sites/").trim_end_matches("/wp-login");
            let cfg = d.config().await;
            let Some(root) = php_site_root(&cfg, domain) else { return err(StatusCode::NOT_FOUND, "no such PHP site") };
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let Some(user) = v["user"].as_u64() else { return err(StatusCode::BAD_REQUEST, "user required") };
            match wpman::write_login_page(&root, user) {
                Ok(name) => {
                    let base = if cfg.https_port == 443 { format!("https://{domain}") } else { format!("https://{domain}:{}", cfg.https_port) };
                    json_resp(StatusCode::OK, json!({ "url": format!("{base}/{name}") }))
                }
                Err(x) => err(StatusCode::BAD_GATEWAY, x),
            }
        }
        (Method::POST, p) if p.starts_with("/api/sites/") && p.ends_with("/server") => {
            let domain = p.trim_start_matches("/api/sites/").trim_end_matches("/server").to_string();
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let server = v["server"].as_str().map(String::from);
            match d.mutate(|c| c.set_server(&domain, server.as_deref())).await {
                Ok(()) => json_resp(StatusCode::OK, json!({ "ok": true })),
                Err(e @ rustamp_core::Error::NotFound(_)) => err(StatusCode::NOT_FOUND, e),
                Err(e) => err(StatusCode::BAD_REQUEST, e),
            }
        }
        (Method::DELETE, p) if p.starts_with("/api/sites/") => {
            let domain = p.trim_start_matches("/api/sites/").to_string();
            match d.mutate(|c| c.remove_site(&domain)).await {
                Ok(()) => json_resp(StatusCode::OK, json!({ "ok": true })),
                Err(e @ rustamp_core::Error::NotFound(_)) => err(StatusCode::NOT_FOUND, e),
                Err(e) => err(StatusCode::BAD_REQUEST, e),
            }
        }
        _ => err(StatusCode::NOT_FOUND, "no such endpoint"),
    }
}

async fn status(d: &Arc<Daemon>) -> Resp {
    let cfg = d.config().await;
    let running = d.running_hosts();
    let errors = d.errors().await;
    let sites: Vec<SiteView> = cfg
        .sites
        .iter()
        .map(|s: &Site| {
            let runtime = if let SiteKind::App { runtime, .. } = &s.kind { Some(runtime.as_str()) } else { None };
            let (kind, root, php_dir, port) = match &s.kind {
                SiteKind::Static { root } => ("static", Some(root.clone()), None, None),
                SiteKind::Php { root, php_dir } => ("php", Some(root.clone()), Some(php_dir.clone()), None),
                SiteKind::Proxy { port } => ("proxy", None, None, Some(*port)),
                SiteKind::App { root, port, .. } => ("app", Some(root.clone()), None, Some(*port)),
            };
            let app = detect_app(kind, root.as_deref(), runtime);
            let database = root.as_deref().and_then(detect_database);
            SiteView {
                app,
                database,
                url: if cfg.https_port == 443 { format!("https://{}", s.domain) } else { format!("https://{}:{}", s.domain, cfg.https_port) },
                running: running.contains(&s.domain),
                error: errors.get(&s.domain).cloned(),
                domain: s.domain.clone(),
                kind,
                root,
                php_dir,
                port,
                server: s.server.clone(),
            }
        })
        .collect();
    json_resp(
        StatusCode::OK,
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "api": rustamp_core::control::API_LEVEL,
            "uptime_secs": d.started.elapsed().as_secs(),
            "http_port": cfg.http_port,
            "https_port": cfg.https_port,
            "control_port": cfg.control_port,
            "ca_path": d.ca_pem_path(),
            "data_dir": d.dir,
            "sites": sites,
        }),
    )
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn settings(d: &Arc<Daemon>) -> Resp {
    let c = d.config().await;
    json_resp(
        StatusCode::OK,
        json!({
            "data_root": c.root(),
            "http_port": c.http_port,
            "https_port": c.https_port,
            "db_port": c.db_port,
            "default_root": rustamp_core::default_root(),
            "default_php": c.default_php,
            "bin": { "php": c.bin_dir("php"), "nodejs": c.bin_dir("nodejs"), "python": c.bin_dir("python") },
            "www": c.www_dir(),
        }),
    )
}

async fn php_overview(d: &Arc<Daemon>) -> Resp {
    let c = d.config().await;
    let _ = c.ensure_layout(); // best effort: the folder the user is told to drop builds into must exist
    let installed = phpman::installed(&c.bin_dir("php"), c.default_php.as_deref());
    let preferred = phpman::preferred(&installed).map(|i| i.id.clone());
    let downloads: Vec<phpman::Job> = d.downloads.lock().unwrap().values().filter(|j| j.id.starts_with("php")).cloned().collect();
    json_resp(
        StatusCode::OK,
        json!({
            "root": c.root(),
            "www": c.www_dir(),
            "folder": c.bin_dir("php"),
            "default": preferred,
            "installed": installed,
            "external": php::discover(&[]),
            "downloads": downloads,
        }),
    )
}

async fn cached_releases(d: &Arc<Daemon>) -> Result<Vec<phpman::Release>, String> {
    {
        let g = d.releases.lock().await;
        if let Some((t, l)) = g.as_ref() {
            if t.elapsed() < std::time::Duration::from_secs(600) {
                return Ok(l.clone());
            }
        }
    }
    let l = phpman::fetch_releases().await?;
    *d.releases.lock().await = Some((std::time::Instant::now(), l.clone()));
    Ok(l)
}

async fn stack_releases(d: &Arc<Daemon>, k: &'static stack::Kind) -> Result<Vec<stack::Release>, String> {
    if !stack::can_download(k) {
        return Err("downloads for this runtime are not available yet".into());
    }
    if let Some((t, l)) = d.stack_releases.lock().await.get(k.id) {
        if t.elapsed() < std::time::Duration::from_secs(600) {
            return Ok(l.clone());
        }
    }
    let l = stack::fetch_releases(k).await?;
    d.stack_releases.lock().await.insert(k.id, (std::time::Instant::now(), l.clone()));
    Ok(l)
}

async fn php_releases(d: &Arc<Daemon>) -> Resp {
    let list = match cached_releases(d).await {
        Ok(l) => l,
        Err(e) => return err(StatusCode::BAD_GATEWAY, e),
    };
    let c = d.config().await;
    let have: Vec<String> = phpman::installed(&c.bin_dir("php"), None).into_iter().map(|i| i.id).collect();
    let rows: Vec<_> = list.iter().map(|r| json!({ "version": r.version, "branch": r.branch, "id": r.id, "size": r.size, "installed": have.contains(&r.id) })).collect();
    json_resp(StatusCode::OK, json!({ "releases": rows }))
}

/// `/api/php/<id>/{ini|extensions|settings}`: everything stays inside the chosen build's folder.
async fn php_item(d: &Arc<Daemon>, method: Method, path: &str, body: &[u8]) -> Resp {
    let rest = path.trim_start_matches("/api/php/");
    let Some((id, what)) = rest.split_once('/') else { return err(StatusCode::NOT_FOUND, "no such endpoint") };
    if !phpman::valid_id(id) {
        return err(StatusCode::BAD_REQUEST, "bad id");
    }
    let c = d.config().await;
    let Some(inst) = phpman::installed(&c.bin_dir("php"), None).into_iter().find(|i| i.id == id) else {
        return err(StatusCode::NOT_FOUND, "that PHP is not installed");
    };
    let ini_path = match phpman::ensure_ini(&inst.dir) {
        Ok(p) => p,
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, format!("php.ini: {e}")),
    };
    let text = std::fs::read_to_string(&ini_path).unwrap_or_default();
    let write = |t: &str| std::fs::write(&ini_path, t).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, format!("cannot write php.ini: {e}")));
    match (method, what) {
        (Method::GET, "ini") => json_resp(StatusCode::OK, json!({ "path": ini_path, "content": text })),
        (Method::PUT, "ini") => {
            let v: serde_json::Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return err(StatusCode::BAD_REQUEST, e),
            };
            let Some(content) = v["content"].as_str() else { return err(StatusCode::BAD_REQUEST, "content required") };
            if let Err(r) = write(content) {
                return r;
            }
            json_resp(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::GET, "extensions") => json_resp(StatusCode::OK, json!({ "extensions": phpman::list_extensions(&inst.dir, &text) })),
        (Method::POST, "extensions") => {
            let a: ExtIn = match serde_json::from_slice(body) {
                Ok(a) => a,
                Err(e) => return err(StatusCode::BAD_REQUEST, e),
            };
            if !phpman::valid_id(&a.name) {
                return err(StatusCode::BAD_REQUEST, "bad extension name");
            }
            if let Err(r) = write(&phpman::set_extension(&text, &a.name, a.enabled)) {
                return r;
            }
            let text = std::fs::read_to_string(&ini_path).unwrap_or_default();
            json_resp(StatusCode::OK, json!({ "extensions": phpman::list_extensions(&inst.dir, &text) }))
        }
        (Method::GET, "settings") => {
            let vals: serde_json::Map<String, serde_json::Value> = phpman::QUICK_KEYS.iter().map(|k| (k.to_string(), json!(phpman::get_ini_value(&text, k)))).collect();
            json_resp(StatusCode::OK, json!({ "settings": vals }))
        }
        (Method::PUT, "settings") => {
            let v: std::collections::HashMap<String, String> = match serde_json::from_slice::<serde_json::Value>(body).ok().and_then(|v| serde_json::from_value(v["settings"].clone()).ok()) {
                Some(m) => m,
                None => return err(StatusCode::BAD_REQUEST, "settings{key:value} required"),
            };
            let mut t = text;
            for (k, val) in &v {
                if !phpman::QUICK_KEYS.contains(&k.as_str()) {
                    return err(StatusCode::BAD_REQUEST, format!("unknown setting {k}"));
                }
                if !phpman::safe_ini_value(val) {
                    return err(StatusCode::BAD_REQUEST, format!("invalid value for {k}"));
                }
                t = phpman::set_ini_key(&t, k, val);
            }
            if let Err(r) = write(&t) {
                return r;
            }
            json_resp(StatusCode::OK, json!({ "ok": true, "note": "restart sites (or edit and save any site) to apply" }))
        }
        _ => err(StatusCode::NOT_FOUND, "no such endpoint"),
    }
}

/// `/api/stack/<mysql|nginx|apache>` (GET: installed + found in Laragon/LocalWP) and `/api/stack/<kind>/import` (POST {build}).
async fn stack_api(d: &Arc<Daemon>, method: Method, path: &str, body: &[u8]) -> Resp {
    let rest = path.trim_start_matches("/api/stack/");
    let (kid, action) = rest.split_once('/').unwrap_or((rest, ""));
    let Some(k) = stack::kind(kid) else { return err(StatusCode::NOT_FOUND, "unknown runtime") };
    let cfg = d.config().await;
    let _ = cfg.ensure_layout();
    let downloads: Vec<phpman::Job> = d.downloads.lock().unwrap().values().filter(|j| j.id.starts_with(k.dl_prefix)).cloned().collect();
    let overview = |cfg: &rustamp_core::Config| json!({ "kind": k.id, "folder": cfg.bin_dir(k.id), "installed": stack::installed(&cfg.bin_dir(k.id), k, cfg.defaults.get(k.id).map(String::as_str)), "external": stack::discover(k), "downloads": downloads, "can_download": stack::can_download(k) });
    match (method, action) {
        (Method::GET, "") => json_resp(StatusCode::OK, overview(&cfg)),
        (Method::GET, "releases") => match stack_releases(d, k).await {
            Ok(list) => {
                let have: Vec<String> = stack::installed(&cfg.bin_dir(k.id), k, None).into_iter().map(|i| i.id).collect();
                let rows: Vec<_> = list.iter().map(|r| json!({ "version": r.version, "channel": r.channel, "id": r.id, "checksum": r.verifiable(), "size": r.size, "installed": have.contains(&r.id) })).collect();
                json_resp(StatusCode::OK, json!({ "releases": rows }))
            }
            Err(e) => err(StatusCode::BAD_GATEWAY, e),
        },
        (Method::POST, "default") => {
            let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
            let Some(id) = v["id"].as_str().filter(|i| phpman::valid_id(i)).map(String::from) else { return err(StatusCode::BAD_REQUEST, "bad id") };
            if !stack::installed(&cfg.bin_dir(k.id), k, None).iter().any(|i| i.id == id) {
                return err(StatusCode::NOT_FOUND, "that build is not installed");
            }
            match d.mutate(|c| { c.defaults.insert(k.id.to_string(), id.clone()); Ok(()) }).await {
                Ok(()) => json_resp(StatusCode::OK, overview(&d.config().await)),
                Err(e) => err(StatusCode::BAD_REQUEST, e),
            }
        }
        (Method::POST, "download") => {
            let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
            let Some(id) = v["id"].as_str() else { return err(StatusCode::BAD_REQUEST, "id required") };
            let list = match stack_releases(d, k).await {
                Ok(l) => l,
                Err(e) => return err(StatusCode::BAD_GATEWAY, e),
            };
            let Some(rel) = list.into_iter().find(|r| r.id == id) else { return err(StatusCode::NOT_FOUND, "that version is not in the official list") };
            tokio::spawn(stack::install(d.downloads.clone(), cfg.bin_dir(k.id), k, rel));
            json_resp(StatusCode::ACCEPTED, json!({ "ok": true, "id": id }))
        }
        (Method::POST, "import") => {
            let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
            let Some(want) = v["build"].as_str().map(PathBuf::from) else { return err(StatusCode::BAD_REQUEST, "build required") };
            let Some(found) = stack::discover(k).into_iter().find(|r| r.build == want) else { return err(StatusCode::NOT_FOUND, "that build was not found by the scan") };
            let (b, to, keep) = (found.build.clone(), cfg.bin_dir(k.id), v["copy"].as_bool().unwrap_or(false));
            match tokio::task::spawn_blocking(move || phpman::import_build(&b, &to, keep)).await {
                Ok(Ok((name, warning))) => json_resp(StatusCode::OK, json!({ "ok": true, "id": name, "warning": warning, "overview": overview(&cfg) })),
                Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
                Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
            }
        }
        _ => err(StatusCode::NOT_FOUND, "no such endpoint"),
    }
}

/// MySQL/MariaDB server control: GET /api/db, POST /api/db/start|stop|databases.
async fn db_api(d: &Arc<Daemon>, method: Method, path: &str, body: &[u8]) -> Resp {
    use crate::dbman;
    let cfg = d.config().await;
    let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let sub = path.trim_start_matches("/api/db").trim_matches('/');
    match (method, sub) {
        (Method::GET, "") => {
            let mut g = d.db.lock().await;
            if g.as_mut().map(|r| !r.alive()).unwrap_or(false) {
                *g = None; // it crashed or was stopped from outside
            }
            let engines: Vec<_> = dbman::engines(&cfg).iter().map(|e| json!({ "key": e.key(), "kind": e.kind, "id": e.item.id, "version": e.item.version, "is_default": e.item.is_default })).collect();
            let chosen = dbman::pick(&cfg, None).map(|e| e.key());
            match g.as_ref() {
                Some(r) => {
                    let dbs = r.databases().await.unwrap_or_default();
                    json_resp(StatusCode::OK, json!({ "running": true, "user": cfg.db_user, "pass_set": !cfg.db_pass.is_empty(), "engine": r.engine, "port": r.port, "data": r.data, "databases": dbs, "database_details": r.database_details().await.unwrap_or_default(), "engines": engines, "chosen": chosen }))
                }
                None => json_resp(StatusCode::OK, json!({ "running": false, "user": cfg.db_user, "pass_set": !cfg.db_pass.is_empty(), "port": cfg.db_port, "engines": engines, "chosen": chosen, "databases": [] })),
            }
        }
        (Method::POST, "start") => {
            let mut g = d.db.lock().await;
            if g.as_mut().map(|r| r.alive()).unwrap_or(false) {
                return json_resp(StatusCode::OK, json!({ "ok": true, "already": true }));
            }
            let Some(e) = dbman::pick(&cfg, v["engine"].as_str()) else { return err(StatusCode::NOT_FOUND, "no MySQL/MariaDB installed in bin") };
            if let Err(x) = cfg.ensure_layout() {
                return err(StatusCode::INTERNAL_SERVER_ERROR, x);
            }
            match dbman::start(&cfg, &e).await {
                Ok(r) => {
                    *g = Some(r);
                    drop(g);
                    let key = e.key();
                    let _ = d.mutate(|c| { c.db_engine = Some(key.clone()); Ok(()) }).await;
                    json_resp(StatusCode::OK, json!({ "ok": true, "engine": e.key() }))
                }
                Err(x) => err(StatusCode::BAD_GATEWAY, x),
            }
        }
        (Method::POST, "account") => {
            // mode "change" (default): change it on the running server and in the saved settings. mode "save": only the
            // saved settings, for when the server's account was changed from outside and RUSTAMP must catch up.
            let user = v["user"].as_str().unwrap_or("").trim().to_string();
            let pass = v["pass"].as_str().unwrap_or("").to_string();
            if let Err(e) = dbman::valid_user(&user).and_then(|_| dbman::valid_pass(&pass)) {
                return err(StatusCode::BAD_REQUEST, e);
            }
            if v["mode"].as_str() != Some("save") {
                let mut g = d.db.lock().await;
                if !g.as_mut().map(|r| r.alive()).unwrap_or(false) {
                    return err(StatusCode::CONFLICT, "start the database server first, then change the account");
                }
                let r = g.as_mut().unwrap();
                if let Err(e) = r.change_account(&user, &pass).await {
                    return err(StatusCode::BAD_GATEWAY, e);
                }
            } else if let Some(r) = d.db.lock().await.as_mut() {
                r.user = user.clone();
                r.pass = pass.clone();
            }
            let (u2, p2) = (user.clone(), pass.clone());
            if let Err(e) = d.mutate(|c| { c.db_user = u2; c.db_pass = p2; Ok(()) }).await {
                return err(StatusCode::INTERNAL_SERVER_ERROR, format!("the server has the new account but saving it failed: {e}"));
            }
            let sites = d.sync_account().await;
            json_resp(StatusCode::OK, json!({ "ok": true, "user": user, "pass_set": !pass.is_empty(), "wordpress_sites": sites }))
        }
        (Method::POST, "stop") => {
            let r = d.db.lock().await.take();
            if let Some(r) = r {
                r.stop().await;
            }
            json_resp(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::POST, "databases") => {
            let Some(name) = v["name"].as_str() else { return err(StatusCode::BAD_REQUEST, "name required") };
            if let Err(x) = dbman::valid_name(name) {
                return err(StatusCode::BAD_REQUEST, x);
            }
            let g = d.db.lock().await;
            let Some(r) = g.as_ref() else { return err(StatusCode::CONFLICT, "the database server is not running") };
            match r.create_database(name, v["collation"].as_str()).await {
                Ok(()) => json_resp(StatusCode::OK, json!({ "ok": true, "name": name })),
                Err(x) => err(StatusCode::BAD_GATEWAY, x),
            }
        }
        (Method::POST, "engine") => {
            // Remember which engine the database server starts with. The running server is not touched: stop it first.
            let Some(key) = v["engine"].as_str() else { return err(StatusCode::BAD_REQUEST, "engine required") };
            if !dbman::engines(&cfg).iter().any(|e| e.key() == key) {
                return err(StatusCode::NOT_FOUND, "that engine is not installed");
            }
            if d.db.lock().await.as_mut().map(|r| r.alive()).unwrap_or(false) {
                return err(StatusCode::CONFLICT, "stop the database server first, then switch its engine");
            }
            let key = key.to_string();
            match d.mutate(|c| { c.db_engine = Some(key.clone()); Ok(()) }).await {
                Ok(()) => json_resp(StatusCode::OK, json!({ "ok": true, "engine": key })),
                Err(x) => err(StatusCode::INTERNAL_SERVER_ERROR, x),
            }
        }
        (Method::POST, "databases/alter") | (Method::POST, "databases/drop") => {
            let Some(name) = v["name"].as_str() else { return err(StatusCode::BAD_REQUEST, "name required") };
            let g = d.db.lock().await;
            let Some(r) = g.as_ref() else { return err(StatusCode::CONFLICT, "the database server is not running") };
            let res = if sub == "databases/drop" { r.drop_database(name).await } else { r.alter_database(name, v["collation"].as_str().unwrap_or("")).await };
            match res {
                Ok(()) => json_resp(StatusCode::OK, json!({ "ok": true, "name": name })),
                Err(x) if x.contains("cannot be changed") || x.starts_with("collation") || x.starts_with("database name") => err(StatusCode::BAD_REQUEST, x),
                Err(x) => err(StatusCode::BAD_GATEWAY, x),
            }
        }
        _ => err(StatusCode::NOT_FOUND, "not found"),
    }
}

/// POST /api/wordpress/install {domain, title?, admin_user, admin_pass, admin_email}: needs a running DB server and an empty PHP site.
async fn wp_install_api(d: &Arc<Daemon>, body: &[u8]) -> Resp {
    use crate::{dbman, wpman};
    let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let cfg = d.config().await;
    let Some(domain) = v["domain"].as_str() else { return err(StatusCode::BAD_REQUEST, "domain required") };
    let Some(site) = cfg.site(domain) else { return err(StatusCode::NOT_FOUND, "no such site") };
    let SiteKind::Php { root, php_dir } = &site.kind else { return err(StatusCode::BAD_REQUEST, "WordPress needs a PHP site") };
    let user = v["admin_user"].as_str().unwrap_or("admin");
    let pass = v["admin_pass"].as_str().unwrap_or("");
    let email = v["admin_email"].as_str().unwrap_or("admin@example.local");
    let title = v["title"].as_str().filter(|t| !t.is_empty() && t.len() <= 120).unwrap_or(domain);
    if !wpman::clean_ident(user, 60) {
        return err(StatusCode::BAD_REQUEST, "admin_user: letters, digits . _ - only");
    }
    if pass.len() < 6 || pass.len() > 120 {
        return err(StatusCode::BAD_REQUEST, "admin_pass: 6-120 characters");
    }
    if !email.contains('@') || email.len() > 120 || email.chars().any(|c| c.is_whitespace()) {
        return err(StatusCode::BAD_REQUEST, "admin_email looks wrong");
    }
    if let Err(e) = wpman::folder_ready(root) {
        return err(StatusCode::CONFLICT, e);
    }
    let db_name = dbman::db_name_for_app(dbman::app_db_prefix("wordpress"), domain);
    {
        let mut g = d.db.lock().await;
        if !g.as_mut().map(|r| r.alive()).unwrap_or(false) {
            return err(StatusCode::CONFLICT, "start the database server first (MySQL page)");
        }
        if let Err(e) = wpman::prepare_db(g.as_ref().unwrap(), &db_name).await {
            return err(StatusCode::BAD_GATEWAY, e);
        }
    }
    let port = if cfg.https_port == 443 { String::new() } else { format!(":{}", cfg.https_port) };
    let o = wpman::Opts {
        domain: domain.to_string(),
        root: root.clone(),
        php_dir: php_dir.clone(),
        site_url: format!("https://{domain}{port}"),
        db_name: db_name.clone(),
        table_prefix: wpman::random_table_prefix(),
        db_host: format!("127.0.0.1:{}", cfg.db_port),
        db_user: cfg.db_user.clone(),
        db_pass: cfg.db_pass.clone(),
        title: title.to_string(),
        admin_user: user.to_string(),
        admin_pass: pass.to_string(),
        admin_email: email.to_string(),
    };
    let id = wpman::job_id(domain);
    let site_url = o.site_url.clone();
    tokio::spawn(wpman::install(d.downloads.clone(), o));
    json_resp(StatusCode::ACCEPTED, json!({ "ok": true, "id": id, "database": db_name, "admin_url": format!("{site_url}/wp-admin/") }))
}

/// GET /api/phpmyadmin: the database tools found in <root>/apps (re-scanned on every call): kind, version, address,
/// saved older versions, and the install/update jobs.
async fn pma_status(d: &Arc<Daemon>) -> Resp {
    use crate::{dbtools, toolman};
    d.refresh_tools().await;
    let cfg = d.config().await;
    let root = cfg.root();
    let tools = dbtools::scan(&root);
    let url = |scheme: &str, port: u16, default: u16, path: &str| format!("{scheme}://localhost{}{path}", if port == default { String::new() } else { format!(":{port}") });
    let list: Vec<serde_json::Value> = tools.iter().map(|t| json!({
        "name": t.name,
        "kind": t.kind,
        "label": toolman::label(t.kind),
        "managed": toolman::KINDS.contains(&t.kind) && t.name == t.kind,
        "site": toolman::home(t.kind),
        "version": dbtools::version_of(t),
        "folder": t.root,
        "url": url("http", cfg.http_port, 80, &dbtools::open_path(t, cfg.db_port, &cfg.db_user)),
        "https_url": url("https", cfg.https_port, 443, &format!("/{}/", t.name)),
        "saved": toolman::snapshots(&root, &t.name),
    })).collect();
    let jobs: Vec<phpman::Job> = d.downloads.lock().unwrap().values().filter(|j| j.id.starts_with("tool:")).cloned().collect();
    let missing: Vec<&str> = toolman::KINDS.iter().copied().filter(|k| !tools.iter().any(|t| t.name == *k)).collect();
    json_resp(StatusCode::OK, json!({
        "tools": list,
        "missing": missing,
        "apps_dir": root.join("apps"),
        "php": !phpman::installed(&cfg.bin_dir("php"), cfg.default_php.as_deref()).is_empty(),
        "jobs": jobs,
    }))
}

/// POST /api/tools/install|update {kind, version?}: download into <root>/apps/<kind>, keeping the old version for rollback.
async fn tool_install_api(d: &Arc<Daemon>, v: &serde_json::Value) -> Resp {
    use crate::toolman;
    let Some(kind) = v["kind"].as_str().filter(|k| toolman::KINDS.contains(k)).map(str::to_string) else { return err(StatusCode::BAD_REQUEST, "kind: phpmyadmin, adminer or adminneo") };
    let version = v["version"].as_str().map(str::to_string);
    let cfg = d.config().await;
    if phpman::installed(&cfg.bin_dir("php"), cfg.default_php.as_deref()).is_empty() {
        return err(StatusCode::BAD_REQUEST, "no PHP installed yet: open the PHP page and download a version first");
    }
    if let Err(e) = std::fs::create_dir_all(cfg.root().join("apps")) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, format!("cannot create the apps folder: {e}"));
    }
    if !toolman::begin(&d.downloads, &kind, &kind) {
        return err(StatusCode::CONFLICT, format!("{} is already being installed or updated", toolman::label(&kind)));
    }
    let d2 = d.clone();
    let k2 = kind.clone();
    tokio::spawn(async move {
        let root = cfg.root();
        let acc = toolman::Account { port: cfg.db_port, user: &cfg.db_user, pass: &cfg.db_pass };
        let res = toolman::install(&d2.downloads, &root, &k2, version.as_deref(), &acc).await;
        if res.is_ok() {
            d2.reconcile().await;
        }
        toolman::finish(&d2.downloads, &k2, res.map(|_| ()));
    });
    json_resp(StatusCode::ACCEPTED, json!({ "ok": true, "id": toolman::job_id(&kind) }))
}

/// POST /api/tools/check {name}: asks the tool's own website for the newest version.
async fn tool_check_api(d: &Arc<Daemon>, v: &serde_json::Value) -> Resp {
    use crate::{dbtools, toolman};
    let Some(kind) = v["kind"].as_str().filter(|k| toolman::KINDS.contains(k)) else { return err(StatusCode::BAD_REQUEST, "kind: phpmyadmin, adminer or adminneo") };
    let root = d.config().await.root();
    let installed = dbtools::scan(&root).into_iter().find(|t| t.name == kind).and_then(|t| dbtools::version_of(&t));
    match toolman::latest(kind).await {
        Ok(latest) => {
            let update = match &installed {
                Some(i) => toolman::older(i, &latest),
                None => true,
            };
            json_resp(StatusCode::OK, json!({ "kind": kind, "installed": installed, "latest": latest, "update": update, "site": toolman::home(kind) }))
        }
        Err(e) => err(StatusCode::BAD_GATEWAY, e),
    }
}

/// POST /api/tools/rollback {name, version}: brings back a saved version (the current one is saved in its place).
async fn tool_rollback_api(d: &Arc<Daemon>, v: &serde_json::Value) -> Resp {
    use crate::toolman;
    let (Some(name), Some(version)) = (v["name"].as_str().filter(|n| toolman::KINDS.contains(n)), v["version"].as_str()) else { return err(StatusCode::BAD_REQUEST, "name and version required") };
    let cfg = d.config().await;
    let job = toolman::job_id(name);
    if matches!(d.downloads.lock().unwrap().get(&job), Some(j) if !matches!(j.state, "done" | "error")) {
        return err(StatusCode::CONFLICT, "this tool is being installed or updated right now");
    }
    let acc = toolman::Account { port: cfg.db_port, user: &cfg.db_user, pass: &cfg.db_pass };
    match toolman::rollback(&cfg.root(), name, version, &acc) {
        Ok(()) => {
            d.reconcile().await;
            json_resp(StatusCode::OK, json!({ "ok": true }))
        }
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

#[cfg(test)]
mod detect_tests {
    #[test]
    fn finds_the_database_a_site_uses() {
        let d = std::env::temp_dir().join(format!("rustamp-det-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(super::detect_database(&d), None);
        std::fs::write(d.join(".env"), "APP_NAME=x\nDB_DATABASE=laravel_shop\n").unwrap();
        assert_eq!(super::detect_database(&d).as_deref(), Some("laravel_shop"));
        std::fs::write(d.join("wp-config.php"), "<?php\ndefine('DB_NAME', 'wp_shop');\n").unwrap();
        assert_eq!(super::detect_database(&d).as_deref(), Some("wp_shop"));
        assert_eq!(super::detect_app("php", Some(&d), None), "wordpress");
        let _ = std::fs::remove_dir_all(&d);
    }
}
