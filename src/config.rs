use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::catalog::home_dir;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct CupulaConfig {
    #[serde(default)]
    pub extra_services: Vec<CustomServiceConfig>,
    #[serde(default)]
    pub extra_tools: Vec<CustomToolConfig>,
    #[serde(default)]
    pub scenes: Vec<SceneConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomServiceConfig {
    pub id: String,
    pub name: String,
    /// "ai" or "dsh"
    #[serde(default = "default_section")]
    pub section: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    /// "daemon", "systemd_user", or "systemd_system"
    #[serde(default = "default_kind")]
    pub kind: String,
    pub unit_or_bin: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub web_url: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub pkill_pattern: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomToolConfig {
    pub id: String,
    pub name: String,
    #[serde(default = "default_tool_icon")]
    pub icon: String,
    pub command: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default = "default_true")]
    pub pause: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SceneConfig {
    pub id: String,
    pub name: String,
    #[serde(default = "default_scene_icon")]
    pub icon: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub stop_services: Vec<String>,
    #[serde(default)]
    pub start_services: Vec<String>,
    #[serde(default)]
    pub run_tools: Vec<String>,
    #[serde(default)]
    pub asus_profile: Option<String>,
    #[serde(default)]
    pub brightness_pct: Option<u8>,
}

fn default_section() -> String {
    "dsh".to_string()
}

fn default_icon() -> String {
    "*".to_string()
}

fn default_kind() -> String {
    "systemd_user".to_string()
}

fn default_tool_icon() -> String {
    "!".to_string()
}

fn default_scene_icon() -> String {
    "*".to_string()
}

fn default_true() -> bool {
    true
}

pub fn config_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("cupula").join("config.toml");
    }
    home_dir().join(".config").join("cupula").join("config.toml")
}

pub fn parse_config_toml(raw: &str) -> Result<CupulaConfig, toml::de::Error> {
    toml::from_str::<CupulaConfig>(raw)
}

pub fn load_config() -> CupulaConfig {
    let path = config_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return CupulaConfig::default();
    };
    parse_config_toml(&raw).unwrap_or_default()
}

pub fn save_config(cfg: &CupulaConfig) -> std::io::Result<PathBuf> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = toml::to_string_pretty(cfg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, &path)?;
    Ok(path)
}

pub fn sample_config_toml() -> &'static str {
    r#"# Cúpula Central — User Configuration (~/.config/cupula/config.toml)

# Example: add a custom service to Local AI ("ai") or DSH & Services ("dsh")
# [[extra_services]]
# id = "my-api"
# name = "My API"
# section = "dsh"
# icon = "*"
# kind = "systemd_user" # "daemon" | "systemd_user" | "systemd_system"
# unit_or_bin = "my-api.service"
# port = 9000
# url = "http://127.0.0.1:9000"
# web_url = "http://127.0.0.1:9000"
# note = "Custom local API"

# Example: add a custom quick tool
# [[extra_tools]]
# id = "nix-gc"
# name = "Nix GC"
# icon = "~"
# command = "nix-collect-garbage -d"
# summary = "Free old Nix generations"
# note = "Runs garbage collection interactively"
# confirm = true
# pause = true

# Example: define a custom 1-key scene
# [[scenes]]
# id = "stream"
# name = "Modo Stream"
# icon = "+"
# summary = "Performance + GPU Recorder, stop heavy LLMs"
# confirm = true
# stop_services = ["gemma", "qwen", "comfyui"]
# start_services = ["gpu-recorder"]
# asus_profile = "Performance"
"#
}

pub fn init_sample_config() -> std::io::Result<PathBuf> {
    let path = config_path();
    if path.exists() {
        return Ok(path);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, sample_config_toml())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sample_and_custom_toml() {
        let parsed = parse_config_toml(sample_config_toml()).expect("sample valid");
        assert!(parsed.extra_services.is_empty());

        let custom = r#"
[[extra_services]]
id = "demo"
name = "Demo"
section = "ai"
kind = "daemon"
unit_or_bin = "demo-bin"
port = 9999

[[scenes]]
id = "focus"
name = "Focus"
stop_services = ["comfyui"]
asus_profile = "Quiet"
brightness_pct = 50
"#;
        let cfg = parse_config_toml(custom).expect("custom valid");
        assert_eq!(cfg.extra_services.len(), 1);
        assert_eq!(cfg.extra_services[0].port, 9999);
        assert_eq!(cfg.scenes.len(), 1);
        assert_eq!(cfg.scenes[0].asus_profile.as_deref(), Some("Quiet"));
        assert_eq!(cfg.scenes[0].brightness_pct, Some(50));
    }
}
