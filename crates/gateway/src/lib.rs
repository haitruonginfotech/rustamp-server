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
    r.headers_mut().insert(hyper::header::CONTENT_TYPE, "text/plain; charset=utf-8".parse().unwrap());
    r
}
