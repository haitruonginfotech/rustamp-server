//! RUSTAMP gateway: one listener on HTTP/HTTPS, host-based routing to static, PHP (FastCGI) or proxy backends.

pub mod ca;
pub mod fastcgi;
pub mod handlers;
pub mod router;
pub mod server;

pub use ca::LocalCa;
pub use fastcgi::FcgiPool;
pub use router::{Backend, Mount, Router, is_local_host};
pub use server::{serve_http_redirect, serve_https, tls_config};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::{Response, StatusCode};

pub type Body = BoxBody<Bytes, hyper::Error>;

pub(crate) fn full(status: StatusCode, body: impl Into<Bytes>) -> Response<Body> {
    let mut r = Response::new(Full::new(body.into()).map_err(|e| match e {}).boxed());
    *r.status_mut() = status;
    r
}

pub(crate) fn text(status: StatusCode, msg: &str) -> Response<Body> {
    let mut r = full(status, msg.to_string());
    r.headers_mut().insert(
        hyper::header::CONTENT_TYPE,
        "text/plain; charset=utf-8".parse().unwrap(),
    );
    r
}

/// Shown while the stack is still starting (database, PHP, mail): reloads itself until everything is up.
pub(crate) fn starting_page() -> Response<Body> {
    const HTML: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"2\"><title>RUSTAMP is starting</title>\
<style>body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0f14;color:#e8edf2;font:16px system-ui,sans-serif}\
main{text-align:center;padding:24px}h1{font-size:22px;margin:0 0 8px}p{margin:4px 0;color:#9aa7b4}\
i{display:inline-block;width:28px;height:28px;border:3px solid #2a3440;border-top-color:#e6f51b;border-radius:50%;animation:s 1s linear infinite;margin-bottom:16px}\
@keyframes s{to{transform:rotate(360deg)}}</style></head><body><main><i></i><h1>RUSTAMP is starting your services&hellip;</h1>\
<p>The web server, PHP and database are coming up. This page reloads by itself.</p>\
<p>RUSTAMP đang khởi động các dịch vụ. Trang sẽ tự tải lại.</p></main></body></html>";
    let mut r = full(StatusCode::SERVICE_UNAVAILABLE, HTML);
    r.headers_mut().insert(
        hyper::header::CONTENT_TYPE,
        "text/html; charset=utf-8".parse().unwrap(),
    );
    r.headers_mut()
        .insert(hyper::header::RETRY_AFTER, "2".parse().unwrap());
    r.headers_mut()
        .insert(hyper::header::CACHE_CONTROL, "no-store".parse().unwrap());
    r
}
