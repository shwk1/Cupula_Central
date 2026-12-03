use crate::catalog::{ServiceDef, TOOLS};
use crate::config::{CupulaConfig, SceneConfig};
use crate::control::{ActionFeedback, InteractiveRunner, run_tool_action, start_daemon, stop_service_now};
use crate::status::{ServiceState, get_service_status};
use crate::system::{set_asus_profile, set_brightness_pct};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneDef {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub summary: String,
    pub confirm: bool,
    pub stop_services: Vec<String>,
    pub start_services: Vec<String>,
    pub run_tools: Vec<String>,
    pub asus_profile: Option<String>,
    pub brightness_pct: Option<u8>,
}

pub fn default_scenes() -> Vec<SceneDef> {
    vec![
        SceneDef {
            id: "gaming".to_string(),
            name: "Modo Gaming".to_string(),
            icon: "🎮".to_string(),
            summary: "Stop AI + Free VRAM + Performance + GPU Rec.".to_string(),
            confirm: true,
            stop_services: vec![
                "comfyui".to_string(),
                "gemma".to_string(),
                "qwen".to_string(),
                "ollama".to_string(),
            ],
            start_services: vec!["gpu-recorder".to_string()],
            run_tools: vec!["vram".to_string()],
            asus_profile: Some("Performance".to_string()),
            brightness_pct: None,
        },
        SceneDef {
            id: "ai-dev".to_string(),
            name: "Modo IA / Dev".to_string(),
            icon: "✦".to_string(),
            summary: "Balanced + Start Gemma 4 & DSH (main)".to_string(),
            confirm: false,
            stop_services: vec![],
            start_services: vec!["gemma".to_string(), "dsh-main".to_string()],
            run_tools: vec![],
            asus_profile: Some("Balanced".to_string()),
            brightness_pct: None,
        },
        SceneDef {
            id: "quiet".to_string(),
            name: "Modo Silencio".to_string(),
            icon: "🌙".to_string(),
            summary: "Stop AI & GPU Rec. + Quiet + Brightness 40%".to_string(),
            confirm: true,
            stop_services: vec![
                "comfyui".to_string(),
                "gemma".to_string(),
                "qwen".to_string(),
                "ollama".to_string(),
                "gpu-recorder".to_string(),
            ],
            start_services: vec![],
            run_tools: vec![],
            asus_profile: Some("Quiet".to_string()),
            brightness_pct: Some(40),
        },
    ]
}

impl From<&SceneConfig> for SceneDef {
    fn from(c: &SceneConfig) -> Self {
        Self {
            id: c.id.clone(),
            name: c.name.clone(),
            icon: c.icon.clone(),
            summary: if c.summary.is_empty() {
                "Custom TOML scene".to_string()
            } else {
                c.summary.clone()
            },
            confirm: c.confirm,
            stop_services: c.stop_services.clone(),
            start_services: c.start_services.clone(),
            run_tools: c.run_tools.clone(),
            asus_profile: c.asus_profile.clone(),
            brightness_pct: c.brightness_pct,
        }
    }
}

pub fn load_scenes(cfg: &CupulaConfig) -> Vec<SceneDef> {
    let mut scenes = default_scenes();
    for custom in &cfg.scenes {
        let def = SceneDef::from(custom);
        if let Some(slot) = scenes.iter_mut().find(|s| s.id == def.id) {
            *slot = def;
        } else {
            scenes.push(def);
        }
    }
    scenes
}

pub fn run_scene(
    scene: &SceneDef,
    services: &[&'static ServiceDef],
    run_interactive: InteractiveRunner<'_>,
) -> ActionFeedback {
    let mut notes = Vec::new();
    let find_svc = |id: &str| services.iter().copied().find(|s| s.id == id);

    for sid in &scene.stop_services {
        if let Some(svc) = find_svc(sid)
            && get_service_status(svc).state != ServiceState::Stopped
            && stop_service_now(svc, run_interactive)
        {
            notes.push(format!("-{}", svc.name));
        }
    }

    for tid in &scene.run_tools {
        if let Some(tool) = TOOLS.iter().find(|t| t.id == tid.as_str()) {
            let fb = run_tool_action(tool, run_interactive);
            notes.push(fb.message);
        }
    }

    if let Some(prof) = &scene.asus_profile {
        let fb = set_asus_profile(prof);
        notes.push(fb.message);
    }

    if let Some(br) = scene.brightness_pct {
        let fb = set_brightness_pct(br);
        notes.push(fb.message);
    }

    for sid in &scene.start_services {
        if let Some(svc) = find_svc(sid)
            && !get_service_status(svc).state.is_running()
        {
            match svc.kind {
                crate::catalog::ServiceKind::Daemon => {
                    let _ = start_daemon(svc);
                    notes.push(format!("+{}", svc.name));
                }
                crate::catalog::ServiceKind::SystemdUser => {
                    let _ = std::process::Command::new("systemctl")
                        .args(["--user", "start", "--no-block", svc.unit_or_bin])
                        .output();
                    notes.push(format!("+{}", svc.name));
                }
                crate::catalog::ServiceKind::SystemdSystem => {
                    let banner = format!("Scene '{}' starting {}:", scene.name, svc.name);
                    let _ = run_interactive(
                        &["sudo", "systemctl", "start", "--no-block", svc.unit_or_bin],
                        false,
                        &banner,
                    );
                    notes.push(format!("+{}", svc.name));
                }
            }
        }
    }

    if notes.is_empty() {
        ActionFeedback::ok(format!("Scene '{}' applied (already in target state).", scene.name))
    } else {
        ActionFeedback::ok(format!("Scene '{}': {}", scene.name, notes.join(" · ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_default_and_custom_scenes() {
        let mut cfg = CupulaConfig::default();
        cfg.scenes.push(SceneConfig {
            id: "gaming".to_string(),
            name: "Gaming Pro".to_string(),
            icon: "★".to_string(),
            summary: "Override".to_string(),
            confirm: false,
            stop_services: vec![],
            start_services: vec![],
            run_tools: vec![],
            asus_profile: Some("Performance".to_string()),
            brightness_pct: None,
        });
        let merged = load_scenes(&cfg);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].name, "Gaming Pro");
    }
}
