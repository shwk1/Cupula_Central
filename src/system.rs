use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use crate::control::{ActionFeedback, InteractiveRunner};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ThermalReading {
    pub label: String,
    pub temp_c: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FanReading {
    pub label: String,
    pub rpm: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HardwareSnapshot {
    pub asus_profile: Option<String>,
    pub battery_pct: Option<u8>,
    pub battery_status: Option<String>,
    pub charge_limit_pct: Option<u8>,
    pub ac_online: Option<bool>,
    pub cpu_cur_max_mhz: Option<u32>,
    pub cpu_hw_min_mhz: Option<u32>,
    pub cpu_hw_max_mhz: Option<u32>,
    pub cpu_boost: Option<bool>,
    pub cpu_governor: Option<String>,
    pub thermals: Vec<ThermalReading>,
    pub fans: Vec<FanReading>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSink {
    pub id: u32,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayMode {
    pub id: String,
    pub label: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayOutput {
    pub name: String,
    pub active_label: String,
    pub modes: Vec<DisplayMode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DesktopSnapshot {
    pub volume_pct: Option<u8>,
    pub muted: bool,
    pub default_sink_name: Option<String>,
    pub sinks: Vec<AudioSink>,
    pub brightness_pct: Option<u8>,
    pub displays: Vec<DisplayOutput>,
    pub wifi_enabled: Option<bool>,
    pub wifi_ssid: Option<String>,
    pub wifi_signal: Option<u8>,
    pub bt_powered: Option<bool>,
    pub bt_devices: Vec<BtDevice>,
    pub tailscale_online: Option<bool>,
    pub tailscale_ip: Option<String>,
}

pub const ASUS_PROFILES: &[&str] = &["Quiet", "Balanced", "Performance"];
pub const CHARGE_LIMITS: &[u8] = &[60, 80, 100];
pub const KBD_BRIGHTNESS_LEVELS: &[&str] = &["off", "low", "med", "high"];
pub const AURA_EFFECTS: &[&str] = &[
    "static",
    "breathe",
    "rainbow-cycle",
    "rainbow-wave",
    "pulse",
];

static KBD_BRIGHTNESS_STATE: AtomicU8 = AtomicU8::new(2);
static AURA_EFFECT_STATE: AtomicUsize = AtomicUsize::new(0);

pub fn parse_asus_profile(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Active profile:") {
            let val = rest.trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

pub fn parse_wpctl_volume(output: &str) -> Option<(u8, bool)> {
    // Example: "Volume: 0.75" or "Volume: 1.00 [MUTED]"
    let trimmed = output.trim();
    let rest = trimmed.strip_prefix("Volume:")?.trim();
    let muted = rest.contains("[MUTED]");
    let num_str = rest.split_whitespace().next()?;
    let val = num_str.parse::<f64>().ok()?;
    let pct = (val * 100.0).round().clamp(0.0, 150.0) as u8;
    Some((pct, muted))
}

pub fn parse_wpctl_sinks(output: &str) -> Vec<AudioSink> {
    let mut in_audio = false;
    let mut in_sinks = false;
    let mut sinks = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed == "Audio" {
            in_audio = true;
            continue;
        }
        if in_audio && (trimmed == "Video" || trimmed == "Settings") {
            break;
        }
        if !in_audio {
            continue;
        }
        if trimmed.contains("Sinks:") {
            in_sinks = true;
            continue;
        }
        if in_sinks {
            if trimmed.contains("Sources:")
                || trimmed.contains("Filters:")
                || trimmed.contains("Streams:")
                || trimmed.is_empty()
                || trimmed == "│"
            {
                if trimmed.contains("Sources:")
                    || trimmed.contains("Filters:")
                    || trimmed.contains("Streams:")
                {
                    break;
                }
                continue;
            }
            // Strip tree characters like "│  *   52. Built-in Audio [vol: 1.00]"
            let cleaned = trimmed.trim_start_matches(['│', '├', '└', '─', ' ']);
            let (is_default, rest) = if let Some(r) = cleaned.strip_prefix('*') {
                (true, r.trim())
            } else {
                (false, cleaned)
            };
            if let Some((id_part, name_part)) = rest.split_once('.')
                && let Ok(id) = id_part.trim().parse::<u32>()
            {
                let name = name_part
                    .split("[vol:")
                    .next()
                    .unwrap_or(name_part)
                    .trim()
                    .to_string();
                if !name.is_empty() {
                    sinks.push(AudioSink {
                        id,
                        name,
                        is_default,
                    });
                }
            }
        }
    }
    sinks
}

pub fn parse_nmcli_wifi(output: &str) -> Option<(String, u8)> {
    // Format: "yes:MySSID:84"
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("yes:")
            && let Some((ssid, sig)) = rest.rsplit_once(':')
        {
            let signal = sig.trim().parse::<u8>().unwrap_or(0);
            return Some((ssid.to_string(), signal));
        }
    }
    None
}

pub fn parse_bluetooth_powered(output: &str) -> Option<bool> {
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Powered:") {
            return Some(rest.trim().eq_ignore_ascii_case("yes"));
        }
    }
    None
}

pub fn parse_tailscale_status(output: &str) -> (bool, Option<String>) {
    let first = output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty());
    let Some(line) = first else {
        return (false, None);
    };
    if line.to_ascii_lowercase().contains("stopped") || line.starts_with('#') {
        return (false, None);
    }
    let ip = line.split_whitespace().next().unwrap_or("");
    if ip.contains('.') || ip.contains(':') {
        (true, Some(ip.to_string()))
    } else {
        (false, None)
    }
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn find_backlight_dir() -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/backlight").ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.join("brightness").exists() && p.join("max_brightness").exists() {
            return Some(p);
        }
    }
    None
}

pub fn read_brightness_pct() -> Option<u8> {
    let dir = find_backlight_dir()?;
    let cur = read_trimmed(&dir.join("brightness"))?.parse::<f64>().ok()?;
    let max = read_trimmed(&dir.join("max_brightness"))?.parse::<f64>().ok()?;
    if max <= 0.0 {
        return None;
    }
    Some(((cur / max) * 100.0).round().clamp(0.0, 100.0) as u8)
}

pub fn parse_bt_devices(paired_out: &str, connected_out: &str) -> Vec<BtDevice> {
    let connected_macs: std::collections::HashSet<String> = connected_out
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Device "))
        .filter_map(|rest| rest.split_whitespace().next())
        .map(|m| m.to_ascii_uppercase())
        .collect();

    let mut out = Vec::new();
    for line in paired_out.lines() {
        let Some(rest) = line.trim().strip_prefix("Device ") else {
            continue;
        };
        let Some((mac, name)) = rest.split_once(' ') else {
            continue;
        };
        let mac_up = mac.trim().to_ascii_uppercase();
        let name = name.trim().to_string();
        if !mac_up.is_empty() && !name.is_empty() {
            let connected = connected_macs.contains(&mac_up);
            out.push(BtDevice {
                mac: mac_up,
                name,
                connected,
            });
        }
    }
    out
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for nc in chars.by_ref() {
                if nc.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Parses `kscreen-doctor -o`, keeping refresh-rate modes matching each enabled output's active resolution.
pub fn parse_kscreen_outputs(raw: &str) -> Vec<DisplayOutput> {
    let clean = strip_ansi(raw);
    let mut outputs = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_enabled = false;
    let mut cur_modes_raw: Vec<(String, String, bool)> = Vec::new();

    let flush = |outputs: &mut Vec<DisplayOutput>,
                 name_opt: &mut Option<String>,
                 enabled: &mut bool,
                 modes_raw: &mut Vec<(String, String, bool)>| {
        if let Some(name) = name_opt.take()
            && *enabled
            && !modes_raw.is_empty()
        {
            let active_entry = modes_raw.iter().find(|(_, _, act)| *act).or(modes_raw.first());
            if let Some((_, act_label, _)) = active_entry {
                let act_res = act_label.split('@').next().unwrap_or("");
                let mut filtered: Vec<DisplayMode> = Vec::new();
                for (id, lbl, act) in modes_raw.iter() {
                    if lbl.split('@').next().unwrap_or("") != act_res {
                        continue;
                    }
                    // Simplify "1920x1080@180.00" -> "1920x1080@180Hz" and dedupe close Hz
                    let hz = lbl
                        .split('@')
                        .nth(1)
                        .and_then(|h| h.parse::<f32>().ok())
                        .map(|h| h.round() as u32)
                        .unwrap_or(60);
                    let pretty = format!("{act_res}@{hz}Hz");
                    if !filtered.iter().any(|m| m.label == pretty) || *act {
                        if let Some(existing) = filtered.iter_mut().find(|m| m.label == pretty) {
                            if *act {
                                existing.id = id.clone();
                                existing.active = true;
                            }
                        } else {
                            filtered.push(DisplayMode {
                                id: id.clone(),
                                label: pretty,
                                active: *act,
                            });
                        }
                    }
                }
                let active_label = filtered
                    .iter()
                    .find(|m| m.active)
                    .map(|m| m.label.clone())
                    .unwrap_or_else(|| act_label.clone());
                if !filtered.is_empty() {
                    outputs.push(DisplayOutput {
                        name,
                        active_label,
                        modes: filtered,
                    });
                }
            }
        }
        *enabled = false;
        modes_raw.clear();
    };

    for line in clean.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Output:") {
            flush(&mut outputs, &mut cur_name, &mut cur_enabled, &mut cur_modes_raw);
            let mut parts = rest.split_whitespace();
            let _idx = parts.next();
            cur_name = parts.next().map(|s| s.to_string());
        } else if trimmed == "enabled" {
            cur_enabled = true;
        } else if let Some(rest) = trimmed.strip_prefix("Modes:") {
            for tok in rest.split_whitespace() {
                if let Some((id, spec)) = tok.split_once(':') {
                    let active = spec.contains('*');
                    let clean_spec = spec.trim_end_matches(['*', '!']).to_string();
                    if clean_spec.contains('@') {
                        cur_modes_raw.push((id.to_string(), clean_spec, active));
                    }
                }
            }
        }
    }
    flush(&mut outputs, &mut cur_name, &mut cur_enabled, &mut cur_modes_raw);
    outputs
}

fn read_hwmon_fans() -> Vec<FanReading> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/hwmon") else {
        return out;
    };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        for idx in 1..=4 {
            let path = dir.join(format!("fan{idx}_input"));
            if let Some(raw) = read_trimmed(&path)
                && let Ok(rpm) = raw.parse::<u32>()
            {
                let default_lbl = match idx {
                    1 => "CPU Fan",
                    2 => "GPU Fan",
                    3 => "Mid Fan",
                    _ => "Aux Fan",
                };
                let label = read_trimmed(&dir.join(format!("fan{idx}_label")))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| default_lbl.to_string());
                if !out.iter().any(|f: &FanReading| f.label == label) {
                    out.push(FanReading { label, rpm });
                }
            }
        }
    }
    out
}

fn read_hwmon_thermals() -> Vec<ThermalReading> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/hwmon") else {
        return out;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = read_trimmed(&p.join("name")).unwrap_or_default();
        let label = match name.as_str() {
            "k10temp" | "coretemp" | "zenpower" => "CPU",
            "nvme" => "NVMe",
            "acpitz" => "Board",
            "asus" | "asus-ec-sensors" => "ASUS EC",
            _ => continue,
        };
        if let Some(raw) = read_trimmed(&p.join("temp1_input"))
            && let Ok(milli) = raw.parse::<i64>()
        {
            let c = (milli / 1000) as i32;
            if (5..=125).contains(&c) && !out.iter().any(|r: &ThermalReading| r.label == label) {
                out.push(ThermalReading {
                    label: label.to_string(),
                    temp_c: c,
                });
            }
        }
    }
    out.sort_by(|a, b| a.label.cmp(&b.label));
    out
}

pub fn sample_hardware() -> HardwareSnapshot {
    let asus_profile = read_trimmed(Path::new("/sys/firmware/acpi/platform_profile"))
        .map(|raw| match raw.to_ascii_lowercase().as_str() {
            "quiet" => "Quiet".to_string(),
            "balanced" => "Balanced".to_string(),
            "performance" => "Performance".to_string(),
            _ => raw,
        })
        .or_else(|| {
            Command::new("rogctl")
                .args(["profile", "get"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        });

    let bat_dir = Path::new("/sys/class/power_supply/BAT0");
    let battery_pct = read_trimmed(&bat_dir.join("capacity")).and_then(|s| s.parse::<u8>().ok());
    let battery_status = read_trimmed(&bat_dir.join("status"));
    let charge_limit_pct = read_trimmed(&bat_dir.join("charge_control_end_threshold"))
        .and_then(|s| s.parse::<u8>().ok());

    let ac_online = read_trimmed(Path::new("/sys/class/power_supply/ADP0/online"))
        .or_else(|| read_trimmed(Path::new("/sys/class/power_supply/AC/online")))
        .map(|s| s == "1");

    let cpu0 = Path::new("/sys/devices/system/cpu/cpu0/cpufreq");
    let cpu_cur_max_mhz = read_trimmed(&cpu0.join("scaling_max_freq"))
        .and_then(|s| s.parse::<u64>().ok())
        .map(|khz| (khz / 1000) as u32);
    let cpu_hw_min_mhz = read_trimmed(&cpu0.join("cpuinfo_min_freq"))
        .and_then(|s| s.parse::<u64>().ok())
        .map(|khz| (khz / 1000) as u32);
    let cpu_hw_max_mhz = read_trimmed(&cpu0.join("cpuinfo_max_freq"))
        .and_then(|s| s.parse::<u64>().ok())
        .map(|khz| (khz / 1000) as u32);
    let cpu_boost = read_trimmed(Path::new("/sys/devices/system/cpu/cpufreq/boost"))
        .or_else(|| read_trimmed(&cpu0.join("boost")))
        .map(|s| s == "1")
        .or_else(|| {
            read_trimmed(Path::new("/sys/devices/system/cpu/intel_pstate/no_turbo"))
                .map(|s| s == "0")
        });
    let cpu_governor = read_trimmed(&cpu0.join("scaling_governor"));

    let thermals = read_hwmon_thermals();
    let fans = read_hwmon_fans();

    HardwareSnapshot {
        asus_profile,
        battery_pct,
        battery_status,
        charge_limit_pct,
        ac_online,
        cpu_cur_max_mhz,
        cpu_hw_min_mhz,
        cpu_hw_max_mhz,
        cpu_boost,
        cpu_governor,
        thermals,
        fans,
    }
}

pub fn sample_desktop() -> DesktopSnapshot {
    let (volume_pct, muted) = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_wpctl_volume(&String::from_utf8_lossy(&o.stdout)))
        .map(|(v, m)| (Some(v), m))
        .unwrap_or((None, false));

    let sinks = Command::new("wpctl")
        .arg("status")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_wpctl_sinks(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    let default_sink_name = sinks
        .iter()
        .find(|s| s.is_default)
        .map(|s| s.name.clone());

    let brightness_pct = read_brightness_pct();

    let displays = Command::new("kscreen-doctor")
        .arg("-o")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_kscreen_outputs(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    let wifi_enabled = Command::new("nmcli")
        .args(["radio", "wifi"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().eq_ignore_ascii_case("enabled"));

    let (wifi_ssid, wifi_signal) = if wifi_enabled == Some(true) {
        Command::new("nmcli")
            .args(["-t", "-f", "ACTIVE,SSID,SIGNAL", "dev", "wifi", "list", "--rescan", "no"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| parse_nmcli_wifi(&String::from_utf8_lossy(&o.stdout)))
            .map(|(s, sig)| (Some(s), Some(sig)))
            .unwrap_or((None, None))
    } else {
        (None, None)
    };

    let bt_powered = Command::new("bluetoothctl")
        .arg("show")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_bluetooth_powered(&String::from_utf8_lossy(&o.stdout)));

    let bt_devices = if bt_powered.is_some() {
        let paired = Command::new("bluetoothctl")
            .args(["devices", "Paired"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let connected = Command::new("bluetoothctl")
            .args(["devices", "Connected"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        parse_bt_devices(&paired, &connected)
    } else {
        Vec::new()
    };

    let (tailscale_online, tailscale_ip) = Command::new("tailscale")
        .args(["status", "--self=true"])
        .output()
        .ok()
        .map(|o| {
            if !o.status.success() {
                (Some(false), None)
            } else {
                let (on, ip) = parse_tailscale_status(&String::from_utf8_lossy(&o.stdout));
                (Some(on), ip)
            }
        })
        .unwrap_or((None, None));

    DesktopSnapshot {
        volume_pct,
        muted,
        default_sink_name,
        sinks,
        brightness_pct,
        displays,
        wifi_enabled,
        wifi_ssid,
        wifi_signal,
        bt_powered,
        bt_devices,
        tailscale_online,
        tailscale_ip,
    }
}

pub fn set_asus_profile(profile: &str) -> ActionFeedback {
    let arg = profile.trim().to_ascii_lowercase();
    if let Ok(msg) = crate::rog_g614::send_daemon_cmd(&format!("profile set {arg}")) {
        return ActionFeedback::ok(if msg.is_empty() {
            format!("ROG profile set to {profile}.")
        } else {
            msg
        });
    }
    match Command::new("rogctl").args(["profile", "set", &arg]).output() {
        Ok(out) if out.status.success() => ActionFeedback::ok(format!("ROG profile set to {profile}.")),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            ActionFeedback::err(format!("rogctl profile failed: {err}"))
        }
        Err(e) => ActionFeedback::err(format!("rogctl unavailable: {e}")),
    }
}

pub fn cycle_asus_profile(current: Option<&str>) -> ActionFeedback {
    let idx = current
        .and_then(|c| ASUS_PROFILES.iter().position(|p| p.eq_ignore_ascii_case(c)))
        .map(|i| (i + 1) % ASUS_PROFILES.len())
        .unwrap_or(1);
    set_asus_profile(ASUS_PROFILES[idx])
}

pub fn set_charge_limit(limit: u8) -> ActionFeedback {
    let clamped = limit.clamp(40, 100);
    if let Ok(msg) = crate::rog_g614::send_daemon_cmd(&format!("battery limit {clamped}")) {
        return ActionFeedback::ok(if msg.is_empty() {
            format!("Battery charge limit set to {clamped}%.")
        } else {
            msg
        });
    }
    match Command::new("rogctl")
        .args(["battery", "limit", &clamped.to_string()])
        .output()
    {
        Ok(out) if out.status.success() => {
            ActionFeedback::ok(format!("Battery charge limit set to {clamped}%."))
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            ActionFeedback::err(format!("rogctl battery limit failed: {err}"))
        }
        Err(e) => ActionFeedback::err(format!("rogctl unavailable: {e}")),
    }
}

pub fn cycle_charge_limit(current: Option<u8>) -> ActionFeedback {
    let idx = current
        .and_then(|c| CHARGE_LIMITS.iter().position(|&v| v == c))
        .map(|i| (i + 1) % CHARGE_LIMITS.len())
        .unwrap_or(1);
    set_charge_limit(CHARGE_LIMITS[idx])
}

pub fn step_kbd_brightness(next: bool) -> ActionFeedback {
    let cur = KBD_BRIGHTNESS_STATE.load(Ordering::Relaxed);
    let target = if next { (cur + 1) % 4 } else { (cur + 3) % 4 };
    KBD_BRIGHTNESS_STATE.store(target, Ordering::Relaxed);
    match Command::new("rogctl")
        .args(["aura", "brightness", &target.to_string()])
        .output()
    {
        Ok(o) if o.status.success() => {
            ActionFeedback::ok(format!("ROG Keyboard LEDs: {target}/3 (HID 0x5a)."))
        }
        Ok(o) => ActionFeedback::err(format!(
            "rogctl aura brightness error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("rogctl unavailable: {e}")),
    }
}

pub fn set_kbd_brightness(level: &str) -> ActionFeedback {
    let num: u8 = match level.trim().to_ascii_lowercase().as_str() {
        "off" | "0" => 0,
        "low" | "1" => 1,
        "med" | "medium" | "2" => 2,
        "high" | "max" | "3" => 3,
        _ => 2,
    };
    KBD_BRIGHTNESS_STATE.store(num, Ordering::Relaxed);
    match Command::new("rogctl")
        .args(["aura", "brightness", &num.to_string()])
        .output()
    {
        Ok(o) if o.status.success() => {
            ActionFeedback::ok(format!("ROG Keyboard LEDs set to {level} ({num}/3)."))
        }
        Ok(o) => ActionFeedback::err(format!(
            "rogctl aura brightness error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("rogctl unavailable: {e}")),
    }
}

pub fn step_aura_effect(next: bool) -> ActionFeedback {
    let cur = AURA_EFFECT_STATE.load(Ordering::Relaxed);
    let len = AURA_EFFECTS.len();
    let idx = if next { (cur + 1) % len } else { (cur + len - 1) % len };
    AURA_EFFECT_STATE.store(idx, Ordering::Relaxed);
    set_aura_effect(AURA_EFFECTS[idx])
}

pub fn set_aura_effect(effect: &str) -> ActionFeedback {
    let mode = match effect.trim().to_ascii_lowercase().as_str() {
        "static" => "static",
        "breathe" => "breathe",
        "rainbow-cycle" | "cycle" => "cycle",
        "rainbow-wave" | "wave" => "wave",
        "pulse" => "pulse",
        _ => "static",
    };
    match Command::new("rogctl")
        .args(["aura", "color", "ff0033", mode, "med", "all"])
        .output()
    {
        Ok(o) if o.status.success() => ActionFeedback::ok(format!("ROG Aura RGB set to {effect}.")),
        Ok(o) => ActionFeedback::err(format!(
            "rogctl aura {effect} error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("rogctl unavailable: {e}")),
    }
}

/// Runs a privileged shell snippet via `sudo -n` first (instant if cached/NOPASSWD),
/// falling back to interactive `sudo` prompt only when authentication is required.
fn run_privileged_sh(
    script: &str,
    banner: &str,
    run_interactive: InteractiveRunner<'_>,
) -> Result<(), String> {
    if let Ok(out) = Command::new("sudo")
        .args(["-n", "sh", "-c", script])
        .output()
        && out.status.success()
    {
        return Ok(());
    }
    let rc = run_interactive(&["sudo", "sh", "-c", script], false, banner);
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("sudo command failed (rc={rc})"))
    }
}

pub fn set_cpu_max_freq_mhz(
    target_mhz: u32,
    hw_min_mhz: u32,
    hw_max_mhz: u32,
    run_interactive: InteractiveRunner<'_>,
) -> ActionFeedback {
    let clamped = target_mhz.clamp(hw_min_mhz.max(800), hw_max_mhz.max(800));
    let khz = (clamped as u64) * 1000;
    let script = format!(
        "for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_max_freq; do echo {khz} > \"$f\"; done"
    );
    let banner = format!("Setting CPU max frequency to {:.2} GHz (sudo):", clamped as f64 / 1000.0);
    match run_privileged_sh(&script, &banner, run_interactive) {
        Ok(()) => ActionFeedback::ok(format!("CPU max frequency set to {:.2} GHz.", clamped as f64 / 1000.0)),
        Err(e) => ActionFeedback::err(format!("CPU freq error: {e}")),
    }
}

pub fn set_cpu_boost(enabled: bool, run_interactive: InteractiveRunner<'_>) -> ActionFeedback {
    let val = if enabled { "1" } else { "0" };
    let intel_val = if enabled { "0" } else { "1" };
    let script = format!(
        "if [ -w /sys/devices/system/cpu/cpufreq/boost ]; then echo {val} > /sys/devices/system/cpu/cpufreq/boost; \
         elif [ -w /sys/devices/system/cpu/intel_pstate/no_turbo ]; then echo {intel_val} > /sys/devices/system/cpu/intel_pstate/no_turbo; \
         else for f in /sys/devices/system/cpu/cpu*/cpufreq/boost; do echo {val} > \"$f\"; done; fi"
    );
    let state = if enabled { "ON" } else { "OFF" };
    let banner = format!("Setting CPU Boost {state} (sudo):");
    match run_privileged_sh(&script, &banner, run_interactive) {
        Ok(()) => ActionFeedback::ok(format!("CPU Boost turned {state}.")),
        Err(e) => ActionFeedback::err(format!("CPU Boost error: {e}")),
    }
}

pub fn set_cpu_governor(gov: &str, run_interactive: InteractiveRunner<'_>) -> ActionFeedback {
    if !matches!(gov, "performance" | "powersave" | "schedutil" | "ondemand") {
        return ActionFeedback::err(format!("Unsupported governor: {gov}"));
    }
    let script = format!(
        "for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do echo {gov} > \"$f\"; done"
    );
    let banner = format!("Setting CPU governor to {gov} (sudo):");
    match run_privileged_sh(&script, &banner, run_interactive) {
        Ok(()) => ActionFeedback::ok(format!("CPU governor set to {gov}.")),
        Err(e) => ActionFeedback::err(format!("CPU governor error: {e}")),
    }
}

pub fn reset_cpu_defaults(
    hw_max_mhz: Option<u32>,
    run_interactive: InteractiveRunner<'_>,
) -> ActionFeedback {
    let max_khz = hw_max_mhz.map(|m| (m as u64) * 1000);
    let freq_part = match max_khz {
        Some(khz) => format!(
            "for f in /sys/devices/system/cpu/cpu*/cpufreq/scaling_max_freq; do echo {khz} > \"$f\"; done; "
        ),
        None => String::new(),
    };
    let script = format!(
        "{freq_part}if [ -e /sys/devices/system/cpu/cpufreq/boost ]; then echo 1 > /sys/devices/system/cpu/cpufreq/boost; fi"
    );
    let banner = "Restoring CPU max frequency & Boost ON (sudo):";
    match run_privileged_sh(&script, banner, run_interactive) {
        Ok(()) => ActionFeedback::ok("CPU restored to hardware default (max GHz + Boost ON)."),
        Err(e) => ActionFeedback::err(format!("CPU reset error: {e}")),
    }
}

pub fn adjust_volume(delta_pct: i8) -> ActionFeedback {
    let arg = if delta_pct >= 0 {
        format!("{}%+", delta_pct)
    } else {
        format!("{}%-", delta_pct.unsigned_abs())
    };
    match Command::new("wpctl")
        .args(["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &arg])
        .output()
    {
        Ok(o) if o.status.success() => ActionFeedback::ok(format!("Volume {arg}.")),
        Ok(o) => ActionFeedback::err(format!(
            "wpctl error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("wpctl unavailable: {e}")),
    }
}

pub fn toggle_mute() -> ActionFeedback {
    match Command::new("wpctl")
        .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
        .output()
    {
        Ok(o) if o.status.success() => ActionFeedback::ok("Audio mute toggled."),
        Ok(o) => ActionFeedback::err(format!(
            "wpctl error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("wpctl unavailable: {e}")),
    }
}

pub fn cycle_audio_sink(sinks: &[AudioSink], step: isize) -> ActionFeedback {
    if sinks.len() < 2 {
        return ActionFeedback::info("Only one audio output sink detected.");
    }
    let cur = sinks.iter().position(|s| s.is_default).unwrap_or(0) as isize;
    let len = sinks.len() as isize;
    let next_idx = ((cur + step).rem_euclid(len)) as usize;
    let next = &sinks[next_idx];
    match Command::new("wpctl")
        .args(["set-default", &next.id.to_string()])
        .output()
    {
        Ok(o) if o.status.success() => ActionFeedback::ok(format!("Audio sink: {}", next.name)),
        Ok(o) => ActionFeedback::err(format!(
            "wpctl set-default error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("wpctl unavailable: {e}")),
    }
}

pub fn cycle_display_refresh(output: &DisplayOutput, step: isize) -> ActionFeedback {
    if output.modes.len() < 2 {
        return ActionFeedback::info(format!("{}: only one refresh mode available.", output.name));
    }
    let cur = output.modes.iter().position(|m| m.active).unwrap_or(0) as isize;
    let len = output.modes.len() as isize;
    let next_idx = ((cur + step).rem_euclid(len)) as usize;
    let next = &output.modes[next_idx];
    let arg = format!("output.{}.mode.{}", output.name, next.id);
    match Command::new("kscreen-doctor").arg(&arg).output() {
        Ok(o) if o.status.success() => {
            ActionFeedback::ok(format!("Display {} -> {}", output.name, next.label))
        }
        Ok(o) => ActionFeedback::err(format!(
            "kscreen-doctor error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("kscreen-doctor unavailable: {e}")),
    }
}

pub fn toggle_bt_device(dev: &BtDevice) -> ActionFeedback {
    let action = if dev.connected { "disconnect" } else { "connect" };
    match Command::new("bluetoothctl").args([action, &dev.mac]).output() {
        Ok(o) if o.status.success() => {
            ActionFeedback::ok(format!("Bluetooth {}: {}.", action, dev.name))
        }
        Ok(o) => ActionFeedback::err(format!(
            "bluetoothctl {action} failed: {}",
            String::from_utf8_lossy(&o.stdout).trim()
        )),
        Err(e) => ActionFeedback::err(format!("bluetoothctl unavailable: {e}")),
    }
}

pub fn set_brightness_pct(target_pct: u8) -> ActionFeedback {
    let clamped = target_pct.clamp(5, 100);
    if let Ok(o) = Command::new("brightnessctl")
        .args(["set", &format!("{clamped}%")])
        .output()
        && o.status.success()
    {
        return ActionFeedback::ok(format!("Brightness set to {clamped}%."));
    }
    if let Some(dir) = find_backlight_dir()
        && let Some(max) = read_trimmed(&dir.join("max_brightness")).and_then(|s| s.parse::<f64>().ok())
    {
        let raw = ((clamped as f64 / 100.0) * max).round().max(1.0) as u64;
        if fs::write(dir.join("brightness"), raw.to_string()).is_ok() {
            return ActionFeedback::ok(format!("Brightness set to {clamped}%."));
        }
    }
    ActionFeedback::err("Could not change brightness (brightnessctl/sysfs permission needed).")
}

pub fn adjust_brightness(current: Option<u8>, delta_pct: i8) -> ActionFeedback {
    let base = current.unwrap_or(50) as i16;
    let next = (base + delta_pct as i16).clamp(5, 100) as u8;
    set_brightness_pct(next)
}

pub fn toggle_wifi(currently_on: Option<bool>) -> ActionFeedback {
    let next = if currently_on == Some(true) { "off" } else { "on" };
    match Command::new("nmcli").args(["radio", "wifi", next]).output() {
        Ok(o) if o.status.success() => ActionFeedback::ok(format!("Wi-Fi turned {next}.")),
        Ok(o) => ActionFeedback::err(format!(
            "nmcli error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("nmcli unavailable: {e}")),
    }
}

pub fn toggle_bluetooth(currently_on: Option<bool>) -> ActionFeedback {
    let next = if currently_on == Some(true) { "off" } else { "on" };
    match Command::new("bluetoothctl").args(["power", next]).output() {
        Ok(o) if o.status.success() => ActionFeedback::ok(format!("Bluetooth turned {next}.")),
        Ok(o) => ActionFeedback::err(format!(
            "bluetoothctl error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("bluetoothctl unavailable: {e}")),
    }
}

pub fn toggle_tailscale(
    currently_on: Option<bool>,
    run_interactive: InteractiveRunner<'_>,
) -> ActionFeedback {
    let next = if currently_on == Some(true) { "down" } else { "up" };
    match Command::new("tailscale").arg(next).output() {
        Ok(o) if o.status.success() => ActionFeedback::ok(format!("Tailscale {next}.")),
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if err.to_ascii_lowercase().contains("access denied")
                || err.to_ascii_lowercase().contains("sudo")
            {
                let banner = format!("Running 'sudo tailscale {next}':");
                match run_privileged_sh(&format!("tailscale {next}"), &banner, run_interactive) {
                    Ok(()) => ActionFeedback::ok(format!("Tailscale {next} (sudo).")),
                    Err(e) => ActionFeedback::err(format!("tailscale {next} failed: {e}")),
                }
            } else {
                ActionFeedback::err(format!("tailscale {next} failed: {err}"))
            }
        }
        Err(e) => ActionFeedback::err(format!("tailscale unavailable: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_asus_profile_output() {
        let sample = "Active profile: Balanced\n\nAC profile Performance\nBattery profile Quiet\n";
        assert_eq!(parse_asus_profile(sample).as_deref(), Some("Balanced"));
        assert_eq!(parse_asus_profile("nothing here"), None);
    }

    #[test]
    fn parses_wpctl_volume_and_sinks() {
        assert_eq!(parse_wpctl_volume("Volume: 0.75\n"), Some((75, false)));
        assert_eq!(parse_wpctl_volume("Volume: 1.00 [MUTED]\n"), Some((100, true)));

        let status = r#"
Audio
 ├─ Devices:
 │      44. Family 17h
 ├─ Sinks:
 │  *   52. Built-in Audio Analog Stereo        [vol: 0.80]
 │      61. WH-1000XM5                          [vol: 0.65]
 ├─ Sources:
 │  *   53. Built-in Mic
"#;
        let sinks = parse_wpctl_sinks(status);
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[0].id, 52);
        assert!(sinks[0].is_default);
        assert_eq!(sinks[1].name, "WH-1000XM5");
    }

    #[test]
    fn parses_nmcli_bluetooth_and_tailscale() {
        let wifi = "no:Neighbor:40\nyes:Bahamonde_Roa(5G):84\n";
        assert_eq!(parse_nmcli_wifi(wifi), Some(("Bahamonde_Roa(5G)".to_string(), 84)));
        assert_eq!(parse_bluetooth_powered("Controller AA\n\tPowered: yes\n"), Some(true));
        assert_eq!(
            parse_tailscale_status("100.124.163.48  nixgodosfrfr user@ linux -\n"),
            (true, Some("100.124.163.48".to_string()))
        );
        assert_eq!(parse_tailscale_status("Tailscale is stopped.\n"), (false, None));

        let bt = parse_bt_devices(
            "Device 40:72:18:B5:76:79 WH-CH720N\n",
            "Device 40:72:18:B5:76:79 WH-CH720N\n",
        );
        assert_eq!(bt.len(), 1);
        assert!(bt[0].connected);
        assert_eq!(bt[0].name, "WH-CH720N");

        let ks = "Output: 1 HDMI-A-1 uuid\n\tenabled\n\tModes:  1:1920x1080@60.00!  2:1920x1080@180.00*  3:1920x1080@120.00  4:1280x720@60.00\n";
        let outs = parse_kscreen_outputs(ks);
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].name, "HDMI-A-1");
        assert_eq!(outs[0].active_label, "1920x1080@180Hz");
        assert_eq!(outs[0].modes.len(), 3);
    }
}
