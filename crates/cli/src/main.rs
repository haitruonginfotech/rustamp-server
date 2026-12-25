//! `rustamp` — command line client for rustampd plus a few local helpers (hosts, CA trust).

use std::{
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

mod mcp;

use serde_json::{Value, json};

const BEGIN: &str = "# BEGIN RUSTAMP (managed block, do not edit)";
const END: &str = "# END RUSTAMP";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

const HELP: &str = "rustamp — RUSTAMP Server CLI

USAGE
  rustamp status                         daemon state and sites
  rustamp add <name> --static <dir>      serve a folder as https://<name>.local
  rustamp add <name> --php <dir> [--php-dir <dir-with-php-cgi>]
  rustamp add <name> --proxy <port>      reverse proxy to 127.0.0.1:<port>
  rustamp remove <name>                  unregister a site (files are never deleted)
  rustamp doctor                         who holds the important ports
  rustamp php                            PHP runtimes found (read-only scan)
  rustamp reload                         re-apply config
  rustamp ca                             print the CA certificate path
  rustamp trust                          trust the CA for the current Windows user (certutil -user)
  rustamp mcp                            MCP server on stdio: lets AI assistants inspect and query the local databases and read site logs
  rustamp hosts [--check|--apply|--remove] print / check / write / remove the *.local / *.test lines in the hosts file (needs Administrator,
                                         or run `--grant` once so your user may write it without a prompt)
  rustamp hosts --grant [USER]           (Administrator, once) let USER edit the hosts file; --revoke undoes it
";

fn run(a: &[String]) -> Result<(), String> {
    let cmd = a.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "help" | "-h" | "--help" => {
            print!("{HELP}");
            Ok(())
        }
        "ca" => {
            println!("{}", ca_path().display());
            Ok(())
        }
        "trust" => trust(),
        "mcp" => mcp::serve(),
        "hosts" => hosts(&a[1..]),
        "status" | "list" => {
            let v = call("GET", "/api/status", None)?;
            println!(
                "rustampd {} — up {}s — HTTPS :{} HTTP :{}",
                v["version"].as_str().unwrap_or("?"),
                v["uptime_secs"],
                v["https_port"],
                v["http_port"]
            );
            let sites = v["sites"].as_array().cloned().unwrap_or_default();
            if sites.is_empty() {
                println!("(no sites yet — try: rustamp add mysite --static C:\\path\\to\\folder)");
            }
            for s in sites {
                let state = if s["running"] == true {
                    "running"
                } else {
                    "STOPPED"
                };
                let detail = s["root"]
                    .as_str()
                    .map(String::from)
                    .or(s["port"].as_u64().map(|p| format!("-> 127.0.0.1:{p}")))
                    .unwrap_or_default();
                println!(
                    "  {:<8} {:<7} {}  {}",
                    state,
                    s["kind"].as_str().unwrap_or(""),
                    s["url"].as_str().unwrap_or(""),
                    detail
                );
                if let Some(e) = s["error"].as_str() {
                    println!("           ! {e}");
                }
            }
            Ok(())
        }
        "doctor" => {
            let v = call("GET", "/api/doctor", None)?;
            for p in v["ports"].as_array().cloned().unwrap_or_default() {
                let holders: Vec<String> = p["holders"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|h| {
                        format!(
                            "{} (PID {}, {})",
                            h["process"].as_str().unwrap_or("?"),
                            h["pid"],
                            h["addr"].as_str().unwrap_or("?")
                        )
                    })
                    .collect();
                println!(
                    "  {:>5}  {:<14} {:<9} {}",
                    p["port"],
                    p["role"].as_str().unwrap_or(""),
                    p["status"].as_str().unwrap_or(""),
                    holders.join("; ")
                );
            }
            Ok(())
        }
        "php" => {
            let v = call("GET", "/api/php", None)?;
            for r in v["runtimes"].as_array().cloned().unwrap_or_default() {
                println!(
                    "  [{}] {}",
                    r["origin"].as_str().unwrap_or(""),
                    r["dir"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }
        "reload" => call("POST", "/api/reload", None).map(|_| println!("reloaded")),
        "remove" => {
            let name = a.get(1).ok_or("usage: rustamp remove <name>")?;
            let d = rustamp_core::normalize_domain(name).map_err(|e| e.to_string())?;
            call("DELETE", &format!("/api/sites/{d}"), None)
                .map(|_| println!("removed {d} (files untouched)"))
        }
        "add" => add(&a[1..]),
        other => Err(format!("unknown command `{other}`\n\n{HELP}")),
    }
}

fn flag<'a>(a: &'a [String], name: &str) -> Option<&'a str> {
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1))
        .map(String::as_str)
}

fn add(a: &[String]) -> Result<(), String> {
    let name = a
        .first()
        .filter(|n| !n.starts_with("--"))
        .ok_or("usage: rustamp add <name> --static <dir> | --php <dir> | --proxy <port>")?;
    let abs = |p: &str| -> Result<String, String> {
        std::fs::canonicalize(p)
            .map(|p| strip_unc(&p))
            .map_err(|e| format!("{p}: {e}"))
    };
    let body = if let Some(dir) = flag(a, "--static") {
        json!({ "domain": name, "kind": "static", "root": abs(dir)? })
    } else if let Some(dir) = flag(a, "--php") {
        let php_dir = match flag(a, "--php-dir") {
            Some(p) => abs(p)?,
            None => {
                let v = call("GET", "/api/php", None)?;
                let first = v["runtimes"]
                    .as_array()
                    .and_then(|r| r.first())
                    .and_then(|r| r["dir"].as_str())
                    .map(String::from);
                first.ok_or("no PHP runtime found automatically; pass --php-dir <folder containing php-cgi>")?
            }
        };
        println!("using PHP from {php_dir}");
        json!({ "domain": name, "kind": "php", "root": abs(dir)?, "php_dir": php_dir })
    } else if let Some(p) = flag(a, "--proxy") {
        json!({ "domain": name, "kind": "proxy", "port": p.parse::<u16>().map_err(|e| e.to_string())? })
    } else {
        return Err("choose one of --static, --php, --proxy".into());
    };
    call("POST", "/api/sites", Some(body))?;
    let d = rustamp_core::normalize_domain(name).map_err(|e| e.to_string())?;
    let cfg = rustamp_core::load(&rustamp_core::data_dir()).unwrap_or_default();
    if cfg.https_port == 443 {
        println!("added https://{d}");
    } else {
        println!("added https://{d}:{}", cfg.https_port);
    }
    println!(
        "next: `rustamp hosts --apply` (Administrator) so {d} resolves, and `rustamp trust` once for the CA"
    );
    Ok(())
}

/// `\\?\C:\x` → `C:\x` (canonicalize on Windows returns verbatim paths).
fn strip_unc(p: &Path) -> String {
    let s = p.to_string_lossy().into_owned();
    s.strip_prefix(r"\\?\").map(String::from).unwrap_or(s)
}

fn ca_path() -> PathBuf {
    rustamp_core::data_dir().join("ca").join("ca.pem")
}

fn trust() -> Result<(), String> {
    let p = ca_path();
    if !p.exists() {
        return Err("CA not created yet: start rustampd first".into());
    }
    if !cfg!(windows) {
        println!(
            "CA certificate: {}\nImport it into your OS/browser trust store manually (only Windows is automated for now).",
            p.display()
        );
        return Ok(());
    }
    println!(
        "Adding the RUSTAMP CA to the CURRENT USER trust store (Windows will show a security prompt)..."
    );
    let st = Command::new("certutil")
        .args(["-user", "-addstore", "Root"])
        .arg(&p)
        .status()
        .map_err(|e| e.to_string())?;
    if st.success() {
        println!("done. The CA is restricted to *.local (and legacy *.test) names.");
        Ok(())
    } else {
        Err("certutil failed".into())
    }
}

pub fn hosts_block(domains: &[String]) -> String {
    let mut s = format!("{BEGIN}\n");
    for d in domains {
        s.push_str(&format!("127.0.0.1 {d}\n::1 {d}\n"));
    }
    s.push_str(END);
    s.push('\n');
    s
}

/// Replace (or append, or with `block = None` remove) the managed block; everything else is preserved byte-for-byte.
pub fn replace_block(existing: &str, block: Option<&str>) -> String {
    let (before, after) = match (existing.find(BEGIN), existing.find(END)) {
        (Some(b), Some(e)) if e > b => {
            let end = e + END.len();
            let end = existing[end..]
                .strip_prefix("\r\n")
                .or(existing[end..].strip_prefix('\n'))
                .map(|r| existing.len() - r.len())
                .unwrap_or(end);
            (existing[..b].to_string(), existing[end..].to_string())
        }
        _ => {
            let mut b = existing.to_string();
            if !b.is_empty() && !b.ends_with('\n') {
                b.push('\n');
            }
            (b, String::new())
        }
    };
    format!("{before}{}{after}", block.unwrap_or(""))
}

/// True when the hosts file already carries exactly the managed block for `domains` (no block and no sites also counts).
pub fn hosts_up_to_date(existing: &str, domains: &[String]) -> bool {
    if domains.is_empty() && !existing.contains(BEGIN) {
        return true;
    }
    replace_block(existing, Some(&hosts_block(domains))).replace("\r\n", "\n")
        == existing.replace("\r\n", "\n")
}

fn hosts_path() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
            .join(r"System32\drivers\etc\hosts")
    } else {
        PathBuf::from("/etc/hosts")
    }
}

/// `--domains a,b` lets a caller that already knows the site list (the desktop app) pass it along, so an elevated run
/// does not depend on which Windows profile it happens to start in.
fn flag_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|x| x == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Give a user Modify rights on the hosts file only (not on the folder), so later updates need no UAC prompt.
fn hosts_access(p: &std::path::Path, user: &str, grant: bool) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("only needed on Windows; use sudo elsewhere".into());
    }
    let mut c = Command::new("icacls");
    c.arg(p);
    if grant {
        c.arg("/grant").arg(format!("{user}:(M)"));
    } else {
        c.arg("/remove").arg(user);
    }
    let out = c.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "icacls: {}",
            String::from_utf8_lossy(&out.stdout).trim()
        ))
    }
}

fn hosts(args: &[String]) -> Result<(), String> {
    let mode = args
        .first()
        .map(String::as_str)
        .filter(|m| *m != "--domains");
    let domains: Vec<String> = match flag_value(args, "--domains") {
        Some(l) => l
            .split(',')
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(String::from)
            .collect(),
        None => {
            let cfg = rustamp_core::load(&rustamp_core::data_dir()).map_err(|e| e.to_string())?;
            cfg.sites.iter().map(|s| s.domain.clone()).collect()
        }
    };
    let block = hosts_block(&domains);
    let p = hosts_path();
    match mode {
        None => {
            println!("# file: {}\n{block}", p.display());
            println!(
                "(run `rustamp hosts --apply` from an Administrator terminal to write these lines)"
            );
            Ok(())
        }
        Some("--check") => {
            // No Administrator needed: reading the hosts file is allowed. Exit code 0 = nothing to do, 2 = needs `--apply`.
            let old = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            if hosts_up_to_date(&old, &domains) {
                println!("hosts file is up to date ({} site(s))", domains.len());
                Ok(())
            } else {
                println!("hosts file needs an update");
                std::process::exit(2);
            }
        }
        Some("--grant") | Some("--revoke") => {
            let user = args
                .get(1)
                .filter(|x| !x.starts_with("--"))
                .cloned()
                .or_else(|| args.get(2).cloned())
                .ok_or("usage: rustamp hosts --grant DOMAIN\\USER")?;
            hosts_access(&p, &user, mode == Some("--grant"))?;
            println!(
                "{} {user} on {}",
                if mode == Some("--grant") {
                    "granted write access to"
                } else {
                    "removed access for"
                },
                p.display()
            );
            Ok(())
        }
        Some(m @ ("--apply" | "--remove")) => {
            let old = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            let new = replace_block(&old, if m == "--apply" { Some(&block) } else { None });
            if new == old {
                println!("hosts file already up to date ({} site(s)).", domains.len());
            } else {
                let bak = p.with_extension("rustamp.bak");
                if !bak.exists() {
                    // A missing backup must not stop the update (a granted user may edit the file but not the folder).
                    match std::fs::write(&bak, &old) {
                        Ok(()) => println!("backup: {}", bak.display()),
                        Err(e) => println!("note: no backup written ({e})"),
                    }
                }
                std::fs::write(&p, new).map_err(|e| {
                    format!(
                        "{}: {e} — open an Administrator terminal and retry",
                        p.display()
                    )
                })?;
                println!(
                    "hosts file updated ({} site(s)). Only the RUSTAMP block was touched.",
                    if m == "--apply" { domains.len() } else { 0 }
                );
            }
            if let Some(u) = flag_value(args, "--grant") {
                hosts_access(&p, &u, true)?;
                println!(
                    "granted write access to {u}: later site changes update the hosts file without a prompt (undo: rustamp hosts --revoke {u})"
                );
            }
            Ok(())
        }
        Some(x) => Err(format!("unknown option {x}")),
    }
}

fn call(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    rustamp_core::control::call(method, path, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_to_date_check_matches_what_apply_writes() {
        let orig = "127.0.0.1 localhost\r\n";
        let d = vec!["a.local".to_string()];
        assert!(!hosts_up_to_date(orig, &d));
        let applied = replace_block(orig, Some(&hosts_block(&d)));
        assert!(hosts_up_to_date(&applied, &d));
        let two = vec!["a.local".to_string(), "b.local".to_string()];
        assert!(!hosts_up_to_date(&applied, &two));
        assert!(!hosts_up_to_date(&applied, &[]));
        assert!(hosts_up_to_date(orig, &[]));
    }

    #[test]
    fn hosts_block_is_idempotent_and_preserves_rest() {
        let original = "127.0.0.1 localhost\r\n# my line\r\n";
        let block = hosts_block(&["a.test".into(), "b.test".into()]);
        let once = replace_block(original, Some(&block));
        let twice = replace_block(&once, Some(&block));
        assert_eq!(once, twice);
        assert!(once.starts_with(original));
        assert!(once.contains("127.0.0.1 b.test"));
        // update with fewer sites
        let updated = replace_block(&twice, Some(&hosts_block(&["a.test".into()])));
        assert!(!updated.contains("b.test") && updated.contains("a.test"));
        // remove restores the original exactly
        assert_eq!(replace_block(&updated, None), original);
    }

    #[test]
    fn append_when_no_trailing_newline() {
        let r = replace_block(
            "127.0.0.1 localhost",
            Some(&hosts_block(&["x.test".into()])),
        );
        assert!(r.starts_with("127.0.0.1 localhost\n# BEGIN RUSTAMP"));
    }
}
