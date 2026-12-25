//! Live CPU / RAM / GPU / VRAM used by RUSTAMP Server and everything it started (PHP, database, web servers, apps, the desktop window).
//! Windows only: one PowerShell call reads the performance counters (already percentages and bytes, no sampling maths needed).
//! The sampler runs only while the UI is asking, so an idle app costs nothing.

use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static LATEST: Mutex<Option<Value>> = Mutex::new(None);
static ASKED: AtomicU64 = AtomicU64::new(0);
static STARTED: OnceLock<()> = OnceLock::new();

const SCRIPT: &str = r#"$ErrorActionPreference='SilentlyContinue'
$cores=[int](Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors
$os=Get-CimInstance Win32_OperatingSystem
$cpu=(Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor -Filter "Name='_Total'").PercentProcessorTime
$procs=@(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object {$_.IDProcess -ne 0 -and $_.Name -ne '_Total' -and $_.Name -ne 'Idle'} | ForEach-Object {[pscustomobject]@{pid=[int]$_.IDProcess;ppid=[int]$_.CreatingProcessID;name=[string]$_.Name;cpu=[double]$_.PercentProcessorTime;mem=[double]$_.WorkingSetPrivate}})
$gmem=@(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory | ForEach-Object {if($_.Name -match 'pid_(\d+)'){[pscustomobject]@{pid=[int]$Matches[1];vram=[double]$_.DedicatedUsage}}})
$geng=@(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine | ForEach-Object {if($_.Name -match 'pid_(\d+)_.*engtype_(\w+)'){[pscustomobject]@{pid=[int]$Matches[1];eng=$Matches[2];util=[double]$_.UtilizationPercentage}}})
$vused=(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUAdapterMemory | Measure-Object DedicatedUsage -Sum).Sum
$vtotal=(Get-ItemProperty 'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11cd-bfc1-08002be10318}\0*' -Name 'HardwareInformation.qwMemorySize' | Measure-Object -Property 'HardwareInformation.qwMemorySize' -Maximum).Maximum
$gpu=(Get-CimInstance Win32_VideoController | Select-Object -First 1).Name
[pscustomobject]@{cores=$cores;cpu=[double]$cpu;ram_total=[double]$os.TotalVisibleMemorySize*1024;ram_free=[double]$os.FreePhysicalMemory*1024;vram_used=[double]$vused;vram_total=[double]$vtotal;gpu=[string]$gpu;procs=$procs;gmem=$gmem;geng=$geng} | ConvertTo-Json -Compress -Depth 4"#;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn arr(v: &Value, k: &str) -> Vec<Value> {
    match v.get(k) {
        Some(Value::Array(a)) => a.clone(),
        Some(o @ Value::Object(_)) => vec![o.clone()], // PowerShell collapses one-element arrays in some versions
        _ => vec![],
    }
}
fn num(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// "php-cgi#2" -> "php-cgi", "mysqld.exe" -> "mysqld".
fn base(name: &str) -> String {
    let n = name.split('#').next().unwrap_or(name).to_lowercase();
    n.strip_suffix(".exe").unwrap_or(&n).to_string()
}

fn group(name: &str) -> &'static str {
    match base(name).as_str() {
        "php-cgi" | "php" | "php-win" => "PHP",
        "mysqld" | "mariadbd" | "mysql" | "mariadb" => "Database",
        "nginx" | "httpd" | "apache" => "Web server",
        "node" | "npm" | "python" | "pythonw" | "py" | "uvicorn" | "gunicorn" => "Apps",
        "rustampd" | "rustamp" => "RUSTAMP daemon",
        n if n.starts_with("rustamp-desktop")
            || n.starts_with("rustamp server")
            || n == "msedgewebview2" =>
        {
            "Desktop app"
        }
        _ => "Other",
    }
}

fn is_desktop_root(name: &str) -> bool {
    let n = base(name);
    n.starts_with("rustamp-desktop") || n.starts_with("rustamp server")
}

/// Turns the raw counters into the numbers the UI shows. `self_pid` is the daemon.
pub fn build(raw: &Value, self_pid: u32) -> Value {
    let cores = num(raw, "cores").max(1.0);
    let procs = arr(raw, "procs");
    let mut parent: HashMap<u32, u32> = HashMap::new();
    for p in &procs {
        parent.insert(num(p, "pid") as u32, num(p, "ppid") as u32);
    }
    let roots: HashSet<u32> = procs
        .iter()
        .filter(|p| is_desktop_root(p["name"].as_str().unwrap_or("")))
        .map(|p| num(p, "pid") as u32)
        .chain([self_pid])
        .collect();
    let ours = |mut pid: u32| {
        for _ in 0..32 {
            if roots.contains(&pid) {
                return true;
            }
            match parent.get(&pid) {
                Some(&pp) if pp != 0 && pp != pid => pid = pp,
                _ => return false,
            }
        }
        false
    };
    // GPU per process: memory adds up; utilisation is the busiest engine (3D, Copy, VideoDecode...) summed over that process's engines of one kind.
    let mut vram: HashMap<u32, f64> = HashMap::new();
    for g in arr(raw, "gmem") {
        *vram.entry(num(&g, "pid") as u32).or_default() += num(&g, "vram");
    }
    let mut eng: HashMap<(u32, String), f64> = HashMap::new();
    let mut sys_eng: HashMap<String, f64> = HashMap::new();
    for g in arr(raw, "geng") {
        let e = g["eng"].as_str().unwrap_or("").to_string();
        *eng.entry((num(&g, "pid") as u32, e.clone())).or_default() += num(&g, "util");
        *sys_eng.entry(e).or_default() += num(&g, "util");
    }
    let mut gpu_pct: HashMap<u32, f64> = HashMap::new();
    for ((pid, _), u) in &eng {
        let e = gpu_pct.entry(*pid).or_default();
        if *u > *e {
            *e = *u;
        }
    }
    let mut groups: BTreeMap<&'static str, (u32, f64, f64, f64, f64)> = BTreeMap::new();
    let mut list = vec![];
    let (mut tcpu, mut tmem, mut tvram, mut tgpu) = (0.0, 0.0, 0.0, 0.0f64);
    for p in &procs {
        let pid = num(p, "pid") as u32;
        if !ours(pid) {
            continue;
        }
        let name = p["name"].as_str().unwrap_or("");
        let (cpu, mem) = (num(p, "cpu") / cores, num(p, "mem"));
        let (vr, gp) = (
            vram.get(&pid).copied().unwrap_or(0.0),
            gpu_pct.get(&pid).copied().unwrap_or(0.0),
        );
        let g = groups.entry(group(name)).or_default();
        g.0 += 1;
        g.1 += cpu;
        g.2 += mem;
        g.3 += vr;
        g.4 += gp;
        tcpu += cpu;
        tmem += mem;
        tvram += vr;
        tgpu += gp;
        list.push(json!({ "pid": pid, "name": base(name), "group": group(name), "cpu": (cpu * 10.0).round() / 10.0, "mem": mem, "vram": vr, "gpu": (gp * 10.0).round() / 10.0 }));
    }
    list.sort_by(|a, b| {
        num(b, "mem")
            .partial_cmp(&num(a, "mem"))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    list.truncate(12);
    let ram_total = num(raw, "ram_total");
    let sys_gpu = sys_eng.values().cloned().fold(0.0, f64::max);
    json!({
        "ready": true, "supported": true, "at": now(), "cores": cores,
        "app": { "cpu": (tcpu * 10.0).round() / 10.0, "ram": tmem, "vram": tvram, "gpu": (tgpu * 10.0).round() / 10.0, "procs": list.len() },
        "system": { "cpu": num(raw, "cpu"), "ram_used": ram_total - num(raw, "ram_free"), "ram_total": ram_total, "vram_used": num(raw, "vram_used"), "vram_total": num(raw, "vram_total"), "gpu": (sys_gpu * 10.0).round() / 10.0, "gpu_name": raw["gpu"].as_str().unwrap_or("") },
        "groups": groups.iter().map(|(k, v)| json!({ "name": k, "procs": v.0, "cpu": (v.1 * 10.0).round() / 10.0, "ram": v.2, "vram": v.3, "gpu": (v.4 * 10.0).round() / 10.0 })).collect::<Vec<_>>(),
        "procs": list,
    })
}

#[cfg(windows)]
async fn sample() -> Option<Value> {
    let out = tokio::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            SCRIPT,
        ])
        .creation_flags(0x0800_0000)
        .output()
        .await
        .ok()?;
    let raw: Value = serde_json::from_slice(&out.stdout).ok()?;
    Some(build(&raw, std::process::id()))
}

#[cfg(not(windows))]
async fn sample() -> Option<Value> {
    let _ = SCRIPT;
    Some(json!({ "ready": true, "supported": false }))
}

/// The latest numbers. The first call starts the sampler; it stops again when nobody asks for 15 s.
pub fn snapshot() -> Value {
    ASKED.store(now(), Ordering::Relaxed);
    STARTED.get_or_init(|| {
        tokio::spawn(async {
            loop {
                if now().saturating_sub(ASKED.load(Ordering::Relaxed)) > 15_000 {
                    tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
                    continue;
                }
                if let Some(v) = sample().await {
                    *LATEST.lock().unwrap() = Some(v);
                }
                tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            }
        });
    });
    LATEST
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| json!({ "ready": false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_only_our_tree() {
        let raw = json!({
            "cores": 4, "cpu": 30.0, "ram_total": 16e9, "ram_free": 6e9, "vram_used": 2e9, "vram_total": 8e9, "gpu": "Test GPU",
            "procs": [
                { "pid": 10, "ppid": 1, "name": "rustampd", "cpu": 8.0, "mem": 50e6 },
                { "pid": 11, "ppid": 10, "name": "php-cgi", "cpu": 40.0, "mem": 30e6 },
                { "pid": 12, "ppid": 10, "name": "php-cgi#1", "cpu": 0.0, "mem": 30e6 },
                { "pid": 13, "ppid": 10, "name": "mariadbd", "cpu": 4.0, "mem": 200e6 },
                { "pid": 20, "ppid": 1, "name": "rustamp-desktop", "cpu": 2.0, "mem": 70e6 },
                { "pid": 21, "ppid": 20, "name": "msedgewebview2", "cpu": 4.0, "mem": 120e6 },
                { "pid": 99, "ppid": 1, "name": "chrome", "cpu": 90.0, "mem": 1e9 }
            ],
            "gmem": { "pid": 21, "vram": 90e6 },
            "geng": [{ "pid": 21, "eng": "3D", "util": 5.0 }, { "pid": 21, "eng": "3D", "util": 3.0 }, { "pid": 99, "eng": "3D", "util": 40.0 }]
        });
        let r = build(&raw, 10);
        assert_eq!(r["app"]["procs"], 6);
        assert_eq!(r["app"]["cpu"], 14.5); // (8+40+0+4+2+4)/4 cores
        assert_eq!(r["app"]["ram"], 500e6);
        assert_eq!(r["app"]["vram"], 90e6);
        assert_eq!(r["app"]["gpu"], 8.0);
        assert_eq!(r["system"]["gpu"], 48.0);
        assert_eq!(r["system"]["ram_used"], 10e9);
        let names: Vec<&str> = r["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Database", "Desktop app", "PHP", "RUSTAMP daemon"]);
        assert!(
            !r["procs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "chrome")
        );
    }
}
