//! Tries an SMTP account the way a mail client would: connect, secure the line, log in. No message is sent.
//!
//! The answer is a list of steps (connect / encryption / login) with what happened in each, so the Mail page can show where a
//! wrong setting breaks and what to change. Passwords are never part of the answer or of what is logged.

use std::time::{Duration, Instant};

use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::{CertificateDer, ServerName};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpStream,
};
use tokio_rustls::TlsConnector;

use crate::mailman::Relay;

const T: Duration = Duration::from_secs(15);

pub struct Step {
    pub id: &'static str,
    pub ok: bool,
    pub detail: String,
    pub ms: u64,
}

pub struct Report {
    pub ok: bool,
    pub steps: Vec<Step>,
    /// What to try when something failed (empty when all is well).
    pub hint: String,
}

impl Report {
    pub fn json(&self, r: &Relay) -> Value {
        let error = self
            .steps
            .iter()
            .find(|s| !s.ok)
            .map(|s| s.detail.clone())
            .unwrap_or_default();
        json!({
            "ok": self.ok, "host": r.host, "port": r.port, "security": r.security, "auth": r.auth, "user": r.user,
            "steps": self.steps.iter().map(|s| json!({ "id": s.id, "ok": s.ok, "detail": s.detail, "ms": s.ms })).collect::<Vec<_>>(),
            "error": error, "hint": self.hint,
        })
    }
}

trait Rw: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Rw for T {}
type Io = Box<dyn Rw>;

struct Conn {
    r: BufReader<Io>,
}

impl Conn {
    fn new(io: Io) -> Self {
        Self {
            r: BufReader::new(io),
        }
    }

    /// One (possibly multi-line) reply: the code and the text of every line.
    async fn reply(&mut self) -> Result<(u16, Vec<String>), String> {
        let mut lines = vec![];
        loop {
            let mut l = String::new();
            let n = tokio::time::timeout(T, (&mut self.r).take(8192).read_line(&mut l))
                .await
                .map_err(|_| "the server stopped answering".to_string())?
                .map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("the server closed the connection".into());
            }
            let l = l.trim_end().to_string();
            let code: u16 = l
                .get(0..3)
                .and_then(|c| c.parse().ok())
                .ok_or_else(|| format!("unexpected answer: {l}"))?;
            let more = l.as_bytes().get(3) == Some(&b'-');
            lines.push(l.get(4..).unwrap_or("").to_string());
            if !more || lines.len() > 100 {
                return Ok((code, lines));
            }
        }
    }

    async fn send(&mut self, text: &str) -> Result<(), String> {
        let w = self.r.get_mut();
        tokio::time::timeout(T, async {
            w.write_all(format!("{text}\r\n").as_bytes()).await?;
            w.flush().await
        })
        .await
        .map_err(|_| "the server stopped answering".to_string())?
        .map_err(|e| e.to_string())
    }

    async fn cmd(&mut self, text: &str) -> Result<(u16, Vec<String>), String> {
        self.send(text).await?;
        self.reply().await
    }
}

pub fn b64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            A[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            A[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn roots(extra: &[CertificateDer<'static>]) -> RootCertStore {
    let mut s = RootCertStore::empty();
    for c in rustls_native_certs::load_native_certs().certs {
        let _ = s.add(c);
    }
    for c in extra {
        let _ = s.add(c.clone());
    }
    s
}

fn tls_version(v: Option<rustls::ProtocolVersion>) -> &'static str {
    match v {
        Some(rustls::ProtocolVersion::TLSv1_3) => "TLS 1.3",
        Some(rustls::ProtocolVersion::TLSv1_2) => "TLS 1.2",
        _ => "TLS",
    }
}

async fn handshake(
    io: Io,
    host: &str,
    extra: &[CertificateDer<'static>],
) -> Result<(Io, &'static str), String> {
    let cfg = ClientConfig::builder()
        .with_root_certificates(roots(extra))
        .with_no_client_auth();
    let name = ServerName::try_from(host.trim_matches(['[', ']']).to_string())
        .map_err(|_| format!("“{host}” is not a valid server name"))?;
    let tls = tokio::time::timeout(
        T,
        TlsConnector::from(std::sync::Arc::new(cfg)).connect(name, io),
    )
    .await
    .map_err(|_| rustamp_core::diag::diag("The secure handshake took too long", "the server did not complete TLS in time", "check the host and port, and that the port matches the security mode (465 = SSL, 587 = STARTTLS)"))?
    .map_err(|e| e.to_string())?;
    let v = tls_version(tls.get_ref().1.protocol_version());
    Ok((Box::new(tls), v))
}

fn cert_hint(e: &str) -> String {
    let l = e.to_ascii_lowercase();
    if l.contains("notvalidforname") || l.contains("not valid for name") {
        "The certificate belongs to a different server name. Check the server name (for Amazon SES it must include your region).".into()
    } else if l.contains("certificate") || l.contains("unknownissuer") || l.contains("invalid peer")
    {
        "Windows does not trust this server's certificate. On a company network a security proxy may be re-signing the connection; otherwise check the server name and the security type.".into()
    } else if l.contains("handshake")
        || l.contains("eof")
        || l.contains("corrupt")
        || l.contains("alert")
        || l.contains("protocol")
    {
        "The server did not speak TLS on this port. Port 465 uses “SSL/TLS”, ports 587 and 25 use “STARTTLS”.".into()
    } else {
        "Check the server name, the port and the security type.".into()
    }
}

fn connect_hint(e: &str) -> String {
    let l = e.to_ascii_lowercase();
    if l.contains("lookup")
        || l.contains("11001")
        || l.contains("no such host")
        || l.contains("not known")
        || l.contains("resolve")
    {
        "The server name was not found. Check it for typos and that you are online.".into()
    } else if l.contains("refused") || l.contains("10061") {
        "Nothing is listening on that port. Check the port and the security type (587 STARTTLS, 465 SSL/TLS).".into()
    } else {
        "Check the server name and port, and that your firewall or network allows outgoing mail: some networks block ports 25, 465 and 587.".into()
    }
}

fn auth_hint(host: &str, code: u16) -> String {
    let who = if host.contains("gmail") || host.contains("google") {
        " For Gmail use an App Password (2-step verification must be on), and the full address as the user name."
    } else if host.contains("brevo") || host.contains("sendinblue") {
        " For Brevo the user name is your account email and the password is an SMTP key (SMTP & API page), not your sign-in password."
    } else if host.contains("amazonaws") {
        " For Amazon SES use the SMTP credentials made in the SES console (not an IAM access key), in the same region as the server name."
    } else {
        ""
    };
    match code {
        534 | 535 | 454 | 530 => format!("The user name or password was refused.{who}"),
        _ => format!("The server did not accept the login.{who}"),
    }
}

fn caps_has(caps: &[String], word: &str) -> bool {
    caps.iter().any(|l| {
        l.split_whitespace()
            .next()
            .map(|w| w.eq_ignore_ascii_case(word))
            .unwrap_or(false)
    })
}

fn auth_mechs(caps: &[String]) -> Vec<String> {
    let mut m = vec![];
    for l in caps {
        let mut w = l
            .split(|c: char| c.is_whitespace() || c == '=')
            .filter(|x| !x.is_empty());
        if w.next()
            .map(|x| x.eq_ignore_ascii_case("AUTH"))
            .unwrap_or(false)
        {
            m.extend(w.map(|x| x.to_ascii_uppercase()));
        }
    }
    m
}

struct Log {
    steps: Vec<Step>,
    t: Instant,
}

impl Log {
    fn ok(&mut self, id: &'static str, detail: impl Into<String>) {
        self.steps.push(Step {
            id,
            ok: true,
            detail: detail.into(),
            ms: self.t.elapsed().as_millis() as u64,
        });
        self.t = Instant::now();
    }
    fn bad(
        &mut self,
        id: &'static str,
        detail: impl Into<String>,
        hint: impl Into<String>,
    ) -> String {
        self.steps.push(Step {
            id,
            ok: false,
            detail: detail.into(),
            ms: self.t.elapsed().as_millis() as u64,
        });
        hint.into()
    }
}

/// Tries the account. `pass` is the plain password (empty when the login needs none). `extra` adds trusted roots (tests).
pub async fn run(r: &Relay, pass: &str, extra: &[CertificateDer<'static>]) -> Report {
    let mut log = Log {
        steps: vec![],
        t: Instant::now(),
    };
    let hint = go(r, pass, extra, &mut log).await.err().unwrap_or_default();
    Report {
        ok: log.steps.iter().all(|s| s.ok),
        steps: log.steps,
        hint,
    }
}

async fn go(
    r: &Relay,
    pass: &str,
    extra: &[CertificateDer<'static>],
    log: &mut Log,
) -> Result<(), String> {
    let host = r.host.trim_matches(['[', ']']);
    let addr = format!("{}:{}", r.host, r.port);
    let tcp = match tokio::time::timeout(T, TcpStream::connect((host, r.port))).await {
        Err(_) => {
            return Err(log.bad(
                "connect",
                format!("no answer from {addr} within 15 seconds"),
                connect_hint("timeout"),
            ));
        }
        Ok(Err(e)) => {
            return Err(log.bad(
                "connect",
                format!("could not connect to {addr}: {e}"),
                connect_hint(&e.to_string()),
            ));
        }
        Ok(Ok(s)) => s,
    };
    let _ = tcp.set_nodelay(true);
    let mut conn = Conn::new(Box::new(tcp));
    let implicit = r.security == "tls";
    if implicit {
        log.ok("connect", format!("Reached {addr}"));
        let io = conn.r.into_inner();
        match handshake(io, &r.host, extra).await {
            Ok((io, v)) => {
                conn = Conn::new(io);
                log.ok(
                    "secure",
                    format!("Encrypted with {v}; the server's certificate is trusted"),
                );
            }
            Err(e) => {
                return Err(log.bad(
                    "secure",
                    format!("secure connection failed: {e}"),
                    cert_hint(&e),
                ));
            }
        }
    }
    match conn.reply().await {
        Ok((220, l)) => {
            if implicit {
                log.t = Instant::now();
            } else {
                log.ok(
                    "connect",
                    format!(
                        "Reached {addr}: {}",
                        l.first().map(|s| s.as_str()).unwrap_or("")
                    ),
                );
            }
        }
        Ok((c, l)) => {
            let id = if implicit { "secure" } else { "connect" };
            return Err(log.bad(
                id,
                format!("the server refused the connection: {c} {}", l.join(" ")),
                "The server did not greet us. Check that this is an SMTP port.",
            ));
        }
        Err(e) => {
            return Err(log.bad(
                if implicit { "secure" } else { "connect" },
                e,
                connect_hint("timeout"),
            ));
        }
    }

    let mut caps = match conn.cmd("EHLO rustamp.local").await {
        Ok((250, l)) => l,
        Ok((c, l)) => {
            return Err(log.bad(
                "secure",
                format!("the server did not accept EHLO: {c} {}", l.join(" ")),
                "This does not look like a mail submission port.",
            ));
        }
        Err(e) => return Err(log.bad("secure", e, connect_hint("timeout"))),
    };

    if r.security == "starttls" {
        if !caps_has(&caps, "STARTTLS") {
            return Err(log.bad(
                "secure",
                "the server does not offer STARTTLS on this port",
                "Choose “SSL/TLS” for port 465, or check the port (587 usually offers STARTTLS).",
            ));
        }
        match conn.cmd("STARTTLS").await {
            Ok((220, _)) => {}
            Ok((c, l)) => {
                return Err(log.bad(
                    "secure",
                    format!("the server refused STARTTLS: {c} {}", l.join(" ")),
                    "Check the port and the security type.",
                ));
            }
            Err(e) => return Err(log.bad("secure", e, connect_hint("timeout"))),
        }
        match handshake(conn.r.into_inner(), &r.host, extra).await {
            Ok((io, v)) => {
                conn = Conn::new(io);
                log.ok(
                    "secure",
                    format!("Encrypted with {v} (STARTTLS); the server's certificate is trusted"),
                );
            }
            Err(e) => {
                return Err(log.bad(
                    "secure",
                    format!("secure connection failed: {e}"),
                    cert_hint(&e),
                ));
            }
        }
        caps = match conn.cmd("EHLO rustamp.local").await {
            Ok((250, l)) => l,
            Ok((c, l)) => {
                return Err(log.bad(
                    "secure",
                    format!(
                        "the server did not accept EHLO after STARTTLS: {c} {}",
                        l.join(" ")
                    ),
                    "Check the security type.",
                ));
            }
            Err(e) => return Err(log.bad("secure", e, connect_hint("timeout"))),
        };
    } else if r.security == "none" {
        log.ok("secure", if r.auth == "none" { "Not encrypted (security: none)".to_string() } else { "Not encrypted: the password would travel in clear text. Use STARTTLS or SSL/TLS if the server allows it".to_string() });
    }

    if r.auth == "none" {
        log.ok("login", "No login is set, so none was tried");
        let _ = conn.send("QUIT").await;
        return Ok(());
    }
    let mechs = auth_mechs(&caps);
    let want = if r.auth == "login" { "LOGIN" } else { "PLAIN" };
    if mechs.is_empty() {
        let h = if r.security == "none" {
            "Most servers only offer login on an encrypted connection: choose STARTTLS or SSL/TLS."
        } else {
            "This server does not ask for a login on this port: set “No login”, or check the port."
        };
        return Err(log.bad("login", "the server does not offer a login", h));
    }
    if !mechs.iter().any(|m| m == want) {
        return Err(log.bad(
            "login",
            format!(
                "the server does not accept the “{want}” login; it offers {}",
                mechs.join(", ")
            ),
            format!(
                "Change “Login type” to one the server offers ({}).",
                mechs.join(", ")
            ),
        ));
    }
    let out = if want == "PLAIN" {
        conn.cmd(&format!(
            "AUTH PLAIN {}",
            b64(format!("\0{}\0{}", r.user, pass).as_bytes())
        ))
        .await
    } else {
        async {
            let (c, _) = conn.cmd("AUTH LOGIN").await?;
            if c != 334 {
                return Ok((
                    c,
                    vec!["the server did not ask for the user name".to_string()],
                ));
            }
            let (c, _) = conn.cmd(&b64(r.user.as_bytes())).await?;
            if c != 334 {
                return Ok((
                    c,
                    vec!["the server did not ask for the password".to_string()],
                ));
            }
            conn.cmd(&b64(pass.as_bytes())).await
        }
        .await
    };
    match out {
        Ok((235, _)) => {
            log.ok("login", format!("Signed in as {}", r.user));
            let _ = conn.send("QUIT").await;
            Ok(())
        }
        Ok((c, l)) => Err(log.bad(
            "login",
            format!("login refused: {c} {}", l.join(" ")),
            auth_hint(&r.host, c),
        )),
        Err(e) => Err(log.bad("login", e, connect_hint("timeout"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::net::TcpListener;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64(b"\0me@x.com\0pw"), "AG1lQHguY29tAHB3");
    }

    #[test]
    fn mechanisms_are_read_from_ehlo() {
        let caps: Vec<String> = ["smtp.x", "STARTTLS", "AUTH PLAIN LOGIN", "AUTH=CRAM-MD5"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(caps_has(&caps, "starttls"));
        assert_eq!(auth_mechs(&caps), ["PLAIN", "LOGIN", "CRAM-MD5"]);
    }

    struct One(Arc<rustls::sign::CertifiedKey>);
    impl std::fmt::Debug for One {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("One")
        }
    }
    impl rustls::server::ResolvesServerCert for One {
        fn resolve(
            &self,
            _: rustls::server::ClientHello<'_>,
        ) -> Option<Arc<rustls::sign::CertifiedKey>> {
            Some(self.0.clone())
        }
    }

    /// A tiny SMTP server: `tls` = implicit TLS, `starttls` = offers STARTTLS; accepts user `me` / password `good` only.
    async fn server(tls: bool, starttls: bool, ca: &rustamp_gateway::LocalCa) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let cfg = Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_cert_resolver(Arc::new(One(ca.issue("localhost")))),
        );
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = l.accept().await else {
                    return;
                };
                let cfg = cfg.clone();
                tokio::spawn(async move {
                    let mut io: Io = if tls {
                        match tokio_rustls::TlsAcceptor::from(cfg.clone())
                            .accept(sock)
                            .await
                        {
                            Ok(t) => Box::new(t),
                            Err(_) => return,
                        }
                    } else {
                        Box::new(sock)
                    };
                    let mut secured = tls;
                    let mut greeted = false;
                    loop {
                        if !greeted {
                            greeted = true;
                            io.write_all(b"220 test ESMTP\r\n").await.ok();
                        }
                        let mut r = BufReader::new(io);
                        let mut line = String::new();
                        if r.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        io = r.into_inner();
                        let l = line.trim().to_string();
                        let u = l.to_ascii_uppercase();
                        if u.starts_with("EHLO") {
                            let mut a = String::from("250-test\r\n");
                            if starttls && !secured {
                                a.push_str("250-STARTTLS\r\n");
                            }
                            if secured || !starttls {
                                a.push_str("250-AUTH PLAIN LOGIN\r\n");
                            }
                            a.push_str("250 8BITMIME\r\n");
                            io.write_all(a.as_bytes()).await.ok();
                        } else if u == "STARTTLS" {
                            io.write_all(b"220 go ahead\r\n").await.ok();
                            match tokio_rustls::TlsAcceptor::from(cfg.clone())
                                .accept(io)
                                .await
                            {
                                Ok(t) => io = Box::new(t),
                                Err(_) => return,
                            }
                            secured = true;
                        } else if u.starts_with("AUTH PLAIN ") {
                            let ok = l[11..] == b64(b"\0me\0good");
                            io.write_all(if ok {
                                b"235 ok\r\n".as_slice()
                            } else {
                                b"535 5.7.8 bad credentials\r\n".as_slice()
                            })
                            .await
                            .ok();
                        } else if u == "QUIT" {
                            io.write_all(b"221 bye\r\n").await.ok();
                            return;
                        } else {
                            io.write_all(b"502 no\r\n").await.ok();
                        }
                    }
                });
            }
        });
        port
    }

    fn relay(port: u16, security: &str, user: &str) -> Relay {
        Relay {
            mode: "off".into(),
            host: "localhost".into(),
            port,
            security: security.into(),
            auth: "plain".into(),
            user: user.into(),
            pass: String::new(),
            only: String::new(),
        }
    }

    #[tokio::test]
    async fn every_kind_of_account_is_told_apart() {
        let ca = rustamp_gateway::LocalCa::generate("local");
        let roots = [ca.cert_der.clone()];
        let ids = |r: &Report| {
            r.steps
                .iter()
                .map(|s| format!("{}{}", s.id, if s.ok { "+" } else { "-" }))
                .collect::<Vec<_>>()
                .join(" ")
        };

        // STARTTLS and implicit TLS: right and wrong passwords
        let st = server(false, true, &ca).await;
        let r = run(&relay(st, "starttls", "me"), "good", &roots).await;
        assert!(r.ok, "{}", ids(&r));
        assert_eq!(ids(&r), "connect+ secure+ login+");
        assert!(
            r.steps[1].detail.contains("STARTTLS"),
            "{}",
            r.steps[1].detail
        );
        let r = run(&relay(st, "starttls", "me"), "nope", &roots).await;
        assert!(!r.ok);
        assert_eq!(ids(&r), "connect+ secure+ login-");
        assert!(
            r.steps[2].detail.contains("535") && !r.steps[2].detail.contains("nope"),
            "{}",
            r.steps[2].detail
        );
        assert!(r.hint.contains("refused"), "{}", r.hint);
        let tl = server(true, false, &ca).await;
        let r = run(&relay(tl, "tls", "me"), "good", &roots).await;
        assert!(r.ok, "{}", ids(&r));
        assert_eq!(ids(&r), "connect+ secure+ login+");

        // the certificate is not trusted when its CA is unknown
        let r = run(&relay(st, "starttls", "me"), "good", &[]).await;
        assert!(!r.ok);
        assert_eq!(ids(&r), "connect+ secure-");
        assert!(
            r.hint.to_lowercase().contains("certificate")
                || r.hint.to_lowercase().contains("trust"),
            "{}",
            r.hint
        );

        // asking for STARTTLS where there is none / TLS where there is none
        let plain = server(false, false, &ca).await;
        let r = run(&relay(plain, "starttls", "me"), "good", &roots).await;
        assert_eq!(ids(&r), "connect+ secure-");
        assert!(r.steps[1].detail.contains("STARTTLS"));
        let r = run(&relay(plain, "tls", "me"), "good", &roots).await;
        assert_eq!(ids(&r), "connect+ secure-");

        // no encryption at all still logs in, with a warning in the step text
        let r = run(&relay(plain, "none", "me"), "good", &roots).await;
        assert!(r.ok, "{}", ids(&r));
        assert!(r.steps[1].detail.contains("Not encrypted"));

        // nothing listens there
        let free = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let r = run(&relay(free, "none", "me"), "good", &roots).await;
        assert_eq!(ids(&r), "connect-");
        assert!(!r.hint.is_empty());
    }
}
