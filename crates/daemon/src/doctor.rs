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
            if f.len() >= 5 && f[0].eq_ignore_ascii_case("TCP") && f[3].eq_ignore_ascii_case("LISTENING") {
                let (addr, port) = f[1].rsplit_once(':')?;
                Some(Listener { addr: addr.trim_matches(['[', ']']).to_string(), port: port.parse().ok()?, pid: f[4].parse().ok() })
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
            let pid = l.split("pid=").nth(1).and_then(|r| r.split([',', ')']).next()).and_then(|p| p.parse().ok());
            Some(Listener { addr: addr.trim_matches(['[', ']']).to_string(), port: port.parse().ok()?, pid })
        })
        .collect()
}

pub fn listeners() -> Vec<Listener> {
    #[cfg(windows)]
    {
        let out = run("netstat", &["-ano", "-p", "tcp"]);
        let mut v = parse_netstat(&out);
        // IPv6 listeners are reported under protocol "TCPv6" by `-p tcpv6`.
        v.extend(parse_netstat(&run("netstat", &["-ano", "-p", "tcpv6"]).replace("TCPv6", "TCP")));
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
    c.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

pub fn process_name(pid: u32) -> String {
    if pid == 4 {
        return "System (kernel / HTTP.sys)".into();
    }
    #[cfg(windows)]
    {
        let out = run("tasklist", &["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]);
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
        std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|s| s.trim().to_string()).unwrap_or_else(|_| "unknown".into())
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
            PortReport { port: *port, role: role.to_string(), status: status.into(), holders }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netstat_sample() {
        let s = "  TCP    0.0.0.0:80             0.0.0.0:0              LISTENING       38332\n  TCP    [::]:3306              [::]:0                 LISTENING       17136\n  TCP    127.0.0.1:50000        127.0.0.1:80           ESTABLISHED     1\n";
        let v = parse_netstat(s);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], Listener { addr: "0.0.0.0".into(), port: 80, pid: Some(38332) });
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
}
