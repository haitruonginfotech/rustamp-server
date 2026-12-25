//! Protects saved passwords for remote databases. On Windows the password is sealed with DPAPI (through PowerShell's
//! `ConvertFrom-SecureString`), so the blob in config.json only opens for the same Windows user on the same machine.
//! Elsewhere (development, tests) it is only hex-encoded: there is no per-user key store to lean on.

use std::process::Command;

const ENV: &str = "RUSTAMP_SECRET";

#[cfg(windows)]
fn ps(script: &str, input: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .env(ENV, input)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("cannot run PowerShell: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "PowerShell could not protect the password: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn protect(plain: &str) -> Result<String, String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    #[cfg(windows)]
    {
        let blob = ps(
            "ConvertTo-SecureString -String $env:RUSTAMP_SECRET -AsPlainText -Force | ConvertFrom-SecureString",
            plain,
        )?;
        if blob.is_empty() {
            return Err("PowerShell returned nothing".into());
        }
        Ok(format!("dpapi:{blob}"))
    }
    #[cfg(not(windows))]
    {
        let _ = (Command::new("true"), ENV);
        Ok(format!(
            "hex:{}",
            plain
                .bytes()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ))
    }
}

pub fn reveal(stored: &str) -> Result<String, String> {
    if stored.is_empty() {
        return Ok(String::new());
    }
    if let Some(h) = stored.strip_prefix("hex:") {
        let bytes: Option<Vec<u8>> = (0..h.len())
            .step_by(2)
            .map(|i| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()))
            .collect();
        return String::from_utf8(bytes.ok_or("saved password is damaged")?)
            .map_err(|e| e.to_string());
    }
    #[cfg(windows)]
    if let Some(b) = stored.strip_prefix("dpapi:") {
        return ps(
            "$s = ConvertTo-SecureString -String $env:RUSTAMP_SECRET; [Runtime.InteropServices.Marshal]::PtrToStringBSTR([Runtime.InteropServices.Marshal]::SecureStringToBSTR($s))",
            b,
        );
    }
    let _ = Command::new("true");
    Err("this saved password cannot be opened on this computer or by this user: save the connection again".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn round_trip() {
        let s = protect("p@ss wörd'\"").unwrap();
        assert!(!s.contains("wörd"));
        assert_eq!(reveal(&s).unwrap(), "p@ss wörd'\"");
        assert_eq!(protect("").unwrap(), "");
        assert!(reveal("dpapi:00").is_err());
    }
}
