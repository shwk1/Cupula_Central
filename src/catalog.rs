use std::path::PathBuf;

use crate::config::CupulaConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DomainId {
    System,
    Services,
    Desktop,
    Actions,
}

impl DomainId {
    pub fn as_str(self) -> &'static str {
        match self {
            DomainId::System => "SISTEMA",
            DomainId::Services => "SERVICIOS & IA",
            DomainId::Desktop => "ESCRITORIO",
            DomainId::Actions => "ACCIONES",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SectionId {
    Ai,
    Dsh,
    Sys,
}

impl SectionId {
    pub fn as_str(self) -> &'static str {
        match self {
            SectionId::Ai => "LOCAL AI",
            SectionId::Dsh => "DSH SUITE",
            SectionId::Sys => "SYSTEM DAEMONS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubTopicId {
    Hardware,
    RogKeyboard,
    NixOs,
    Radar,
    PortsNet,
    DisksUsb,
    ServicesAi,
    ServicesDsh,
    ServicesSys,
    SystemdExplorer,
    DesktopAudio,
    DesktopMedia,
    DesktopDisplay,
    DesktopNet,
    Scenes,
    Tools,
    Terminal,
    Power,
    Notes,
}

impl SubTopicId {
    pub fn domain(self) -> DomainId {
        match self {
            SubTopicId::Hardware
            | SubTopicId::RogKeyboard
            | SubTopicId::NixOs
            | SubTopicId::Radar
            | SubTopicId::PortsNet
            | SubTopicId::DisksUsb => DomainId::System,
            SubTopicId::ServicesAi
            | SubTopicId::ServicesDsh
            | SubTopicId::ServicesSys
            | SubTopicId::SystemdExplorer => DomainId::Services,
            SubTopicId::DesktopAudio
            | SubTopicId::DesktopMedia
            | SubTopicId::DesktopDisplay
            | SubTopicId::DesktopNet => DomainId::Desktop,
            SubTopicId::Scenes
            | SubTopicId::Tools
            | SubTopicId::Terminal
            | SubTopicId::Power
            | SubTopicId::Notes => DomainId::Actions,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            SubTopicId::Hardware => "CPU & ENERGÍA ROG",
            SubTopicId::RogKeyboard => "ROG G614 CONTROL",
            SubTopicId::NixOs => "NIXOS MANAGER",
            SubTopicId::Radar => "SYSTEM RADAR",
            SubTopicId::PortsNet => "PUERTOS & TAILSCALE",
            SubTopicId::DisksUsb => "DISCOS & USB",
            SubTopicId::ServicesAi => "LOCAL AI",
            SubTopicId::ServicesDsh => "DSH SUITE",
            SubTopicId::ServicesSys => "SYSTEM DAEMONS",
            SubTopicId::SystemdExplorer => "SYSTEMD EXPLORER",
            SubTopicId::DesktopAudio => "AUDIO",
            SubTopicId::DesktopMedia => "MEDIA PLAYER",
            SubTopicId::DesktopDisplay => "PANTALLA",
            SubTopicId::DesktopNet => "CONECTIVIDAD",
            SubTopicId::Scenes => "ESCENAS (1 TECLA)",
            SubTopicId::Tools => "HERRAMIENTAS & BACKUPS",
            SubTopicId::Terminal => "TERMINAL INTEGRADA",
            SubTopicId::Power => "ENERGÍA & SESIÓN",
            SubTopicId::Notes => "NOTAS RÁPIDAS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DomainDef {
    pub id: DomainId,
    pub key: char,
    pub icon: &'static str,
    pub title: &'static str,
    pub line1: &'static str,
    pub line2: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubTopicDef {
    pub id: SubTopicId,
    pub domain: DomainId,
    pub icon: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
}

pub const DOMAINS: &[DomainDef] = &[
    DomainDef {
        id: DomainId::System,
        key: '1',
        icon: "⚙",
        title: "SISTEMA",
        line1: "CPU & ROG · G614 Control · NixOS",
        line2: "Radar · Puertos · Discos & USB",
    },
    DomainDef {
        id: DomainId::Services,
        key: '2',
        icon: "✦",
        title: "SERVICIOS & IA",
        line1: "Local AI · DSH Suite · Daemons",
        line2: "Systemd Explorer & Logs",
    },
    DomainDef {
        id: DomainId::Desktop,
        key: '3',
        icon: "◈",
        title: "ESCRITORIO",
        line1: "Audio & Media · Pantalla (Hz)",
        line2: "Wi-Fi · Bluetooth · Tailscale",
    },
    DomainDef {
        id: DomainId::Actions,
        key: '4',
        icon: "⚡",
        title: "ACCIONES",
        line1: "Escenas · Tools · Terminal",
        line2: "Energía & Sesión · Notas Rápidas",
    },
];

pub const SUBTOPICS: &[SubTopicDef] = &[
    SubTopicDef {
        id: SubTopicId::Hardware,
        domain: DomainId::System,
        icon: "⚙",
        name: "CPU & Energía ROG",
        summary: "ASUS profile, CPU GHz/Boost/Governor, battery, thermals & fans",
    },
    SubTopicDef {
        id: SubTopicId::RogKeyboard,
        domain: DomainId::System,
        icon: "⌨",
        name: "ROG G614 Control",
        summary: "Aura RGB & 8 LEDs, Armoury Power/MUX & Fan Curves (rog-g614d)",
    },
    SubTopicDef {
        id: SubTopicId::NixOs,
        domain: DomainId::System,
        icon: "❄",
        name: "NixOS Manager",
        summary: "~/nixos-config rebuilds (nh), flake update, clean & generations",
    },
    SubTopicDef {
        id: SubTopicId::Radar,
        domain: DomainId::System,
        icon: "◉",
        name: "System Radar",
        summary: "Disks (/mnt/data), live network traffic, top VRAM & RAM kill",
    },
    SubTopicDef {
        id: SubTopicId::PortsNet,
        domain: DomainId::System,
        icon: "⊞",
        name: "Puertos & Tailscale",
        summary: "Listening TCP ports (ss) & Tailscale mesh peers",
    },
    SubTopicDef {
        id: SubTopicId::DisksUsb,
        domain: DomainId::System,
        icon: "⛁",
        name: "Discos & USB",
        summary: "Block devices (lsblk) & safe mount/unmount (udisksctl)",
    },
    SubTopicDef {
        id: SubTopicId::ServicesAi,
        domain: DomainId::Services,
        icon: "✦",
        name: "Local AI",
        summary: "ComfyUI, Gemma 4, Qwen 3.8, Ollama & OC Gateway",
    },
    SubTopicDef {
        id: SubTopicId::ServicesDsh,
        domain: DomainId::Services,
        icon: "⬢",
        name: "DSH Suite",
        summary: "DSH (au), DSH (main) & DSH Pet (GTK4)",
    },
    SubTopicDef {
        id: SubTopicId::ServicesSys,
        domain: DomainId::Services,
        icon: "◎",
        name: "System Daemons",
        summary: "EC Telemetry, GPU Screen Recorder & OpenTabletDriver",
    },
    SubTopicDef {
        id: SubTopicId::SystemdExplorer,
        domain: DomainId::Services,
        icon: "❖",
        name: "Systemd Explorer",
        summary: "Failed units & running services (restart / journalctl)",
    },
    SubTopicDef {
        id: SubTopicId::DesktopAudio,
        domain: DomainId::Desktop,
        icon: "♪",
        name: "Audio",
        summary: "PipeWire volume slider, mute & output sink selector",
    },
    SubTopicDef {
        id: SubTopicId::DesktopMedia,
        domain: DomainId::Desktop,
        icon: "♫",
        name: "Media Player",
        summary: "Phone-style player: cover art, Pear Desktop / MPRIS, time & controls",
    },
    SubTopicDef {
        id: SubTopicId::DesktopDisplay,
        domain: DomainId::Desktop,
        icon: "▭",
        name: "Pantalla",
        summary: "Screen brightness & monitor refresh rate (60/120/180Hz)",
    },
    SubTopicDef {
        id: SubTopicId::DesktopNet,
        domain: DomainId::Desktop,
        icon: "◈",
        name: "Conectividad",
        summary: "Wi-Fi radio, Bluetooth paired devices & Tailscale VPN",
    },
    SubTopicDef {
        id: SubTopicId::Scenes,
        domain: DomainId::Actions,
        icon: "★",
        name: "Escenas (1 Tecla)",
        summary: "Modo Gaming, Modo IA / Dev, Modo Silencio & custom TOML scenes",
    },
    SubTopicDef {
        id: SubTopicId::Tools,
        domain: DomainId::Actions,
        icon: "⚡",
        name: "Herramientas & Backups",
        summary: "Stop All AI, Free VRAM, VRAM Context, Restic Backup & user tools",
    },
    SubTopicDef {
        id: SubTopicId::Terminal,
        domain: DomainId::Actions,
        icon: ">_",
        name: "Terminal Integrada",
        summary: "Live streaming shell, persistent cd, history & !cmd full TTY",
    },
    SubTopicDef {
        id: SubTopicId::Power,
        domain: DomainId::Actions,
        icon: "⏻",
        name: "Energía & Sesión",
        summary: "Lock, Suspend, Reboot, Reboot to BIOS/UEFI & Power Off",
    },
    SubTopicDef {
        id: SubTopicId::Notes,
        domain: DomainId::Actions,
        icon: "✎",
        name: "Notas Rápidas",
        summary: "Persistent scratchpad (~/.local/share/cupula/notes.md)",
    },
];

pub fn subtopics_in_domain(domain: DomainId) -> Vec<&'static SubTopicDef> {
    SUBTOPICS.iter().filter(|s| s.domain == domain).collect()
}

pub fn domain_by_id(id: DomainId) -> Option<&'static DomainDef> {
    DOMAINS.iter().find(|d| d.id == id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceKind {
    Daemon,
    SystemdUser,
    SystemdSystem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceDef {
    pub id: &'static str,
    pub name: &'static str,
    pub category: SectionId,
    pub icon: &'static str,
    pub kind: ServiceKind,
    /// For Daemon: binary name under ~/.local/bin; for systemd: unit name.
    pub unit_or_bin: &'static str,
    pub port: u16,
    pub url: &'static str,
    pub web_url: &'static str,
    pub note: &'static str,
    pub pkill_pattern: &'static str,
    pub exclusive_with: Option<&'static str>,
}

impl ServiceDef {
    pub fn resolved_bin_path(&self) -> PathBuf {
        bin_dir().join(self.unit_or_bin)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolAction {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub summary: &'static str,
    pub note: &'static str,
    pub confirm: bool,
}

pub const SERVICES: &[ServiceDef] = &[
    ServiceDef {
        id: "comfyui",
        name: "ComfyUI",
        category: SectionId::Ai,
        icon: "✦",
        kind: ServiceKind::Daemon,
        unit_or_bin: "comfy",
        port: 8188,
        url: "http://127.0.0.1:8188",
        web_url: "http://127.0.0.1:8188",
        note: "Image/Video generation (background)",
        pkill_pattern: "/mnt/data/ai/comfyui.*main.py",
        exclusive_with: None,
    },
    ServiceDef {
        id: "gemma",
        name: "Gemma 4",
        category: SectionId::Ai,
        icon: "◈",
        kind: ServiceKind::SystemdUser,
        unit_or_bin: "gemma.service",
        port: 8080,
        url: "http://127.0.0.1:8080/v1",
        web_url: "http://127.0.0.1:8080",
        note: "Local LLM (shares :8080 with Qwen)",
        pkill_pattern: "",
        exclusive_with: Some("qwen"),
    },
    ServiceDef {
        id: "qwen",
        name: "Qwen 3.8",
        category: SectionId::Ai,
        icon: "◆",
        kind: ServiceKind::SystemdSystem,
        unit_or_bin: "llm-server",
        port: 8080,
        url: "http://127.0.0.1:8080/v1",
        web_url: "http://127.0.0.1:8080",
        note: "Local LLM (sudo; shares :8080)",
        pkill_pattern: "",
        exclusive_with: Some("gemma"),
    },
    ServiceDef {
        id: "ollama",
        name: "Ollama",
        category: SectionId::Ai,
        icon: "⬡",
        kind: ServiceKind::SystemdUser,
        unit_or_bin: "ollama.service",
        port: 11434,
        url: "http://127.0.0.1:11434",
        web_url: "",
        note: "Local Ollama model server",
        pkill_pattern: "",
        exclusive_with: None,
    },
    ServiceDef {
        id: "oc-gateway",
        name: "OC Gateway",
        category: SectionId::Ai,
        icon: "❖",
        kind: ServiceKind::SystemdUser,
        unit_or_bin: "oc-gateway.service",
        port: 6446,
        url: "http://127.0.0.1:6446",
        web_url: "",
        note: "OpenCode Zen TLS gateway",
        pkill_pattern: "",
        exclusive_with: None,
    },
    ServiceDef {
        id: "dsh-au",
        name: "DSH (au)",
        category: SectionId::Dsh,
        icon: "⬢",
        kind: ServiceKind::Daemon,
        unit_or_bin: "dsh-au",
        port: 3080,
        url: "http://127.0.0.1:3080",
        web_url: "http://127.0.0.1:3080",
        note: "Autoupgrade profile (dsh-au)",
        pkill_pattern: "bin/dsh --profile autoupgrade",
        exclusive_with: Some("dsh-main"),
    },
    ServiceDef {
        id: "dsh-main",
        name: "DSH (main)",
        category: SectionId::Dsh,
        icon: "⬣",
        kind: ServiceKind::Daemon,
        unit_or_bin: "dsh-main",
        port: 3080,
        url: "http://127.0.0.1:3080",
        web_url: "http://127.0.0.1:3080",
        note: "Main profile (dsh-main; shares :3080)",
        pkill_pattern: "bin/dsh --profile main",
        exclusive_with: Some("dsh-au"),
    },
    ServiceDef {
        id: "dshpet",
        name: "DSH Pet",
        category: SectionId::Dsh,
        icon: "✧",
        kind: ServiceKind::Daemon,
        unit_or_bin: "dshpet",
        port: 0,
        url: "",
        web_url: "",
        note: "Desktop pet (GTK4)",
        pkill_pattern: "dshpet_app.py",
        exclusive_with: None,
    },
    ServiceDef {
        id: "ec-telemetry",
        name: "EC Telem.",
        category: SectionId::Sys,
        icon: "◉",
        kind: ServiceKind::SystemdUser,
        unit_or_bin: "ec-telemetry.service",
        port: 0,
        url: "",
        web_url: "",
        note: "ROG board & EC telemetry sampler",
        pkill_pattern: "",
        exclusive_with: None,
    },
    ServiceDef {
        id: "gpu-recorder",
        name: "GPU Rec.",
        category: SectionId::Sys,
        icon: "◎",
        kind: ServiceKind::SystemdUser,
        unit_or_bin: "gpu-screen-recorder.service",
        port: 0,
        url: "",
        web_url: "",
        note: "GPU screen recorder (NVENC/VRAM)",
        pkill_pattern: "",
        exclusive_with: None,
    },
    ServiceDef {
        id: "tablet",
        name: "Tablet",
        category: SectionId::Sys,
        icon: "◇",
        kind: ServiceKind::SystemdUser,
        unit_or_bin: "opentabletdriver.service",
        port: 0,
        url: "",
        web_url: "",
        note: "OpenTabletDriver daemon",
        pkill_pattern: "",
        exclusive_with: None,
    },
    ServiceDef {
        id: "rog-g614d",
        name: "ROG G614d",
        category: SectionId::Sys,
        icon: "⚙",
        kind: ServiceKind::SystemdSystem,
        unit_or_bin: "rog-g614d.service",
        port: 0,
        url: "",
        web_url: "",
        note: "ASUS ROG Strix G16 (G614PR) Control Daemon",
        pkill_pattern: "",
        exclusive_with: None,
    },
];

pub const TOOLS: &[ToolAction] = &[
    ToolAction {
        id: "stop-ai",
        name: "Stop All AI",
        icon: "✗",
        summary: "Stop ComfyUI, Gemma 4, Qwen 3.8 & Ollama",
        note: "Stops all AI models + frees VRAM",
        confirm: true,
    },
    ToolAction {
        id: "vram",
        name: "Free VRAM",
        icon: "♻",
        summary: "Run ~/.local/bin/liberar_vram",
        note: "Reclaims GPU memory",
        confirm: false,
    },
    ToolAction {
        id: "ctx",
        name: "VRAM Context",
        icon: "⊞",
        summary: "Run ~/.local/bin/vram_context_manager",
        note: "Calculates safe LLM context from live VRAM",
        confirm: false,
    },
    ToolAction {
        id: "backup",
        name: "Restic Backup",
        icon: "⛁",
        summary: "Run ~/.local/bin/restic-home-backup.sh",
        note: "Encrypted home backup to /mnt/data & USB",
        confirm: true,
    },
    ToolAction {
        id: "holyc-temple",
        name: "HolyC Temple Module",
        icon: "✝",
        summary: "Run holyc/cupula_temple.HC via hcc -jit",
        note: "Native x86_64 JIT HolyC diagnostic & GodWords",
        confirm: false,
    },
    ToolAction {
        id: "rog-tui",
        name: "ROG Control (G614PR)",
        icon: "◈",
        summary: "Launch rog-tui (Aura 8 LEDs, Fan Curves, Power & MUX)",
        note: "Custom Rust TUI for G614PR · q returns to CC",
        confirm: false,
    },
    ToolAction {
        id: "holyc-repl",
        name: "HolyC JIT REPL",
        icon: "λ",
        summary: "Interactive HolyC REPL (hcc -repl)",
        note: "Live HolyC interpreter/JIT · Ctrl+D returns to CC",
        confirm: false,
    },
];

pub const AI_STOP_ALL_IDS: &[&str] = &["comfyui", "gemma", "qwen", "ollama"];

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn bin_dir() -> PathBuf {
    home_dir().join(".local").join("bin")
}

pub fn state_dir() -> PathBuf {
    home_dir().join(".local").join("state").join("ai-tui")
}

pub fn get_service(id: &str) -> Option<&'static ServiceDef> {
    SERVICES.iter().find(|s| s.id == id)
}

pub fn services_in_section(section: SectionId) -> Vec<&'static ServiceDef> {
    SERVICES.iter().filter(|s| s.category == section).collect()
}

/// Builds the full service list merging built-in services with user TOML extras once at startup.
pub fn build_services_with_config(cfg: &CupulaConfig) -> Vec<&'static ServiceDef> {
    let mut all: Vec<&'static ServiceDef> = SERVICES.iter().collect();
    for extra in &cfg.extra_services {
        if all.iter().any(|s| s.id == extra.id.as_str()) {
            continue;
        }
        let category = match extra.section.to_ascii_lowercase().as_str() {
            "ai" => SectionId::Ai,
            "sys" => SectionId::Sys,
            _ => SectionId::Dsh,
        };
        let kind = match extra.kind.to_ascii_lowercase().as_str() {
            "daemon" => ServiceKind::Daemon,
            "systemd_system" => ServiceKind::SystemdSystem,
            _ => ServiceKind::SystemdUser,
        };
        // One-time startup leak keeps ServiceDef Copy/'static across TUI and worker threads.
        let leaked: &'static ServiceDef = Box::leak(Box::new(ServiceDef {
            id: Box::leak(extra.id.clone().into_boxed_str()),
            name: Box::leak(extra.name.clone().into_boxed_str()),
            category,
            icon: Box::leak(extra.icon.clone().into_boxed_str()),
            kind,
            unit_or_bin: Box::leak(extra.unit_or_bin.clone().into_boxed_str()),
            port: extra.port,
            url: Box::leak(extra.url.clone().into_boxed_str()),
            web_url: Box::leak(extra.web_url.clone().into_boxed_str()),
            note: Box::leak(extra.note.clone().into_boxed_str()),
            pkill_pattern: Box::leak(extra.pkill_pattern.clone().into_boxed_str()),
            exclusive_with: None,
        }));
        all.push(leaked);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_exclusivity_is_symmetric_and_valid() {
        let gemma = get_service("gemma").expect("gemma present");
        let qwen = get_service("qwen").expect("qwen present");
        assert_eq!(gemma.port, 8080);
        assert_eq!(qwen.port, 8080);
        assert_eq!(gemma.exclusive_with, Some("qwen"));
        assert_eq!(qwen.exclusive_with, Some("gemma"));

        let dsh_au = get_service("dsh-au").expect("dsh-au present");
        let dsh_main = get_service("dsh-main").expect("dsh-main present");
        assert_eq!(dsh_au.port, 3080);
        assert_eq!(dsh_main.port, 3080);
        assert_eq!(dsh_au.exclusive_with, Some("dsh-main"));
        assert_eq!(dsh_main.exclusive_with, Some("dsh-au"));

        for svc in SERVICES {
            if let Some(other_id) = svc.exclusive_with {
                let other = get_service(other_id).expect("exclusive target exists");
                assert_eq!(other.exclusive_with, Some(svc.id));
            }
        }
    }

    #[test]
    fn domains_and_subtopics_match_2x2_hierarchy() {
        assert_eq!(DOMAINS.len(), 4);
        assert_eq!(subtopics_in_domain(DomainId::System).len(), 6);
        assert_eq!(subtopics_in_domain(DomainId::Services).len(), 4);
        assert_eq!(subtopics_in_domain(DomainId::Desktop).len(), 4);
        assert_eq!(subtopics_in_domain(DomainId::Actions).len(), 5);
        assert_eq!(services_in_section(SectionId::Ai).len(), 5);
        assert_eq!(services_in_section(SectionId::Dsh).len(), 3);
        assert_eq!(services_in_section(SectionId::Sys).len(), 4);
        assert_eq!(TOOLS.len(), 7);
    }

    #[test]
    fn heavy_tools_require_confirmation() {
        let stop_ai = TOOLS.iter().find(|t| t.id == "stop-ai").unwrap();
        let backup = TOOLS.iter().find(|t| t.id == "backup").unwrap();
        let vram = TOOLS.iter().find(|t| t.id == "vram").unwrap();
        assert!(stop_ai.confirm);
        assert!(backup.confirm);
        assert!(!vram.confirm);
    }
}
