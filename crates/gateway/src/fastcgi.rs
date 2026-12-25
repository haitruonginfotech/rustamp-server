//! Minimal FastCGI (responder role) client, enough for php-cgi.

use std::{
    net::SocketAddr,
    sync::atomic::{AtomicUsize, Ordering},
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

const VERSION: u8 = 1;
const BEGIN_REQUEST: u8 = 1;
const END_REQUEST: u8 = 3;
const PARAMS: u8 = 4;
const STDIN: u8 = 5;
const STDOUT: u8 = 6;
const STDERR: u8 = 7;
const REQUEST_ID: u16 = 1;

/// A set of php-cgi workers. php-cgi on Windows handles one request at a time per process,
/// so we spread requests over several workers (least in-flight first). This also avoids the
/// self-request deadlock (WordPress loopback calls) that a single worker would cause.
pub struct FcgiPool {
    addrs: Vec<SocketAddr>,
    inflight: Vec<AtomicUsize>,
}

pub struct Lease<'a> {
    pool: &'a FcgiPool,
    idx: usize,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.pool.inflight[self.idx].fetch_sub(1, Ordering::SeqCst);
    }
}

impl FcgiPool {
    pub fn new(addrs: Vec<SocketAddr>) -> Self {
        assert!(!addrs.is_empty());
        let inflight = addrs.iter().map(|_| AtomicUsize::new(0)).collect();
        Self { addrs, inflight }
    }

    pub fn addrs(&self) -> &[SocketAddr] {
        &self.addrs
    }

    fn lease(&self) -> (SocketAddr, Lease<'_>) {
        let idx = (0..self.addrs.len())
            .min_by_key(|i| self.inflight[*i].load(Ordering::SeqCst))
            .unwrap();
        self.inflight[idx].fetch_add(1, Ordering::SeqCst);
        (self.addrs[idx], Lease { pool: self, idx })
    }

    pub async fn request(
        &self,
        params: &[(String, String)],
        body: &[u8],
    ) -> std::io::Result<FcgiResponse> {
        let (addr, _lease) = self.lease();
        request(addr, params, body).await
    }
}

#[derive(Debug)]
pub struct FcgiResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn record(ty: u8, content: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + content.len());
    v.extend_from_slice(&[VERSION, ty]);
    v.extend_from_slice(&REQUEST_ID.to_be_bytes());
    v.extend_from_slice(&(content.len() as u16).to_be_bytes());
    v.extend_from_slice(&[0, 0]);
    v.extend_from_slice(content);
    v
}

fn push_len(out: &mut Vec<u8>, n: usize) {
    if n < 128 {
        out.push(n as u8);
    } else {
        out.extend_from_slice(&((n as u32) | 0x8000_0000).to_be_bytes());
    }
}

pub fn encode_params(params: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in params {
        push_len(&mut out, k.len());
        push_len(&mut out, v.len());
        out.extend_from_slice(k.as_bytes());
        out.extend_from_slice(v.as_bytes());
    }
    out
}

pub async fn request(
    addr: SocketAddr,
    params: &[(String, String)],
    body: &[u8],
) -> std::io::Result<FcgiResponse> {
    let mut s = TcpStream::connect(addr).await?;
    let mut begin = [0u8; 8];
    begin[1] = 1; // role = RESPONDER (0,1); flags = 0 (close after request)
    let mut out = record(BEGIN_REQUEST, &begin);
    for chunk in encode_params(params).chunks(65535) {
        out.extend(record(PARAMS, chunk));
    }
    out.extend(record(PARAMS, &[]));
    for chunk in body.chunks(65535) {
        out.extend(record(STDIN, chunk));
    }
    out.extend(record(STDIN, &[]));
    s.write_all(&out).await?;

    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    loop {
        let mut h = [0u8; 8];
        s.read_exact(&mut h).await?;
        let len = u16::from_be_bytes([h[4], h[5]]) as usize;
        let pad = h[6] as usize;
        let mut data = vec![0u8; len + pad];
        s.read_exact(&mut data).await?;
        data.truncate(len);
        match h[1] {
            STDOUT => stdout.extend(data),
            STDERR => stderr.extend(data),
            END_REQUEST => break,
            _ => {}
        }
    }
    Ok(parse_cgi(stdout, stderr))
}

/// Split CGI output into status, headers and body.
pub fn parse_cgi(out: Vec<u8>, stderr: Vec<u8>) -> FcgiResponse {
    let (sep, skip) = match find(&out, b"\r\n\r\n") {
        Some(i) => (Some(i), 4),
        None => (find(&out, b"\n\n"), 2),
    };
    let (head, body) = match sep {
        Some(i) => (out[..i].to_vec(), out[i + skip..].to_vec()),
        None => (Vec::new(), out),
    };
    let mut status = 200u16;
    let mut headers = Vec::new();
    for line in String::from_utf8_lossy(&head).lines() {
        if let Some((k, v)) = line.split_once(':') {
            let (k, v) = (k.trim(), v.trim());
            if k.eq_ignore_ascii_case("status") {
                status = v
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(200);
            } else {
                headers.push((k.to_string(), v.to_string()));
            }
        }
    }
    if status == 200
        && headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("location"))
    {
        status = 302;
    }
    FcgiResponse {
        status,
        headers,
        body,
        stderr,
    }
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cgi_parse() {
        let r = parse_cgi(
            b"Status: 404 Not Found\r\nContent-Type: text/html\r\n\r\nnope".to_vec(),
            vec![],
        );
        assert_eq!(r.status, 404);
        assert_eq!(r.body, b"nope");
        let r = parse_cgi(b"Location: /x\r\n\r\n".to_vec(), vec![]);
        assert_eq!(r.status, 302);
    }

    #[test]
    fn param_encoding_long_values() {
        let v = encode_params(&[("A".into(), "x".repeat(200))]);
        assert_eq!(v[0], 1);
        assert_eq!(&v[1..5], &(200u32 | 0x8000_0000).to_be_bytes());
    }
}
