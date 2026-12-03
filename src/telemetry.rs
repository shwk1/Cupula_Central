use std::collections::VecDeque;
use std::fs;
use std::process::Command;

const SPARK_CHARS: &[char] = &['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

#[derive(Debug, Clone, PartialEq)]
pub struct GpuStats {
    pub name: String,
    pub vram_used: u64,
    pub vram_total: u64,
    pub util: u8,
    pub temp: Option<f32>,
    pub power_draw_w: Option<f32>,
    pub power_limit_w: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SysStats {
    pub cpu_pct: u8,
    pub ram_used_mb: u64,
    pub ram_total_mb: u64,
    pub load_1m: f32,
}

#[repr(C)]
struct LibcTm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
    tm_gmtoff: isize,
    tm_zone: *const i8,
}

unsafe extern "C" {
    fn time(t: *mut i64) -> i64;
    fn localtime_r(timep: *const i64, result: *mut LibcTm) -> *mut LibcTm;
}

/// Local wall-clock time `HH:MM:SS` via libc without spawning `date`.
pub fn current_local_hms() -> String {
    unsafe {
        let now = time(std::ptr::null_mut());
        let mut tm = std::mem::zeroed::<LibcTm>();
        if localtime_r(&now, &mut tm).is_null() {
            return "--:--:--".to_string();
        }
        format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
    }
}

pub fn parse_nvidia_smi_csv(output: &str) -> Option<GpuStats> {
    let first_line = output.lines().find(|l| !l.trim().is_empty())?;
    let parts: Vec<&str> = first_line.split(',').map(|p| p.trim()).collect();
    if parts.len() < 4 {
        return None;
    }
    let name = parts[0].to_string();
    let vram_used = parts[1].parse::<f64>().ok()?.max(0.0) as u64;
    let vram_total = (parts[2].parse::<f64>().ok()?.max(1.0)) as u64;
    let util = parts[3].parse::<f64>().ok()?.clamp(0.0, 100.0) as u8;
    let temp = parts.get(4).and_then(|s| s.parse::<f32>().ok());
    let power_draw_w = parts.get(5).and_then(|s| s.parse::<f32>().ok());
    let power_limit_w = parts.get(6).and_then(|s| s.parse::<f32>().ok());
    Some(GpuStats {
        name,
        vram_used,
        vram_total,
        util,
        temp,
        power_draw_w,
        power_limit_w,
    })
}

pub fn get_gpu_stats() -> Option<GpuStats> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu,power.draw,power.limit",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_nvidia_smi_csv(&stdout)
}

pub fn parse_proc_stat_cpu(content: &str) -> Option<(u64, u64)> {
    let line = content.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = parts.filter_map(|p| p.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
    let total: u64 = vals.iter().sum();
    Some((total, idle))
}

pub fn parse_proc_meminfo(content: &str) -> (u64, u64) {
    let mut total_kb: u64 = 1024;
    let mut avail_kb: u64 = 0;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:")
            && let Some(v) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok())
        {
            total_kb = v.max(1024);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:")
            && let Some(v) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok())
        {
            avail_kb = v;
        }
    }
    let total_mb = (total_kb / 1024).max(1);
    let avail_mb = avail_kb / 1024;
    let used_mb = total_mb.saturating_sub(avail_mb);
    (used_mb, total_mb)
}

pub fn parse_proc_loadavg(content: &str) -> f32 {
    content
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(0.0)
}

pub struct SystemMonitor {
    prev_total: u64,
    prev_idle: u64,
}

impl Default for SystemMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemMonitor {
    pub fn new() -> Self {
        let (prev_total, prev_idle) = fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| parse_proc_stat_cpu(&s))
            .unwrap_or((0, 0));
        Self {
            prev_total,
            prev_idle,
        }
    }

    pub fn sample(&mut self) -> SysStats {
        let (total, idle) = fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| parse_proc_stat_cpu(&s))
            .unwrap_or((0, 0));
        let dt = total.saturating_sub(self.prev_total);
        let di = idle.saturating_sub(self.prev_idle);
        self.prev_total = total;
        self.prev_idle = idle;
        let cpu_pct = if dt > 0 {
            ((100.0 * (dt.saturating_sub(di)) as f64) / dt as f64)
                .round()
                .clamp(0.0, 100.0) as u8
        } else {
            0
        };

        let (ram_used_mb, ram_total_mb) = fs::read_to_string("/proc/meminfo")
            .ok()
            .map(|s| parse_proc_meminfo(&s))
            .unwrap_or((0, 1));

        let load_1m = fs::read_to_string("/proc/loadavg")
            .ok()
            .map(|s| parse_proc_loadavg(&s))
            .unwrap_or(0.0);

        SysStats {
            cpu_pct,
            ram_used_mb,
            ram_total_mb,
            load_1m,
        }
    }
}

pub fn format_gpu_line(stats: Option<&GpuStats>) -> String {
    match stats {
        None => "GPU: nvidia-smi unavailable".to_string(),
        Some(s) => {
            let temp_str = match s.temp {
                Some(t) => format!(" | Temp: {:.0}°C", t),
                None => String::new(),
            };
            let power_str = match (s.power_draw_w, s.power_limit_w) {
                (Some(d), Some(l)) => format!(" | {:.0}/{:.0}W", d, l),
                (Some(d), None) => format!(" | {:.0}W", d),
                _ => String::new(),
            };
            format!(
                "GPU: {} | VRAM: {}/{} MiB | Load: {}%{}{}",
                s.name, s.vram_used, s.vram_total, s.util, temp_str, power_str
            )
        }
    }
}

pub fn format_sys_line(s: &SysStats) -> String {
    format!(
        "CPU: {}% (load {:.2}) | RAM: {:.1}/{:.1} GiB",
        s.cpu_pct,
        s.load_1m,
        s.ram_used_mb as f64 / 1024.0,
        s.ram_total_mb as f64 / 1024.0
    )
}

pub fn make_bar(ratio: f64, width: usize) -> String {
    let clamped = ratio.clamp(0.0, 1.0);
    let filled = (clamped * width as f64).round() as usize;
    let filled = filled.min(width);
    format!("{}{}", "█".repeat(filled), "░".repeat(width - filled))
}

pub fn make_sparkline(values: &VecDeque<u8>, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if values.is_empty() {
        return "▁".repeat(width);
    }
    let len = values.len();
    let skip = len.saturating_sub(width);
    let pad = width.saturating_sub(len);
    let mut out = String::with_capacity(width * 3);
    for _ in 0..pad {
        out.push(' ');
    }
    for &v in values.iter().skip(skip) {
        let clamped = v.min(100) as f64;
        let idx = ((clamped / 100.0) * (SPARK_CHARS.len() - 1) as f64).round() as usize;
        out.push(SPARK_CHARS[idx.min(SPARK_CHARS.len() - 1)]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi_csv_including_float_temp_and_power() {
        let sample = "NVIDIA GeForce RTX 5070 Ti Laptop GPU, 1264, 12227, 23, 50.22, 34.5, 140.0\n";
        let g = parse_nvidia_smi_csv(sample).expect("parsed");
        assert_eq!(g.name, "NVIDIA GeForce RTX 5070 Ti Laptop GPU");
        assert_eq!(g.vram_used, 1264);
        assert_eq!(g.vram_total, 12227);
        assert_eq!(g.util, 23);
        assert_eq!(g.temp, Some(50.22));
        assert_eq!(g.power_draw_w, Some(34.5));
        assert_eq!(g.power_limit_w, Some(140.0));
        assert_eq!(
            format_gpu_line(Some(&g)),
            "GPU: NVIDIA GeForce RTX 5070 Ti Laptop GPU | VRAM: 1264/12227 MiB | Load: 23% | Temp: 50°C | 34/140W"
        );
    }

    #[test]
    fn formats_missing_gpu_cleanly() {
        assert_eq!(format_gpu_line(None), "GPU: nvidia-smi unavailable");
    }

    #[test]
    fn parses_proc_meminfo_and_formats_sys_line() {
        let meminfo = "MemTotal:       32768000 kB\nMemFree:         2000000 kB\nMemAvailable:   24576000 kB\n";
        let (used, total) = parse_proc_meminfo(meminfo);
        assert_eq!(total, 32000);
        assert_eq!(used, 8000);
        let s = SysStats {
            cpu_pct: 12,
            ram_used_mb: 8192,
            ram_total_mb: 32768,
            load_1m: 0.75,
        };
        assert_eq!(format_sys_line(&s), "CPU: 12% (load 0.75) | RAM: 8.0/32.0 GiB");
    }

    #[test]
    fn bar_and_sparkline_respect_bounds() {
        assert_eq!(make_bar(0.5, 10), "█████░░░░░");
        assert_eq!(make_bar(1.5, 4), "████");
        assert_eq!(make_bar(-0.2, 4), "░░░░");

        let mut q = VecDeque::new();
        q.push_back(0);
        q.push_back(50);
        q.push_back(100);
        assert_eq!(make_sparkline(&q, 5), "  ▁▅█");
    }

    #[test]
    fn local_clock_has_hms_format() {
        let hms = current_local_hms();
        assert_eq!(hms.len(), 8);
        assert_eq!(&hms[2..3], ":");
        assert_eq!(&hms[5..6], ":");
    }
}
