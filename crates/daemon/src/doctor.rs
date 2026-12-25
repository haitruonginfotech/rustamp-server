//! Port Doctor: who is listening on which port. Read-only.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Listener {
    pub addr: String,
    pub port: u16,
    pub pid: Option<u32>,
}

/// Parse `netstat -ano -p tcp` output (Windows).
pub fn parse_netstat(out: &str) -> Vec<Listener> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() >= 5
                && f[0].eq_ignore_ascii_case("TCP")
                && f[3].eq_ignore_ascii_case("LISTENING")
            {
                let (addr, port) = f[1].rsplit_once(':')?;
                Some(Listener {
                    addr: addr.trim_matches(['[', ']']).to_string(),
                    port: port.parse().ok()?,
                    pid: f[4].parse().ok(),
                })
            } else {
                None
            }
        })
        .collect()
}

/// Parse `ss -ltnpH` output (Linux, best effort).
pub fn parse_ss(out: &str) -> Vec<Listener> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 4 || f[0] != "LISTEN" {
                return None;
            }
            let (addr, port) = f[3].rsplit_once(':')?;
            let pid = l
                .split("pid=")
                .nth(1)
                .and_then(|r| r.split([',', ')']).next())
                .and_then(|p| p.parse().ok());
            Some(Listener {
                addr: addr.trim_matches(['[', ']']).to_string(),
                port: port.parse().ok()?,
                pid,
            })
        })
        .collect()
}

pub fn listeners() -> Vec<Listener> {
    #[cfg(windows)]
    {
        let out = run("netstat", &["-ano", "-p", "tcp"]);
        let mut v = parse_netstat(&out);
        // IPv6 listeners are reported under protocol "TCPv6" by `-p tcpv6`.
        v.extend(parse_netstat(
            &run("netstat", &["-ano", "-p", "tcpv6"]).replace("TCPv6", "TCP"),
        ));
        v
    }
    #[cfg(not(windows))]
    {
        parse_ss(&run("ss", &["-ltnpH"]))
    }
}

fn run(cmd: &str, args: &[&str]) -> String {
    let mut c = std::process::Command::new(cmd);
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c.output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

pub fn process_name(pid: u32) -> String {
    if pid == 4 {
        return "System (kernel / HTTP.sys)".into();
    }
    #[cfg(windows)]
    {
        let out = run(
            "tasklist",
            &["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"],
        );
        if let Some(first) = out.lines().next() {
            if let Some(name) = first.trim_start_matches('"').split("\",\"").next() {
                if !name.starts_with("INFO") {
                    return name.to_string();
                }
            }
        }
        "unknown".into()
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "unknown".into())
    }
}

#[derive(Debug, Serialize)]
pub struct PortReport {
    pub port: u16,
    pub role: String,
    pub status: String,
    pub holders: Vec<Holder>,
}

#[derive(Debug, Serialize)]
pub struct Holder {
    pub addr: String,
    pub pid: Option<u32>,
    pub process: String,
}

/// `own_pid`: this daemon's PID, so its own listeners are labelled as RUSTAMP.
pub fn report(ports: &[(u16, &str)], own_pid: u32) -> Vec<PortReport> {
    let all = listeners();
    ports
        .iter()
        .map(|(port, role)| {
            let holders: Vec<Holder> = all
                .iter()
                .filter(|l| l.port == *port)
                .map(|l| Holder {
                    addr: l.addr.clone(),
                    pid: l.pid,
                    process: l.pid.map(process_name).unwrap_or_else(|| "unknown".into()),
                })
                .collect();
            let status = if holders.is_empty() {
                "free"
            } else if holders.iter().all(|h| h.pid == Some(own_pid)) {
                "rustamp"
            } else {
                "occupied"
            };
            PortReport {
                port: *port,
                role: role.to_string(),
                status: status.into(),
                holders,
            }
        })
        .collect()
}

/// One row of the Port Manager table: a TCP listener plus who owns it.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct PortRow {
    pub port: u16,
    pub protocol: &'static str,
    pub state: &'static str,
    pub addr: String,
    pub pid: Option<u32>,
    pub process: String,
    /// "rustamp" (this daemon or its php-cgi pool) or "external".
    pub owner: &'static str,
    /// What the port is for, when RUSTAMP knows (e.g. "Gateway HTTPS", "MySQL").
    pub role: Option<String>,
    /// An external program sits on a port RUSTAMP itself needs.
    pub conflict: bool,
}

/// Names of all running processes in as few OS calls as possible.
fn process_names(pids: &[u32]) -> std::collections::HashMap<u32, String> {
    let mut m = std::collections::HashMap::new();
    #[cfg(windows)]
    {
        let _ = pids;
        for line in run("tasklist", &["/FO", "CSV", "/NH"]).lines() {
            let f: Vec<&str> = line.trim().trim_matches('"').split("\",\"").collect();
            if f.len() >= 2 {
                if let Ok(pid) = f[1].parse::<u32>() {
                    m.insert(pid, f[0].to_string());
                }
            }
        }
    }
    #[cfg(not(windows))]
    for &pid in pids {
        m.insert(pid, process_name(pid));
    }
    m
}

/// Pure classification (unit-tested). `roles`: (port, label, rustamp_needs_it).
pub fn classify(
    listeners: &[Listener],
    names: &std::collections::HashMap<u32, String>,
    own_pid: u32,
    roles: &[(u16, &str, bool)],
) -> Vec<PortRow> {
    let mut rows: Vec<PortRow> = Vec::new();
    for l in listeners {
        let process = match l.pid {
            Some(4) => "System (kernel / HTTP.sys)".to_string(),
            Some(p) => names.get(&p).cloned().unwrap_or_else(|| "unknown".into()),
            None => "unknown".into(),
        };
        // Same port + same process on several addresses (0.0.0.0 and ::) is one row.
        if let Some(r) = rows.iter_mut().find(|r| r.port == l.port && r.pid == l.pid) {
            if !r.addr.split(", ").any(|a| a == l.addr) {
                r.addr = format!("{}, {}", r.addr, l.addr);
            }
            continue;
        }
        // The php-cgi pool is spawned by the daemon on loopback 10000-19999 (heuristic: name + range + loopback).
        let pool = process.to_ascii_lowercase().starts_with("php-cgi")
            && (10000..20000).contains(&l.port)
            && l.addr == "127.0.0.1";
        let own = l.pid == Some(own_pid) || pool;
        let role = if pool {
            Some("PHP pool".to_string())
        } else {
            roles
                .iter()
                .find(|r| r.0 == l.port)
                .map(|r| r.1.to_string())
        };
        let needed = roles.iter().any(|r| r.0 == l.port && r.2);
        rows.push(PortRow {
            port: l.port,
            protocol: "TCP",
            state: "LISTEN",
            addr: l.addr.clone(),
            pid: l.pid,
            process,
            owner: if own { "rustamp" } else { "external" },
            role,
            conflict: !own && needed,
        });
    }
    rows.sort_by_key(|r| (r.port, r.pid));
    rows
}

pub fn rows(own_pid: u32, roles: &[(u16, &str, bool)]) -> Vec<PortRow> {
    let all = listeners();
    let mut pids: Vec<u32> = all.iter().filter_map(|l| l.pid).collect();
    pids.sort_unstable();
    pids.dedup();
    classify(&all, &process_names(&pids), own_pid, roles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netstat_sample() {
        let s = "  TCP    0.0.0.0:80             0.0.0.0:0              LISTENING       38332\n  TCP    [::]:3306              [::]:0                 LISTENING       17136\n  TCP    127.0.0.1:50000        127.0.0.1:80           ESTABLISHED     1\n";
        let v = parse_netstat(s);
        assert_eq!(v.len(), 2);
        assert_eq!(
            v[0],
            Listener {
                addr: "0.0.0.0".into(),
                port: 80,
                pid: Some(38332)
            }
        );
        assert_eq!(v[1].port, 3306);
        assert_eq!(v[1].addr, "::");
    }

    #[test]
    fn ss_sample() {
        let s = "LISTEN 0 511 0.0.0.0:80 0.0.0.0:* users:((\"nginx\",pid=123,fd=6))\nLISTEN 0 4096 [::]:3306 [::]:*\nESTAB 0 0 1.1.1.1:1 2.2.2.2:2\n";
        let v = parse_ss(s);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].pid, Some(123));
        assert_eq!(v[1].pid, None);
    }

    #[test]
    fn classify_rows() {
        use std::collections::HashMap;
        let l = |addr: &str, port, pid| Listener {
            addr: addr.into(),
            port,
            pid: Some(pid),
        };
        let ls = vec![
            l("0.0.0.0", 80, 10),
            l("::", 80, 10),
            l("127.0.0.1", 8444, 99),
            l("0.0.0.0", 8081, 10),
            l("127.0.0.1", 12000, 55),
            l("0.0.0.0", 3306, 20),
        ];
        let names: HashMap<u32, String> = [
            (10, "nginx.exe"),
            (99, "rustampd.exe"),
            (55, "php-cgi.exe"),
            (20, "mysqld.exe"),
        ]
        .into_iter()
        .map(|(k, v)| (k, v.to_string()))
        .collect();
        let roles = [
            (8081, "Gateway HTTP", true),
            (8444, "Gateway HTTPS", true),
            (80, "Standard HTTP", false),
        ];
        let r = classify(&ls, &names, 99, &roles);
        assert_eq!(r.len(), 5); // 80 merged across 0.0.0.0 and ::
        let p80 = r.iter().find(|x| x.port == 80).unwrap();
        assert_eq!(p80.addr, "0.0.0.0, ::");
        assert!(!p80.conflict && p80.owner == "external"); // wanted later, not now
        assert!(r.iter().find(|x| x.port == 8444).unwrap().owner == "rustamp");
        assert!(r.iter().find(|x| x.port == 8081).unwrap().conflict); // nginx on our HTTP port
        let pool = r.iter().find(|x| x.port == 12000).unwrap();
        assert!(pool.owner == "rustamp" && pool.role.as_deref() == Some("PHP pool"));
        assert!(!r.iter().find(|x| x.port == 3306).unwrap().conflict);
    }
}
