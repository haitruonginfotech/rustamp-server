//! Request handlers: static files, PHP over FastCGI, reverse proxy.

use std::{
    net::SocketAddr,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::{
    Request, Response, StatusCode,
    body::Incoming,
    header::{self, HeaderName, HeaderValue},
};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

use crate::{Body, fastcgi::FcgiPool, full, text};

const MAX_PHP_BODY: usize = 256 * 1024 * 1024;

pub fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("txt") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml",
        Some("pdf") => "application/pdf",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("map") => "application/json",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Map a URL path onto `root`. Returns None for traversal attempts or paths escaping `root`.
pub fn resolve(root: &Path, url_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(url_path);
    if decoded.contains('\0') {
        return None;
    }
    let mut p = root.to_path_buf();
    for c in Path::new(decoded.trim_start_matches('/')).components() {
        match c {
            Component::Normal(x) => p.push(x),
            Component::CurDir => {}
            _ => return None, // `..`, drive prefixes, roots
        }
    }
    if let (Ok(cp), Ok(cr)) = (p.canonicalize(), root.canonicalize())
        && !cp.starts_with(&cr)
    {
        return None; // symlink/junction escape
    }
    Some(p)
}

pub async fn serve_static(root: &Path, req: &Request<Incoming>) -> Response<Body> {
    serve_static_at(root, req.uri().path(), req).await
}

/// Like `serve_static`, with the URL path (relative to `root`) given by the caller, for sites mounted under a prefix.
pub async fn serve_static_at(
    root: &Path,
    url_path: &str,
    req: &Request<Incoming>,
) -> Response<Body> {
    let method = req.method();
    if method != hyper::Method::GET && method != hyper::Method::HEAD {
        return text(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    let Some(mut p) = resolve(root, url_path) else {
        return text(StatusCode::FORBIDDEN, "forbidden");
    };
    if p.is_dir() {
        p = p.join("index.html");
    }
    match tokio::fs::read(&p).await {
        Ok(bytes) => {
            let mut r = full(StatusCode::OK, bytes);
            r.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime(&p)));
            r.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            r
        }
        Err(_) => text(StatusCode::NOT_FOUND, "not found"),
    }
}

/// Locate the PHP script for a URL path: returns (script file, script name, path_info).
fn locate_script(root: &Path, url_path: &str) -> Option<(PathBuf, String, String)> {
    let decoded = percent_decode(url_path);
    // Split at the first ".php" that ends a segment.
    let lower = decoded.to_ascii_lowercase();
    let mut search = 0;
    while let Some(i) = lower[search..].find(".php") {
        let end = search + i + 4;
        if end == lower.len() || lower.as_bytes()[end] == b'/' {
            let script_name = decoded[..end].to_string();
            let path_info = decoded[end..].to_string();
            let file = resolve(root, &script_name)?;
            return if file.is_file() {
                Some((file, script_name, path_info))
            } else {
                None
            };
        }
        search = end;
    }
    None
}

pub async fn serve_php(
    root: &Path,
    pool: &Arc<FcgiPool>,
    req: Request<Incoming>,
    peer: SocketAddr,
    host: &str,
    port: u16,
) -> Response<Body> {
    serve_php_at(root, pool, req, peer, host, port, "", "index.php", true).await
}

/// PHP served from `root` under the URL prefix `prefix` ("" = site root, "/phpmyadmin" = a mounted app); `index` is the folder default script.
/// `https` decides the HTTPS server variable PHP sees.
#[allow(clippy::too_many_arguments)]
pub async fn serve_php_at(
    root: &Path,
    pool: &Arc<FcgiPool>,
    req: Request<Incoming>,
    peer: SocketAddr,
    host: &str,
    port: u16,
    prefix: &str,
    index: &str,
    https: bool,
) -> Response<Body> {
    let full_path = req.uri().path().to_string();
    let uri_path = match full_path.strip_prefix(prefix) {
        Some("") => "/".to_string(),
        Some(r) => r.to_string(),
        None => return text(StatusCode::NOT_FOUND, "not found"),
    };
    let query = req.uri().query().unwrap_or("").to_string();
    // 1. explicit .php script
    let mut target = locate_script(root, &uri_path);
    // 2. existing static file or directory index
    if target.is_none() {
        if let Some(p) = resolve(root, &uri_path) {
            if p.is_file() {
                return serve_static_at(root, &uri_path, &req).await;
            }
            if p.is_dir() {
                let ip = p.join(index);
                if ip.is_file() {
                    let sn = format!("{}/{index}", uri_path.trim_end_matches('/'));
                    target = Some((ip, sn, String::new()));
                } else if p.join("index.html").is_file() {
                    return serve_static_at(root, &uri_path, &req).await;
                }
            }
        } else {
            return text(StatusCode::FORBIDDEN, "forbidden");
        }
    }
    // 3. front controller fallback (WordPress, Laravel public/, OpenCart ...)
    let (script, script_name, path_info) = match target {
        Some(t) => t,
        None => {
            let ip = root.join(index);
            if !ip.is_file() {
                return text(StatusCode::NOT_FOUND, "not found");
            }
            (ip, format!("/{index}"), uri_path.clone())
        }
    };

    let (mut parts, body) = req.into_parts();
    merge_cookies(&mut parts.headers);
    let body = match collect_limited(body, MAX_PHP_BODY).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let script_name = format!("{prefix}{script_name}");
    let mut params: Vec<(String, String)> = vec![
        ("GATEWAY_INTERFACE".into(), "CGI/1.1".into()),
        ("SERVER_SOFTWARE".into(), "RUSTAMP".into()),
        ("SERVER_PROTOCOL".into(), "HTTP/1.1".into()),
        ("SERVER_NAME".into(), host.into()),
        ("SERVER_PORT".into(), port.to_string()),
        ("REQUEST_METHOD".into(), parts.method.to_string()),
        (
            "REQUEST_URI".into(),
            parts
                .uri
                .path_and_query()
                .map(|p| p.as_str().to_string())
                .unwrap_or_default(),
        ),
        ("SCRIPT_NAME".into(), script_name),
        (
            "SCRIPT_FILENAME".into(),
            script.to_string_lossy().into_owned(),
        ),
        ("DOCUMENT_ROOT".into(), root.to_string_lossy().into_owned()),
        ("QUERY_STRING".into(), query),
        ("REMOTE_ADDR".into(), peer.ip().to_string()),
        ("REMOTE_PORT".into(), peer.port().to_string()),
        ("REDIRECT_STATUS".into(), "200".into()),
    ];
    if https {
        params.push(("HTTPS".into(), "on".into()));
    }
    if !path_info.is_empty() {
        params.push(("PATH_INFO".into(), path_info.clone()));
        params.push((
            "PATH_TRANSLATED".into(),
            format!("{}{}", root.display(), path_info),
        ));
    }
    params.push(("CONTENT_LENGTH".into(), body.len().to_string()));
    for (k, v) in parts.headers.iter() {
        let Ok(v) = v.to_str() else { continue };
        if k == header::CONTENT_TYPE {
            params.push(("CONTENT_TYPE".into(), v.into()));
        } else if k != header::CONTENT_LENGTH && k != header::PROXY_AUTHORIZATION {
            params.push((
                format!("HTTP_{}", k.as_str().to_ascii_uppercase().replace('-', "_")),
                v.into(),
            ));
        }
    }
    match pool.request(&params, &body).await {
        Ok(r) => {
            if !r.stderr.is_empty() {
                let msg = String::from_utf8_lossy(&r.stderr);
                let lower = msg.to_ascii_lowercase();
                let level = if lower.contains("fatal") || lower.contains("parse error") {
                    "error"
                } else if lower.contains("warning")
                    || lower.contains("deprecated")
                    || lower.contains("notice")
                {
                    "warn"
                } else {
                    "info"
                };
                rustamp_core::logs::push(level, "php", host, &msg);
            }
            let mut resp = full(
                StatusCode::from_u16(r.status).unwrap_or(StatusCode::OK),
                r.body,
            );
            for (k, v) in r.headers {
                if let (Ok(k), Ok(v)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(&v),
                ) {
                    resp.headers_mut().append(k, v);
                }
            }
            resp
        }
        Err(e) => {
            rustamp_core::logs::error("php", host, &format!("PHP worker unreachable ({e})"));
            text(
                StatusCode::BAD_GATEWAY,
                &format!("RUSTAMP: PHP worker unreachable ({e})"),
            )
        }
    }
}

async fn collect_limited(body: Incoming, limit: usize) -> Result<Bytes, Response<Body>> {
    use http_body_util::Limited;
    match Limited::new(body, limit).collect().await {
        Ok(c) => Ok(c.to_bytes()),
        Err(_) => Err(text(
            StatusCode::PAYLOAD_TOO_LARGE,
            "request body too large",
        )),
    }
}

/// HTTP/2 clients (Chrome) send every cookie as its own header field. HTTP/1 backends (Apache joins repeated headers with
/// ", ") and CGI/FastCGI (one HTTP_COOKIE) need a single `Cookie: a=1; b=2`, or PHP loses every cookie but the first.
pub(crate) fn merge_cookies(h: &mut hyper::HeaderMap) {
    if h.get_all(header::COOKIE).iter().count() < 2 {
        return;
    }
    let joined = h
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join("; ");
    if let Ok(v) = HeaderValue::from_str(&joined) {
        h.insert(header::COOKIE, v);
    }
}

const HOP: [&str; 8] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

pub async fn proxy(
    mut req: Request<Incoming>,
    backend: SocketAddr,
    host_hdr: &str,
    peer: SocketAddr,
) -> Response<Body> {
    let is_upgrade = req.headers().contains_key(header::UPGRADE);
    let client_upgrade = is_upgrade.then(|| hyper::upgrade::on(&mut req));
    let (mut parts, body) = req.into_parts();
    merge_cookies(&mut parts.headers);
    parts.uri = parts
        .uri
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/")
        .parse()
        .unwrap();
    parts.version = hyper::Version::HTTP_11;
    if !is_upgrade {
        for h in HOP {
            parts.headers.remove(h);
        }
    }
    let hv = HeaderValue::from_str(host_hdr).unwrap_or(HeaderValue::from_static(""));
    parts.headers.insert(header::HOST, hv.clone());
    parts
        .headers
        .insert(HeaderName::from_static("x-forwarded-host"), hv);
    parts.headers.insert(
        HeaderName::from_static("x-forwarded-proto"),
        HeaderValue::from_static("https"),
    );
    if let Ok(v) = HeaderValue::from_str(&peer.ip().to_string()) {
        parts
            .headers
            .insert(HeaderName::from_static("x-forwarded-for"), v);
    }
    let out = Request::from_parts(parts, body);

    let Ok(stream) = TcpStream::connect(backend).await else {
        return text(StatusCode::BAD_GATEWAY, "RUSTAMP: backend unreachable");
    };
    let Ok((mut sender, conn)) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await
    else {
        return text(StatusCode::BAD_GATEWAY, "RUSTAMP: backend handshake failed");
    };
    tokio::spawn(async move {
        let _ = conn.with_upgrades().await;
    });
    let mut res = match sender.send_request(out).await {
        Ok(r) => r,
        Err(e) => {
            rustamp_core::logs::error(
                "gateway",
                host_hdr
                    .rsplit_once(':')
                    .map(|(a, _)| a)
                    .unwrap_or(host_hdr),
                &format!("backend {backend} error: {e}"),
            );
            return text(
                StatusCode::BAD_GATEWAY,
                &format!(
                    "RUSTAMP: backend error ({e}). The backend at {backend} closed the connection or answered something that is not HTTP."
                ),
            );
        }
    };
    if res.status() == StatusCode::SWITCHING_PROTOCOLS {
        if let Some(cu) = client_upgrade {
            let bu = hyper::upgrade::on(&mut res);
            tokio::spawn(async move {
                if let (Ok(c), Ok(b)) = (cu.await, bu.await) {
                    let _ =
                        tokio::io::copy_bidirectional(&mut TokioIo::new(c), &mut TokioIo::new(b))
                            .await;
                }
            });
        }
        let (p, _) = res.into_parts();
        return Response::from_parts(p, Empty::<Bytes>::new().map_err(|e| match e {}).boxed());
    }
    let (mut p, b) = res.into_parts();
    for h in HOP {
        p.headers.remove(h);
    }
    Response::from_parts(p, b.boxed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h2_cookie_fields_become_one_line() {
        let mut h = hyper::HeaderMap::new();
        h.append(header::COOKIE, HeaderValue::from_static("a=1"));
        h.append(
            header::COOKIE,
            HeaderValue::from_static("wordpress_sec_x=tok"),
        );
        h.append(header::COOKIE, HeaderValue::from_static("b=2"));
        merge_cookies(&mut h);
        assert_eq!(h.get_all(header::COOKIE).iter().count(), 1);
        assert_eq!(
            h.get(header::COOKIE).unwrap(),
            "a=1; wordpress_sec_x=tok; b=2"
        );
        let mut one = hyper::HeaderMap::new();
        one.append(header::COOKIE, HeaderValue::from_static("x=y"));
        merge_cookies(&mut one);
        assert_eq!(one.get(header::COOKIE).unwrap(), "x=y");
    }

    #[test]
    fn traversal_blocked() {
        let root = std::env::temp_dir();
        assert!(resolve(&root, "/../etc/passwd").is_none());
        assert!(resolve(&root, "/%2e%2e/etc/passwd").is_none());
        assert!(resolve(&root, "/a/../../x").is_none());
        assert!(resolve(&root, "/ok/file.txt").is_some());
        assert!(resolve(&root, "/a%00b").is_none());
    }

    #[test]
    fn script_location() {
        let dir = std::env::temp_dir().join(format!("rustamp-gw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.php"), "<?php").unwrap();
        let (_, name, info) = locate_script(&dir, "/index.php/foo/bar").unwrap();
        assert_eq!(name, "/index.php");
        assert_eq!(info, "/foo/bar");
        assert!(locate_script(&dir, "/missing.php").is_none());
        assert!(locate_script(&dir, "/a.phpx").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
