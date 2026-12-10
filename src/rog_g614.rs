use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::catalog::home_dir;

pub const ROG_SOCKET: &str = "/run/rog-g614d.sock";
const ARMOURY_ROOT: &str = "/sys/class/firmware-attributes/asus-armoury/attributes";
const PROFILE_PATH: &str = "/sys/firmware/acpi/platform_profile";

pub const ROG_AURA_MODES: &[&str] = &["static", "breathe", "cycle", "wave", "pulse"];
pub const ROG_AURA_SPEEDS: &[&str] = &["low", "med", "high"];
pub const ROG_AURA_ZONES: &[&str] = &["all", "key1", "key2", "key3", "key4", "lightbar"];

pub const ROG_QUICK_COLORS: &[(&str, [u8; 3])] = &[
    ("ROG Red", [0xff, 0x00, 0x33]),
    ("Cobalt", [0x33, 0x66, 0xff]),
    ("Cyan", [0x00, 0xff, 0xcc]),
    ("Violet", [0xa8, 0x55, 0xf7]),
    ("Amber", [0xff, 0x99, 0x00]),
    ("White", [0xff, 0xff, 0xff]),
];

pub const ROG_FAN_CHANNELS: &[(&str, &str)] = &[
    ("cpu", "CPU Fan"),
    ("gpu", "GPU Fan"),
    ("mid", "Mid Fan"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RogTab {
    Aura = 0,
    Power = 1,
    Fans = 2,
}

impl RogTab {
    pub fn next(self) -> Self {
        match self {
            Self::Aura => Self::Power,
            Self::Power => Self::Fans,
            Self::Fans => Self::Aura,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Aura => Self::Fans,
            Self::Power => Self::Aura,
            Self::Fans => Self::Power,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuraTarget {
    Global,
    Led(usize), // 0..8
}

/// 100% compatible with `~/.config/rog-g614/rgb_presets.json` used by `rog-tui`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RgbPreset {
    pub kind: String, // "aura" | "leds8" | "lamparray"
    pub color: String,
    pub mode: String,
    pub speed: String,
    pub zone: String,
    pub leds: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PowerSlider {
    pub attr: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub step: i32,
}

pub struct RogControlState {
    pub daemon_online: bool,
    pub tab: RogTab,

    // Tab 1: Aura RGB & 8 LEDs (rows 0..=9)
    pub kbd_brightness: u8,
    pub aura_target: AuraTarget,
    pub global_rgb: [u8; 3],
    pub led_rgb: [[u8; 3]; 8],
    pub mode_idx: usize,
    pub speed_idx: usize,
    pub zone_idx: usize,
    pub quick_color_idx: usize,
    pub preset_slot_idx: usize,
    pub last_rgb_kind: String,
    pub presets: [Option<RgbPreset>; 3],
    pub pending_rgb_cmd: Option<String>,
    pub last_rgb_sent: Instant,

    // Tab 2: Armoury Power & MUX (rows 0..=7: 0..5 sliders, 5=Overdrive, 6=BootSound, 7=MUX)
    pub sliders: Vec<PowerSlider>,
    pub panel_overdrive: bool,
    pub boot_sound: bool,
    pub gpu_mux_hybrid: bool,
    pub pending_reboot: bool,

    // Tab 3: Fan curves (8 points per channel)
    pub fan_channel_idx: usize,
    pub fan_points: [(u8, u8); 8],
}

impl Default for RogControlState {
    fn default() -> Self {
        Self::new()
    }
}

impl RogControlState {
    pub fn new() -> Self {
        let mut sliders = vec![
            PowerSlider { attr: "ppt_pl1_spl", label: "CPU PL1 (SPL)", unit: "W", value: 120, min: 30, max: 120, step: 5 },
            PowerSlider { attr: "ppt_pl2_sppt", label: "CPU PL2 (SPPT)", unit: "W", value: 140, min: 65, max: 145, step: 5 },
            PowerSlider { attr: "nv_tgp", label: "GPU TGP", unit: "W", value: 115, min: 65, max: 115, step: 5 },
            PowerSlider { attr: "nv_dynamic_boost", label: "Dynamic Boost", unit: "W", value: 25, min: 5, max: 25, step: 1 },
            PowerSlider { attr: "nv_temp_target", label: "GPU Temp Target", unit: "°C", value: 87, min: 75, max: 87, step: 1 },
        ];
        for s in &mut sliders {
            if let Some((cur, lo, hi)) = read_armoury_bounds(s.attr) {
                s.value = cur;
                if let Some(m) = lo { s.min = m; }
                if let Some(m) = hi { s.max = m; }
            }
        }

        let mut st = Self {
            daemon_online: is_daemon_online(),
            tab: RogTab::Aura,
            kbd_brightness: 2,
            aura_target: AuraTarget::Global,
            global_rgb: [0xff, 0x00, 0x33],
            led_rgb: [
                [0xff, 0x00, 0x33], [0x33, 0x66, 0xff], [0x00, 0xff, 0xcc], [0xa8, 0x55, 0xf7],
                [0xff, 0x00, 0x33], [0x33, 0x66, 0xff], [0x00, 0xff, 0xcc], [0xa8, 0x55, 0xf7],
            ],
            mode_idx: 0,
            speed_idx: 1,
            zone_idx: 0,
            quick_color_idx: 0,
            preset_slot_idx: 0,
            last_rgb_kind: "aura".into(),
            presets: load_presets(&default_presets_path()),
            pending_rgb_cmd: None,
            last_rgb_sent: Instant::now() - Duration::from_secs(1),
            sliders,
            panel_overdrive: read_armoury_i32("panel_overdrive") == Some(1),
            boot_sound: read_armoury_i32("boot_sound") == Some(1),
            gpu_mux_hybrid: read_armoury_i32("gpu_mux_mode") == Some(1),
            pending_reboot: read_pending_reboot(),
            fan_channel_idx: 0,
            fan_points: read_curve_pct(1),
        };
        st.refresh_sysfs();
        st
    }

    pub fn refresh_sysfs(&mut self) {
        self.daemon_online = is_daemon_online();
        for s in &mut self.sliders {
            if let Some((cur, lo, hi)) = read_armoury_bounds(s.attr) {
                s.value = cur;
                if let Some(m) = lo { s.min = m; }
                if let Some(m) = hi { s.max = m; }
            }
        }
        self.panel_overdrive = read_armoury_i32("panel_overdrive") == Some(1);
        self.boot_sound = read_armoury_i32("boot_sound") == Some(1);
        self.gpu_mux_hybrid = read_armoury_i32("gpu_mux_mode") == Some(1);
        self.pending_reboot = read_pending_reboot();
    }

    pub fn reload_fan_curve(&mut self) {
        self.fan_points = read_curve_pct((self.fan_channel_idx + 1) as u8);
    }

    pub fn current_rgb(&self) -> [u8; 3] {
        match self.aura_target {
            AuraTarget::Global => self.global_rgb,
            AuraTarget::Led(i) => self.led_rgb[i.min(7)],
        }
    }

    pub fn current_rgb_mut(&mut self) -> &mut [u8; 3] {
        match self.aura_target {
            AuraTarget::Global => &mut self.global_rgb,
            AuraTarget::Led(i) => &mut self.led_rgb[i.min(7)],
        }
    }

    pub fn aura_cmd(&self) -> String {
        let [r, g, b] = self.global_rgb;
        format!(
            "aura color {:02x}{:02x}{:02x} {} {} {}",
            r, g, b, ROG_AURA_MODES[self.mode_idx], ROG_AURA_SPEEDS[self.speed_idx], ROG_AURA_ZONES[self.zone_idx]
        )
    }

    pub fn leds_cmd(&self) -> String {
        let parts: Vec<String> = self
            .led_rgb
            .iter()
            .enumerate()
            .map(|(i, [r, g, b])| format!("{i}:{r:02x}{g:02x}{b:02x}"))
            .collect();
        format!("aura leds {}", parts.join(","))
    }

    pub fn schedule_live_rgb(&mut self) {
        match self.aura_target {
            AuraTarget::Global => {
                self.last_rgb_kind = "aura".into();
                self.pending_rgb_cmd = Some(self.aura_cmd());
            }
            AuraTarget::Led(_) => {
                self.last_rgb_kind = "leds8".into();
                self.pending_rgb_cmd = Some(self.leds_cmd());
            }
        }
    }

    /// Sends any pending throttled RGB command (~65ms cadence) without blocking key repeat.
    pub fn flush_live_rgb_if_due(&mut self) -> Option<Result<String, String>> {
        if self.last_rgb_sent.elapsed() < Duration::from_millis(65) {
            return None;
        }
        let cmd = self.pending_rgb_cmd.take()?;
        self.last_rgb_sent = Instant::now();
        Some(send_daemon_cmd(&cmd))
    }

    pub fn fan_curve_cmd(&self) -> String {
        let ch = ROG_FAN_CHANNELS[self.fan_channel_idx.min(2)].0;
        let spec = self
            .fan_points
            .iter()
            .map(|(t, p)| format!("{t}:{p}"))
            .collect::<Vec<_>>()
            .join(",");
        format!("fan set {ch} {spec}")
    }

    pub fn save_preset(&mut self, slot: usize) -> Result<String, String> {
        let slot = slot.min(2);
        let [r, g, b] = self.global_rgb;
        let preset = RgbPreset {
            kind: self.last_rgb_kind.clone(),
            color: format!("#{r:02x}{g:02x}{b:02x}"),
            mode: ROG_AURA_MODES[self.mode_idx].to_string(),
            speed: ROG_AURA_SPEEDS[self.speed_idx].to_string(),
            zone: ROG_AURA_ZONES[self.zone_idx].to_string(),
            leds: self
                .led_rgb
                .iter()
                .map(|[lr, lg, lb]| format!("#{lr:02x}{lg:02x}{lb:02x}"))
                .collect(),
        };
        self.presets[slot] = Some(preset);
        save_presets(&self.presets, &default_presets_path())
            .map(|()| format!("Preset {} guardado ({}).", slot + 1, self.last_rgb_kind))
            .map_err(|e| format!("Error guardando preset: {e}"))
    }

    pub fn load_preset(&mut self, slot: usize) -> Result<String, String> {
        let slot = slot.min(2);
        let Some(preset) = self.presets[slot].clone() else {
            return Err(format!("Preset {} vacío — pulsa [s] para guardar el RGB actual.", slot + 1));
        };
        if let Some(rgb) = parse_hex_rgb(&preset.color) {
            self.global_rgb = rgb;
        }
        if preset.leds.len() == 8 {
            for (i, hx) in preset.leds.iter().enumerate() {
                if let Some(rgb) = parse_hex_rgb(hx) {
                    self.led_rgb[i] = rgb;
                }
            }
        }
        if let Some(idx) = ROG_AURA_MODES.iter().position(|&m| m == preset.mode) {
            self.mode_idx = idx;
        }
        if let Some(idx) = ROG_AURA_SPEEDS.iter().position(|&s| s == preset.speed) {
            self.speed_idx = idx;
        }
        if let Some(idx) = ROG_AURA_ZONES.iter().position(|&z| z == preset.zone) {
            self.zone_idx = idx;
        }
        self.last_rgb_kind = preset.kind.clone();
        let cmd = match preset.kind.as_str() {
            "leds8" => self.leds_cmd(),
            "lamparray" => {
                let [r, g, b] = self.global_rgb;
                format!("aura lamparray {r:02x}{g:02x}{b:02x} 255")
            }
            _ => self.aura_cmd(),
        };
        send_daemon_cmd(&cmd)
    }
}

pub fn is_daemon_online() -> bool {
    Path::new(ROG_SOCKET).exists()
}

pub fn send_daemon_cmd(cmd: &str) -> Result<String, String> {
    let mut stream = UnixStream::connect(ROG_SOCKET)
        .map_err(|e| format!("rog-g614d no disponible ({e})"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    stream
        .write_all(format!("{}\n", cmd.trim()).as_bytes())
        .map_err(|e| e.to_string())?;
    let mut resp = String::new();
    stream.read_to_string(&mut resp).map_err(|e| e.to_string())?;
    parse_daemon_response(&resp)
}

pub fn parse_daemon_response(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if let Some(body) = trimmed.strip_prefix("OK") {
        Ok(body.trim().to_string())
    } else if let Some(body) = trimmed.strip_prefix("ERR") {
        Err(body.trim().to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

/// Reads the live ACPI platform profile (`Quiet` / `Balanced` / `Performance`) directly from sysfs.
pub fn read_platform_profile_pretty() -> Option<String> {
    let raw = fs::read_to_string(PROFILE_PATH).ok()?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "quiet" | "low-power" => Some("Quiet".to_string()),
        "balanced" => Some("Balanced".to_string()),
        "performance" => Some("Performance".to_string()),
        other if !other.is_empty() => Some(other.to_string()),
        _ => None,
    }
}

fn read_trimmed(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_armoury_i32(attr: &str) -> Option<i32> {
    read_trimmed(Path::new(ARMOURY_ROOT).join(attr).join("current_value"))?.parse().ok()
}

fn read_armoury_bounds(attr: &str) -> Option<(i32, Option<i32>, Option<i32>)> {
    let dir = Path::new(ARMOURY_ROOT).join(attr);
    let cur = read_trimmed(dir.join("current_value"))?.parse::<i32>().ok()?;
    let lo = read_trimmed(dir.join("min_value")).and_then(|s| s.parse::<i32>().ok());
    let hi = read_trimmed(dir.join("max_value")).and_then(|s| s.parse::<i32>().ok());
    Some((cur, lo, hi))
}

fn read_pending_reboot() -> bool {
    read_trimmed(Path::new(ARMOURY_ROOT).join("pending_reboot")).as_deref() == Some("1")
}

fn find_hwmon_by_name(target: &str) -> Option<PathBuf> {
    for entry in fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
        let p = entry.path();
        if read_trimmed(p.join("name")).as_deref() == Some(target) {
            return Some(p);
        }
    }
    None
}

fn read_curve_pct(ch: u8) -> [(u8, u8); 8] {
    let fallback = [
        (30, 0), (45, 10), (55, 25), (65, 40),
        (75, 60), (82, 75), (88, 90), (93, 100),
    ];
    let Some(hwmon) = find_hwmon_by_name("asus_custom_fan_curve") else {
        return fallback;
    };
    let mut out = fallback;
    for (i, slot) in out.iter_mut().enumerate() {
        let idx = i + 1;
        let t = read_trimmed(hwmon.join(format!("pwm{ch}_auto_point{idx}_temp")))
            .and_then(|s| s.parse::<u8>().ok());
        let pwm = read_trimmed(hwmon.join(format!("pwm{ch}_auto_point{idx}_pwm")))
            .and_then(|s| s.parse::<u8>().ok());
        if let (Some(temp_c), Some(pwm_v)) = (t, pwm) {
            let pct = ((pwm_v as u16 * 100 + 127) / 255) as u8;
            *slot = (temp_c, pct);
        }
    }
    out
}

pub fn default_presets_path() -> PathBuf {
    home_dir().join(".config/rog-g614/rgb_presets.json")
}

pub fn load_presets(path: &Path) -> [Option<RgbPreset>; 3] {
    let Ok(raw) = fs::read_to_string(path) else {
        return [None, None, None];
    };
    let Ok(vec) = serde_json::from_str::<Vec<Option<RgbPreset>>>(&raw) else {
        return [None, None, None];
    };
    [
        vec.first().cloned().flatten(),
        vec.get(1).cloned().flatten(),
        vec.get(2).cloned().flatten(),
    ]
}

pub fn save_presets(slots: &[Option<RgbPreset>; 3], path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(&slots.to_vec())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    fs::write(path, json)
}

pub fn parse_hex_rgb(hex: &str) -> Option<[u8; 3]> {
    let s = hex.trim().trim_start_matches('#');
    // Byte slicing below panics on non-ASCII input; from_str_radix also accepts a leading '+'.
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some([r, g, b])
}

/// Renders an 8-point fan curve into a crisp Braille chart (`w_cells` x `h_cells`).
pub fn render_fan_curve_braille(points: &[(u8, u8); 8], w_cells: usize, h_cells: usize) -> Vec<String> {
    const BITS: [[u32; 2]; 4] = [
        [0x01, 0x08],
        [0x02, 0x10],
        [0x04, 0x20],
        [0x40, 0x80],
    ];
    let pw = (w_cells * 2).max(2);
    let ph = (h_cells * 4).max(4);
    let mut mask = vec![vec![0u32; w_cells]; h_cells];

    let map_pt = |(t, p): (u8, u8)| -> (f64, f64) {
        let tx = ((t.clamp(25, 100) as f64 - 25.0) / 75.0) * (pw - 1) as f64;
        let py = (1.0 - (p.min(100) as f64 / 100.0)) * (ph - 1) as f64;
        (tx, py)
    };

    for seg in points.windows(2) {
        let (x0, y0) = map_pt(seg[0]);
        let (x1, y1) = map_pt(seg[1]);
        let steps = ((x1 - x0).hypot(y1 - y0) * 1.5).max(1.0) as usize;
        for i in 0..=steps {
            let u = i as f64 / steps as f64;
            let px = (x0 + (x1 - x0) * u).round().clamp(0.0, (pw - 1) as f64) as usize;
            let py = (y0 + (y1 - y0) * u).round().clamp(0.0, (ph - 1) as f64) as usize;
            mask[py / 4][px / 2] |= BITS[py % 4][px % 2];
        }
    }

    mask.into_iter()
        .map(|row| {
            row.into_iter()
                .map(|m| char::from_u32(0x2800 | m).unwrap_or('⠀'))
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_rog_daemon_commands_and_parses_responses() {
        assert_eq!(parse_daemon_response("OK Perfil aplicado: quiet"), Ok("Perfil aplicado: quiet".into()));
        assert_eq!(parse_daemon_response("ERR Comando vacío"), Err("Comando vacío".into()));
        assert_eq!(parse_hex_rgb("#00ffcc"), Some([0x00, 0xff, 0xcc]));
        assert_eq!(parse_hex_rgb("bad"), None);
        assert_eq!(parse_hex_rgb("aé€"), None); // 1+2+3 = 6 bytes, &s[0..2] splits 'é': used to panic
        assert_eq!(parse_hex_rgb("+f+f+f"), None);

        let st = RogControlState::new();
        assert!(st.aura_cmd().starts_with("aura color "));
        assert!(st.leds_cmd().starts_with("aura leds 0:"));
        assert!(st.fan_curve_cmd().starts_with("fan set cpu "));

        let chart = render_fan_curve_braille(&st.fan_points, 24, 6);
        assert_eq!(chart.len(), 6);
        assert!(chart.iter().any(|l| l.chars().any(|c| c != '⠀')));
    }
}
