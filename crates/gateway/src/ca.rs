use std::{fs, path::Path, sync::Arc};

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, GeneralSubtree, IsCa, Issuer,
    KeyPair, KeyUsagePurpose, NameConstraints,
};
use rustls::sign::CertifiedKey;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use time::{Duration, OffsetDateTime};

/// Local development CA, constrained to the `.local` (and legacy `.test`) DNS subtrees so a leaked key
/// cannot be used to impersonate public sites.
pub struct LocalCa {
    issuer: Issuer<'static, KeyPair>,
    pub cert_der: CertificateDer<'static>,
    pub cert_pem: String,
    key_pem: String,
}

fn ca_params(tld: &str, not_before: OffsetDateTime) -> CertificateParams {
    let mut p = CertificateParams::default();
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "RUSTAMP Local Development CA");
    dn.push(DnType::OrganizationName, "RUSTAMP Server");
    p.distinguished_name = dn;
    p.name_constraints = Some(NameConstraints {
        permitted_subtrees: {
            let mut v: Vec<String> = vec![
                tld.to_string(),
                "local".into(),
                "test".into(),
                "localhost".into(),
            ];
            v.dedup();
            v.sort();
            v.dedup();
            v.into_iter().map(GeneralSubtree::DnsName).collect()
        },
        excluded_subtrees: vec![],
    });
    p.not_before = not_before;
    p.not_after = not_before + Duration::days(3650);
    p
}

impl LocalCa {
    /// Generate a new CA. `tld` limits issuance (e.g. "test").
    pub fn generate(tld: &str) -> Self {
        let key = KeyPair::generate().expect("keygen");
        let key_pem = key.serialize_pem();
        let nb = OffsetDateTime::now_utc() - Duration::days(1);
        let params = ca_params(tld, nb);
        let cert = params.self_signed(&key).expect("self-sign");
        Self {
            cert_der: cert.der().clone(),
            cert_pem: cert.pem(),
            issuer: Issuer::new(params, key),
            key_pem,
        }
    }

    /// Load `ca.pem` + `ca.key` from `dir`, or create and save them.
    pub fn load_or_create(dir: &Path, tld: &str) -> std::io::Result<Self> {
        let (cp, kp) = (dir.join("ca.pem"), dir.join("ca.key"));
        // A CA made before `.local` support only allows `.test`: replace it once (old files kept as *.bak). The marker records the allowed names.
        let marker = dir.join("ca.names");
        let want = "local,localhost,test";
        if cp.exists()
            && kp.exists()
            && fs::read_to_string(&marker)
                .map(|m| m.trim() != want)
                .unwrap_or(true)
        {
            let _ = fs::rename(&cp, dir.join("ca.pem.bak"));
            let _ = fs::rename(&kp, dir.join("ca.key.bak"));
        }
        if cp.exists() && kp.exists() {
            let cert_pem = fs::read_to_string(&cp)?;
            let key_pem = fs::read_to_string(&kp)?;
            let key =
                KeyPair::from_pem(&key_pem).map_err(|e| std::io::Error::other(e.to_string()))?;
            // Parameters must match the stored certificate's subject; validity dates are taken from it.
            let cert_der = rustls_pemfile_der(&cert_pem)?;
            let params = ca_params(tld, OffsetDateTime::now_utc() - Duration::days(1));
            return Ok(Self {
                cert_der,
                cert_pem,
                issuer: Issuer::new(params, key),
                key_pem,
            });
        }
        fs::create_dir_all(dir)?;
        let ca = Self::generate(tld);
        fs::write(&cp, &ca.cert_pem)?;
        write_private(&kp, &ca.key_pem)?;
        fs::write(&marker, "local,localhost,test")?;
        Ok(ca)
    }

    pub fn key_pem(&self) -> &str {
        &self.key_pem
    }

    /// Issue a leaf certificate for `host` (valid ~2 years).
    pub fn issue(&self, host: &str) -> Arc<CertifiedKey> {
        let key = KeyPair::generate().expect("keygen");
        let mut params = CertificateParams::new(vec![host.to_string()]).expect("san");
        let now = OffsetDateTime::now_utc();
        params.not_before = now - Duration::days(1);
        params.not_after = now + Duration::days(730);
        let cert = params.signed_by(&key, &self.issuer).expect("sign");
        let pkcs8 = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
        let signer = rustls::crypto::ring::sign::any_supported_type(&pkcs8).expect("signer");
        Arc::new(CertifiedKey::new(vec![cert.der().clone()], signer))
    }
}

fn rustls_pemfile_der(pem: &str) -> std::io::Result<CertificateDer<'static>> {
    // Minimal PEM → DER for a single certificate (avoids an extra dependency).
    let body: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("");
    let der = base64_decode(&body).ok_or_else(|| std::io::Error::other("invalid ca.pem"))?;
    Ok(CertificateDer::from(der))
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\r' | b'\n' | b'\t' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(unix)]
fn write_private(p: &Path, s: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(p)?;
    f.write_all(s.as_bytes())
}

#[cfg(not(unix))]
fn write_private(p: &Path, s: &str) -> std::io::Result<()> {
    // Windows: the file lives under the per-user %APPDATA% directory (inherits user-only ACL by default).
    fs::write(p, s)
}
