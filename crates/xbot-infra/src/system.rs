use std::fs;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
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

static PROCESS_START: LazyLock<Instant> = LazyLock::new(Instant::now);
static PREV_CPU_SAMPLE: Mutex<Option<(u64, u64)>> = Mutex::new(None);

pub(crate) fn parse_vm_rss_bytes_from_status(raw: &str) -> Option<u64> {
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb * 1024);
        }
    }
    None
}

pub(crate) fn parse_proc_stat_cpu(raw: &str) -> Option<(u64, u64)> {
    let line = raw
        .lines()
        .find(|l| l.starts_with("cpu ") || l.starts_with("cpu\t"))?;
    let vals: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .take(8)
        .filter_map(|s| s.parse::<u64>().ok())
        .collect();
    if vals.len() < 4 {
        return None;
    }
    let total: u64 = vals.iter().sum();
    let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
    Some((total, idle))
}

pub(crate) fn compute_cpu_usage_from_sample(
    prev_slot: &Mutex<Option<(u64, u64)>>,
    current_sample: Option<(u64, u64)>,
    load_fallback: f64,
) -> f64 {
    let Some((total, idle)) = current_sample else {
        return load_fallback;
    };
    let mut guard = prev_slot.lock().unwrap();
    match *guard {
        None => {
            *guard = Some((total, idle));
            load_fallback
        }
        Some((prev_total, prev_idle)) => {
            let delta_total = total.saturating_sub(prev_total);
            let delta_idle = idle.saturating_sub(prev_idle);
            if delta_total == 0 {
                return 0.0;
            }
            *guard = Some((total, idle));
            let busy = delta_total.saturating_sub(delta_idle);
            ((busy as f64 / delta_total as f64) * 100.0).clamp(0.0, 100.0)
        }
    }
}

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
    let load_fallback = ((load_avg[0] / cores as f64) * 100.0).clamp(0.0, 100.0);
    let stat_sample = fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|raw| parse_proc_stat_cpu(&raw));
    let cpu_pct = compute_cpu_usage_from_sample(&PREV_CPU_SAMPLE, stat_sample, load_fallback);

    let (mem_total, mem_avail) = parse_meminfo();
    let mem_used = mem_total.saturating_sub(mem_avail);
    let mem_pct = if mem_total > 0 {
        (mem_used as f64 / mem_total as f64) * 100.0
    } else {
        0.0
    };

    let rss_bytes = fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|raw| parse_vm_rss_bytes_from_status(&raw))
        .or_else(|| {
            fs::read_to_string("/proc/self/statm")
                .ok()
                .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
                .map(|pages| pages * 4096)
        })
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
            rust_version: "1.85+ (Edition 2024)",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_vm_rss_and_cpu_delta() {
        let status = "Name:\txbot\nVmSize:\t  120000 kB\nVmRSS:\t   24576 kB\nThreads:\t8\n";
        assert_eq!(parse_vm_rss_bytes_from_status(status), Some(24576 * 1024));

        let stat1 = "cpu  1000 100 300 8500 100 0 0 0 0 0\ncpu0 1000 100 300 8500 100 0 0 0 0 0\n";
        let stat2 = "cpu  1250 100 400 9100 150 0 0 0 0 0\ncpu0 1250 100 400 9100 150 0 0 0 0 0\n";
        let s1 = parse_proc_stat_cpu(stat1);
        let s2 = parse_proc_stat_cpu(stat2);
        assert_eq!(s1, Some((10_000, 8_600)));
        assert_eq!(s2, Some((11_000, 9_250)));

        let slot = Mutex::new(None);
        let first = compute_cpu_usage_from_sample(&slot, s1, 12.5);
        assert!((first - 12.5).abs() < f64::EPSILON);

        // delta_total = 1000, delta_idle = 650 => busy = 350 => 35.0%
        let second = compute_cpu_usage_from_sample(&slot, s2, 12.5);
        assert!((second - 35.0).abs() < 0.01);

        let snap = collect_system_snapshot();
        assert_eq!(snap.runtime.rust_version, "1.85+ (Edition 2024)");
    }
}
