use std::fs;
use std::path::Path;
use std::time::Instant;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuMetrics {
    pub model: String,
    pub cores: usize,
    pub load_avg: [f64; 3],
    pub usage_percent: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryMetrics {
    pub total: u64,
    pub used: u64,
    pub free: u64,
    pub usage_percent: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeMetrics {
    pub pid: u32,
    pub rss_bytes: u64,
    pub rust_version: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemSnapshot {
    pub hostname: String,
    pub platform: &'static str,
    pub arch: &'static str,
    pub distro: String,
    pub uptime: u64,
    pub process_uptime: u64,
    pub cpu: CpuMetrics,
    pub memory: MemoryMetrics,
    pub runtime: RuntimeMetrics,
}

static PROCESS_START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

pub fn collect_system_snapshot() -> SystemSnapshot {
    let hostname = fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "localhost".to_string());

    let distro = fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|raw| {
            raw.lines().find_map(|line| {
                line.strip_prefix("PRETTY_NAME=")
                    .map(|v| v.trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| std::env::consts::OS.to_string());

    let uptime = fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|v| v as u64)
        .unwrap_or(0);

    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let cpu_model = fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|raw| {
            raw.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.trim() == "model name" {
                    Some(v.trim().to_string())
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| format!("{cores}-Core Processor"));

    let mut load_avg = [0.0f64; 3];
    if let Ok(raw) = fs::read_to_string("/proc/loadavg") {
        for (i, part) in raw.split_whitespace().take(3).enumerate() {
            load_avg[i] = part.parse().unwrap_or(0.0);
        }
    }
    let cpu_pct = ((load_avg[0] / cores as f64) * 100.0).clamp(0.0, 100.0);

    let (mem_total, mem_avail) = parse_meminfo();
    let mem_used = mem_total.saturating_sub(mem_avail);
    let mem_pct = if mem_total > 0 {
        (mem_used as f64 / mem_total as f64) * 100.0
    } else {
        0.0
    };

    let rss_bytes = fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map(|pages| pages * 4096)
        .unwrap_or(0);

    SystemSnapshot {
        hostname,
        platform: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        distro,
        uptime,
        process_uptime: PROCESS_START.elapsed().as_secs(),
        cpu: CpuMetrics {
            model: cpu_model,
            cores,
            load_avg,
            usage_percent: (cpu_pct * 10.0).round() / 10.0,
        },
        memory: MemoryMetrics {
            total: mem_total,
            used: mem_used,
            free: mem_avail,
            usage_percent: (mem_pct * 10.0).round() / 10.0,
        },
        runtime: RuntimeMetrics {
            pid: std::process::id(),
            rss_bytes,
            rust_version: "1.100+",
        },
    }
}

fn parse_meminfo() -> (u64, u64) {
    let Ok(raw) = fs::read_to_string("/proc/meminfo") else {
        return (0, 0);
    };
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        }
    }
    (total_kb * 1024, avail_kb * 1024)
}

pub fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                sum += meta.len();
            } else if meta.is_dir() {
                sum += dir_size_bytes(&entry.path());
            }
        }
    }
    sum
}
