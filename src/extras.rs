use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use image::imageops::FilterType;

use crate::catalog::home_dir;
use crate::control::ActionFeedback;

// ── Multimedia (MPRIS2 over D-Bus + Pear Desktop API + Pixel-Art Cover) ────

const PEAR_API_BASE: &str = "http://127.0.0.1:26538/api/v1";
const ART_GRID_W: usize = 48;
const ART_GRID_H: usize = 48; // high-res square source for crisp half-block ('▀') rendering

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumArt {
    pub source_url: String,
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<(u8, u8, u8)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaSource {
    #[default]
    None,
    Mpris,
    PearApi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    PlayPause,
    Stop,
    Previous,
    Next,
    SeekDeltaSec(i64),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaSnapshot {
    pub source: MediaSource,
    pub bus_name: Option<String>,
    pub available_players: Vec<String>,
    pub player_label: String,
    pub status: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    pub art: Option<AlbumArt>,
    pub position_sec: Option<u64>,
    pub duration_sec: Option<u64>,
    pub pear_installed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MprisMeta {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub length_us: Option<u64>,
    pub art_url: String,
}

pub fn format_duration_mmss(total_sec: u64) -> String {
    let hrs = total_sec / 3600;
    let mins = (total_sec % 3600) / 60;
    let secs = total_sec % 60;
    if hrs > 0 {
        format!("{hrs}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

fn player_priority(bus: &str) -> u8 {
    let lower = bus.to_ascii_lowercase();
    if lower.contains("pear") || lower.contains("youtube") {
        0
    } else if lower.contains("spotify") || lower.contains("mpv") || lower.contains("vlc") {
        1
    } else if lower.contains("firefox") || lower.contains("zen") || lower.contains("chromium") {
        2
    } else {
        3
    }
}

pub fn parse_mpris_bus_list_all(output: &str) -> Vec<String> {
    let mut players: Vec<String> = output
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|name| name.starts_with("org.mpris.MediaPlayer2."))
        .map(|s| s.to_string())
        .collect();
    players.sort_by_key(|b| (player_priority(b), b.clone()));
    players.dedup();
    players
}

pub fn parse_mpris_bus_list(output: &str) -> Option<String> {
    parse_mpris_bus_list_all(output).into_iter().next()
}

pub fn parse_mpris_metadata(output: &str) -> MprisMeta {
    let mut meta = MprisMeta::default();
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("xesam:title:") {
            meta.title = rest.trim().to_string();
        } else if let Some(rest) = trimmed.strip_prefix("xesam:artist:") {
            meta.artist = rest.trim().to_string();
        } else if let Some(rest) = trimmed.strip_prefix("xesam:album:") {
            meta.album = rest.trim().to_string();
        } else if let Some(rest) = trimmed.strip_prefix("mpris:artUrl:") {
            meta.art_url = rest.trim().to_string();
        } else if let Some(rest) = trimmed.strip_prefix("mpris:length:") {
            meta.length_us = rest.trim().parse::<u64>().ok();
        }
    }
    meta
}

pub fn parse_pear_song_json(body: &str) -> Option<MediaSnapshot> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let title = v.get("title")?.as_str()?.trim().to_string();
    if title.is_empty() {
        return None;
    }
    let artist = v
        .get("artist")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let album = v
        .get("album")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let is_paused = v
        .get("isPaused")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let duration_sec = v
        .get("songDuration")
        .and_then(|x| x.as_f64())
        .filter(|&d| d > 0.0)
        .map(|d| d.round() as u64);
    let position_sec = v
        .get("elapsedSeconds")
        .and_then(|x| x.as_f64())
        .filter(|&p| p >= 0.0)
        .map(|p| p.round() as u64);
    let art_url = v
        .get("imageSrc")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    Some(MediaSnapshot {
        source: MediaSource::PearApi,
        bus_name: None,
        available_players: Vec::new(),
        player_label: "Pear Desktop".to_string(),
        status: if is_paused { "Paused" } else { "Playing" }.to_string(),
        title,
        artist,
        album,
        art_url,
        art: None,
        position_sec,
        duration_sec,
        pear_installed: true,
    })
}

fn fnv1a_hex(input: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file://")?;
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some(PathBuf::from(String::from_utf8_lossy(&out).into_owned()))
}

fn fetch_art_bytes(art_url: &str) -> Option<Vec<u8>> {
    if art_url.starts_with("file://") {
        let path = decode_file_uri(art_url)?;
        return fs::read(path).ok();
    }
    if art_url.starts_with("https://") || art_url.starts_with("http://") {
        let cache_dir = PathBuf::from("/tmp/cupula_art_cache");
        let _ = fs::create_dir_all(&cache_dir);
        let cache_path = cache_dir.join(format!("{}.img", fnv1a_hex(art_url)));
        if let Ok(bytes) = fs::read(&cache_path)
            && !bytes.is_empty()
        {
            return Some(bytes);
        }
        let ok = Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "3",
                "-o",
                &cache_path.to_string_lossy(),
                art_url,
            ])
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            return fs::read(&cache_path).ok().filter(|b| !b.is_empty());
        }
    }
    None
}

fn decode_art_pixels(bytes: &[u8], width: usize, height: usize, source_url: String) -> Option<AlbumArt> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img.resize_exact(width as u32, height as u32, FilterType::Lanczos3);
    let rgb = resized.to_rgb8();
    let pixels = rgb.pixels().map(|p| (p[0], p[1], p[2])).collect();
    Some(AlbumArt {
        source_url,
        width,
        height,
        pixels,
    })
}

pub fn load_album_art_cached(art_url: &str) -> Option<AlbumArt> {
    if art_url.is_empty() {
        return None;
    }
    static CACHE: OnceLock<Mutex<Option<AlbumArt>>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = lock.lock()
        && let Some(art) = guard.as_ref()
        && art.source_url == art_url
    {
        return Some(art.clone());
    }
    let bytes = fetch_art_bytes(art_url)?;
    let art = decode_art_pixels(&bytes, ART_GRID_W, ART_GRID_H, art_url.to_string())?;
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(art.clone());
    }
    Some(art)
}

fn is_pear_installed() -> bool {
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    *INSTALLED.get_or_init(|| {
        Command::new("sh")
            .args(["-c", "command -v pear-desktop >/dev/null 2>&1"])
            .status()
            .is_ok_and(|s| s.success())
    })
}

fn sample_pear_api() -> Option<MediaSnapshot> {
    let out = Command::new("curl")
        .args(["-fsS", "--max-time", "1", &format!("{PEAR_API_BASE}/song")])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_pear_song_json(&String::from_utf8_lossy(&out.stdout))
}

fn pretty_player_label(bus: &str) -> String {
    let raw = bus
        .strip_prefix("org.mpris.MediaPlayer2.")
        .unwrap_or(bus)
        .split('.')
        .next()
        .unwrap_or("player");
    match raw.to_ascii_lowercase().as_str() {
        "firefox" => "Zen / Firefox".to_string(),
        "chromium" => "Chromium / Pear".to_string(),
        "pear-desktop" | "youtube-music" => "Pear Desktop".to_string(),
        "spotify" => "Spotify".to_string(),
        other => other.to_string(),
    }
}

pub fn sample_media(preferred_bus: Option<&str>) -> MediaSnapshot {
    let pear_installed = is_pear_installed();

    let available_players = Command::new("busctl")
        .args(["--user", "list", "--no-legend"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_mpris_bus_list_all(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    // 1. If user hasn't forced a specific non-Pear MPRIS bus, check Pear Desktop local API first
    if preferred_bus.is_none()
        && let Some(mut snap) = sample_pear_api()
    {
        snap.available_players = available_players;
        snap.pear_installed = pear_installed;
        snap.art = load_album_art_cached(&snap.art_url);
        return snap;
    }

    // 2. Otherwise query MPRIS2 over D-Bus
    let selected_bus = preferred_bus
        .and_then(|pref| available_players.iter().find(|b| b.as_str() == pref).cloned())
        .or_else(|| available_players.first().cloned());

    let Some(bus) = selected_bus else {
        return MediaSnapshot {
            pear_installed,
            ..MediaSnapshot::default()
        };
    };

    let status = Command::new("qdbus")
        .args([
            &bus,
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player.PlaybackStatus",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "Stopped".to_string());

    let meta = Command::new("qdbus")
        .args([
            &bus,
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player.Metadata",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_mpris_metadata(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    let position_sec = Command::new("qdbus")
        .args([
            &bus,
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player.Position",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().ok())
        .filter(|&p| p >= 0)
        .map(|p| (p as u64) / 1_000_000);

    let duration_sec = meta
        .length_us
        .filter(|&l| l > 0)
        .map(|l| l / 1_000_000);
    let art = load_album_art_cached(&meta.art_url);

    MediaSnapshot {
        source: MediaSource::Mpris,
        player_label: pretty_player_label(&bus),
        bus_name: Some(bus),
        available_players,
        status,
        title: meta.title,
        artist: meta.artist,
        album: meta.album,
        art_url: meta.art_url,
        art,
        position_sec,
        duration_sec,
        pear_installed,
    }
}

pub fn run_media_action(media: &MediaSnapshot, action: MediaAction) -> ActionFeedback {
    if media.source == MediaSource::PearApi {
        let (endpoint, body, label) = match action {
            MediaAction::PlayPause => ("toggle-play", None, "Play/Pause"),
            MediaAction::Stop => ("pause", None, "Pause/Stop"),
            MediaAction::Previous => ("previous", None, "Previous"),
            MediaAction::Next => ("next", None, "Next"),
            MediaAction::SeekDeltaSec(sec) if sec >= 0 => (
                "go-forward",
                Some(format!("{{\"seconds\":{sec}}}")),
                "Seek forward",
            ),
            MediaAction::SeekDeltaSec(sec) => (
                "go-back",
                Some(format!("{{\"seconds\":{}}}", sec.unsigned_abs())),
                "Seek back",
            ),
        };
        let url = format!("{PEAR_API_BASE}/{endpoint}");
        let mut cmd = Command::new("curl");
        cmd.args(["-fsS", "--max-time", "2", "-X", "POST"]);
        if let Some(payload) = body {
            cmd.args(["-H", "Content-Type: application/json", "-d", &payload]);
        }
        cmd.arg(&url);
        return match cmd.output() {
            Ok(o) if o.status.success() => ActionFeedback::ok(format!("Pear Desktop: {label}.")),
            Ok(o) => ActionFeedback::err(format!(
                "Pear API error: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            )),
            Err(e) => ActionFeedback::err(format!("curl unavailable: {e}")),
        };
    }

    let Some(bus) = media.bus_name.as_deref() else {
        return ActionFeedback::info("No active media player detected. Press [L] to open Pear Desktop.");
    };
    match action {
        MediaAction::SeekDeltaSec(sec) => {
            let offset_us = (sec * 1_000_000).to_string();
            match Command::new("qdbus")
                .args([
                    bus,
                    "/org/mpris/MediaPlayer2",
                    "org.mpris.MediaPlayer2.Player.Seek",
                    &offset_us,
                ])
                .output()
            {
                Ok(o) if o.status.success() => {
                    ActionFeedback::ok(format!("Media: Seek {sec:+}s."))
                }
                Ok(o) => ActionFeedback::err(format!(
                    "MPRIS Seek error: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                )),
                Err(e) => ActionFeedback::err(format!("qdbus unavailable: {e}")),
            }
        }
        _ => {
            let method = match action {
                MediaAction::PlayPause => "PlayPause",
                MediaAction::Stop => "Stop",
                MediaAction::Previous => "Previous",
                MediaAction::Next => "Next",
                MediaAction::SeekDeltaSec(_) => unreachable!(),
            };
            run_media_cmd(Some(bus), method)
        }
    }
}

pub fn run_media_cmd(bus_name: Option<&str>, method: &str) -> ActionFeedback {
    let Some(bus) = bus_name else {
        return ActionFeedback::info("No active MPRIS media player detected.");
    };
    let full = format!("org.mpris.MediaPlayer2.Player.{method}");
    match Command::new("qdbus")
        .args([bus, "/org/mpris/MediaPlayer2", &full])
        .output()
    {
        Ok(o) if o.status.success() => ActionFeedback::ok(format!("Media: {method}.")),
        Ok(o) => ActionFeedback::err(format!(
            "MPRIS {method} error: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("qdbus unavailable: {e}")),
    }
}

pub fn launch_pear_desktop() -> ActionFeedback {
    match Command::new("pear-desktop")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => ActionFeedback::ok("Launching Pear Desktop..."),
        Err(e) => ActionFeedback::err(format!("Could not launch pear-desktop: {e}")),
    }
}

// ── Block Devices & USB Mount/Unmount (lsblk + udisksctl) ──────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockDevice {
    pub name: String,
    pub size: String,
    pub fstype: String,
    pub mountpoint: String,
    pub removable: bool,
    pub label: String,
}

impl BlockDevice {
    pub fn is_mounted(&self) -> bool {
        !self.mountpoint.is_empty()
    }
}

/// Parses `lsblk -P -o NAME,SIZE,FSTYPE,MOUNTPOINT,RM,TYPE,LABEL`.
pub fn parse_lsblk_pairs(output: &str) -> Vec<BlockDevice> {
    let mut devs = Vec::new();
    for line in output.lines() {
        let mut name = String::new();
        let mut size = String::new();
        let mut fstype = String::new();
        let mut mountpoint = String::new();
        let mut rm = false;
        let mut dev_type = String::new();
        let mut label = String::new();

        // Parse KEY="VAL" tokens cleanly
        let mut rest = line.trim();
        while !rest.is_empty() {
            let Some((key, after_eq)) = rest.split_once('=') else {
                break;
            };
            let after_q = after_eq.strip_prefix('"').unwrap_or(after_eq);
            let (val, next_rest) = match after_q.split_once('"') {
                Some((v, r)) => (v, r.trim_start()),
                None => (after_q, ""),
            };
            match key.trim() {
                "NAME" => name = val.to_string(),
                "SIZE" => size = val.to_string(),
                "FSTYPE" => fstype = val.to_string(),
                "MOUNTPOINT" => mountpoint = val.to_string(),
                "RM" => rm = val == "1",
                "TYPE" => dev_type = val.to_string(),
                "LABEL" => label = val.to_string(),
                _ => {}
            }
            rest = next_rest;
        }

        if (dev_type == "part" || (dev_type == "disk" && rm)) && !name.is_empty() && !name.starts_with("zram") {
            devs.push(BlockDevice {
                name,
                size,
                fstype,
                mountpoint,
                removable: rm,
                label,
            });
        }
    }
    devs
}

pub fn sample_block_devices() -> Vec<BlockDevice> {
    Command::new("lsblk")
        .args(["-P", "-o", "NAME,SIZE,FSTYPE,MOUNTPOINT,RM,TYPE,LABEL"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_lsblk_pairs(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

pub fn toggle_mount_device(dev: &BlockDevice) -> ActionFeedback {
    if matches!(dev.mountpoint.as_str(), "/" | "/boot" | "/nix" | "/nix/store" | "[SWAP]") {
        return ActionFeedback::err(format!("Refusing to unmount critical system path {}.", dev.mountpoint));
    }
    let dev_path = format!("/dev/{}", dev.name);
    let sub = if dev.is_mounted() { "unmount" } else { "mount" };
    match Command::new("udisksctl")
        .args([sub, "-b", &dev_path])
        .output()
    {
        Ok(o) if o.status.success() => {
            let msg = String::from_utf8_lossy(&o.stdout).trim().to_string();
            ActionFeedback::ok(if msg.is_empty() {
                format!("{dev_path}: {sub}ed.")
            } else {
                msg
            })
        }
        Ok(o) => ActionFeedback::err(format!(
            "udisksctl {sub} failed: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("udisksctl unavailable: {e}")),
    }
}

// ── Power & Session Actions ────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerAction {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub summary: &'static str,
    pub confirm: bool,
}

pub const POWER_ACTIONS: &[PowerAction] = &[
    PowerAction {
        id: "lock",
        name: "Lock Session",
        icon: "◈",
        summary: "loginctl lock-session",
        confirm: false,
    },
    PowerAction {
        id: "suspend",
        name: "Suspend (Sleep)",
        icon: "☾",
        summary: "systemctl suspend",
        confirm: true,
    },
    PowerAction {
        id: "reboot",
        name: "Reboot PC",
        icon: "↻",
        summary: "systemctl reboot",
        confirm: true,
    },
    PowerAction {
        id: "bios",
        name: "Reboot to BIOS/UEFI",
        icon: "⚙",
        summary: "systemctl reboot --firmware-setup",
        confirm: true,
    },
    PowerAction {
        id: "poweroff",
        name: "Power Off",
        icon: "⏻",
        summary: "systemctl poweroff",
        confirm: true,
    },
];

pub fn run_power_action(action: &PowerAction) -> ActionFeedback {
    let res = match action.id {
        "lock" => Command::new("loginctl").arg("lock-session").output(),
        "suspend" => Command::new("systemctl").arg("suspend").output(),
        "reboot" => Command::new("systemctl").arg("reboot").output(),
        "bios" => Command::new("systemctl")
            .args(["reboot", "--firmware-setup"])
            .output(),
        "poweroff" => Command::new("systemctl").arg("poweroff").output(),
        other => return ActionFeedback::err(format!("Unknown power action: {other}")),
    };
    match res {
        Ok(o) if o.status.success() => ActionFeedback::ok(format!("Executed: {}.", action.name)),
        Ok(o) => ActionFeedback::err(format!(
            "{} failed: {}",
            action.name,
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => ActionFeedback::err(format!("{} error: {e}", action.name)),
    }
}

// ── Quick Scratchpad Notes (~/.local/share/cupula/notes.md) ────────────────

pub fn notes_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("cupula").join("notes.md");
    }
    home_dir()
        .join(".local")
        .join("share")
        .join("cupula")
        .join("notes.md")
}

pub fn load_notes() -> Vec<String> {
    let path = notes_path();
    match fs::read_to_string(&path) {
        Ok(content) if !content.is_empty() => content.lines().map(|l| l.to_string()).collect(),
        _ => vec![String::new()],
    }
}

pub fn save_notes(lines: &[String]) -> std::io::Result<PathBuf> {
    let path = notes_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, lines.join("\n"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mpris_bus_and_metadata() {
        let buses = "org.kde.kwin 123 kwin\norg.mpris.MediaPlayer2.firefox.instance_1 456 zen\norg.mpris.MediaPlayer2.pear-desktop 789 pear\n";
        assert_eq!(
            parse_mpris_bus_list(buses).as_deref(),
            Some("org.mpris.MediaPlayer2.pear-desktop")
        );
        let meta = "xesam:artist: Pink Floyd\nxesam:title: Time\nxesam:album: Dark Side\nmpris:length: 421000000\nmpris:artUrl: file:///tmp/cover.png\n";
        let parsed = parse_mpris_metadata(meta);
        assert_eq!(parsed.title, "Time");
        assert_eq!(parsed.artist, "Pink Floyd");
        assert_eq!(parsed.album, "Dark Side");
        assert_eq!(parsed.length_us, Some(421_000_000));
        assert_eq!(parsed.art_url, "file:///tmp/cover.png");
    }

    #[test]
    fn parses_pear_api_song_json_and_formats_duration() {
        let raw = r#"{"title":"Breathe","artist":"Pink Floyd","album":"DSOTM","songDuration":169,"elapsedSeconds":42,"isPaused":false,"imageSrc":"https://lh3.googleusercontent.com/art"}"#;
        let snap = parse_pear_song_json(raw).expect("valid pear json");
        assert_eq!(snap.source, MediaSource::PearApi);
        assert_eq!(snap.title, "Breathe");
        assert_eq!(snap.artist, "Pink Floyd");
        assert_eq!(snap.album, "DSOTM");
        assert_eq!(snap.duration_sec, Some(169));
        assert_eq!(snap.position_sec, Some(42));
        assert_eq!(snap.status, "Playing");
        assert_eq!(format_duration_mmss(169), "02:49");
        assert_eq!(format_duration_mmss(3665), "1:01:05");
    }

    #[test]
    fn parses_lsblk_pairs_and_protects_root_mount() {
        let sample = "NAME=\"nvme0n1p1\" SIZE=\"1.9T\" FSTYPE=\"ext4\" MOUNTPOINT=\"/mnt/data\" RM=\"0\" TYPE=\"part\" LABEL=\"DATA\"\n\
                      NAME=\"sda1\" SIZE=\"64G\" FSTYPE=\"exfat\" MOUNTPOINT=\"\" RM=\"1\" TYPE=\"part\" LABEL=\"BACKUP_USB\"\n";
        let devs = parse_lsblk_pairs(sample);
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].mountpoint, "/mnt/data");
        assert!(devs[1].removable);
        assert!(!devs[1].is_mounted());
    }
}
