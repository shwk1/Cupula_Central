use std::fs;
use std::path::Path;
use std::process::Command;

use crate::control::{ActionFeedback, InteractiveRunner};

pub const NIXOS_DIR: &str = "/home/shwki/nixos-config";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NixGeneration {
    pub number: u32,
    pub is_current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NixOsSnapshot {
    pub current_gen: Option<u32>,
    pub generations: Vec<NixGeneration>,
    pub kernel: String,
    pub has_nh: bool,
    pub has_flake: bool,
    pub git_summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NixAction {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub summary: &'static str,
    pub confirm: bool,
}

pub const NIX_ACTIONS: &[NixAction] = &[
    NixAction {
        id: "switch",
        name: "Rebuild & Switch",
        icon: "*",
        summary: "nh os switch ~/nixos-config (apply now)",
        confirm: true,
    },
    NixAction {
        id: "test",
        name: "Rebuild Test",
        icon: "?",
        summary: "nh os test ~/nixos-config (temporary, no boot entry)",
        confirm: true,
    },
    NixAction {
        id: "boot",
        name: "Rebuild Boot",
        icon: "!",
        summary: "nh os boot ~/nixos-config (apply on next reboot)",
        confirm: true,
    },
    NixAction {
        id: "update",
        name: "Flake Update",
        icon: "~",
        summary: "nix flake update --flake ~/nixos-config",
        confirm: true,
    },
    NixAction {
        id: "clean",
        name: "Clean Old Gens",
        icon: "-",
        summary: "nh clean all --keep 5 (free /nix/store)",
        confirm: true,
    },
    NixAction {
        id: "optimise",
        name: "Optimise Store",
        icon: "#",
        summary: "sudo nix store optimise (deduplicate)",
        confirm: true,
    },
    NixAction {
        id: "git-status",
        name: "Flake Git Status",
        icon: "@",
        summary: "git -C ~/nixos-config status -sb && diff --stat",
        confirm: false,
    },
    NixAction {
        id: "open-shell",
        name: "Shell in nixos-config",
        icon: ">_",
        summary: "Open integrated terminal at ~/nixos-config",
        confirm: false,
    },
];

pub fn parse_generation_link_name(name: &str) -> Option<u32> {
    let inner = name.strip_prefix("system-")?.strip_suffix("-link")?;
    inner.parse::<u32>().ok()
}

pub fn sample_nixos() -> NixOsSnapshot {
    let current_target = fs::read_link("/nix/var/nix/profiles/system")
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
    let current_gen = current_target
        .as_deref()
        .and_then(parse_generation_link_name);

    let mut nums = Vec::new();
    if let Ok(entries) = fs::read_dir("/nix/var/nix/profiles") {
        for entry in entries.flatten() {
            let fname = entry.file_name().to_string_lossy().into_owned();
            if let Some(n) = parse_generation_link_name(&fname) {
                nums.push(n);
            }
        }
    }
    nums.sort_unstable_by(|a, b| b.cmp(a));
    nums.truncate(10);

    let generations = nums
        .into_iter()
        .map(|n| NixGeneration {
            number: n,
            is_current: current_gen == Some(n),
        })
        .collect();

    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string());

    let has_nh = Command::new("sh")
        .args(["-c", "command -v nh >/dev/null 2>&1"])
        .status()
        .is_ok_and(|s| s.success());

    let has_flake = Path::new(NIXOS_DIR).join("flake.nix").exists();

    let git_summary = Command::new("git")
        .args(["-C", NIXOS_DIR, "status", "--porcelain"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let count = String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count();
            if count == 0 {
                "clean".to_string()
            } else {
                format!("{count} modified")
            }
        });

    NixOsSnapshot {
        current_gen,
        generations,
        kernel,
        has_nh,
        has_flake,
        git_summary,
    }
}

pub fn run_nix_action(
    action: &NixAction,
    has_nh: bool,
    run_interactive: InteractiveRunner<'_>,
) -> ActionFeedback {
    let (cmd, banner): (String, &str) = match action.id {
        "switch" => (
            if has_nh {
                format!("nh os switch {NIXOS_DIR}")
            } else {
                format!("sudo nixos-rebuild switch --flake {NIXOS_DIR}")
            },
            "NixOS Rebuild & Switch:",
        ),
        "test" => (
            if has_nh {
                format!("nh os test {NIXOS_DIR}")
            } else {
                format!("sudo nixos-rebuild test --flake {NIXOS_DIR}")
            },
            "NixOS Rebuild Test:",
        ),
        "boot" => (
            if has_nh {
                format!("nh os boot {NIXOS_DIR}")
            } else {
                format!("sudo nixos-rebuild boot --flake {NIXOS_DIR}")
            },
            "NixOS Rebuild Boot:",
        ),
        "update" => (
            format!("nix flake update --flake {NIXOS_DIR}"),
            "Updating ~/nixos-config/flake.lock:",
        ),
        "clean" => (
            if has_nh {
                "nh clean all --keep 5".to_string()
            } else {
                "sudo nix-collect-garbage --delete-older-than 14d".to_string()
            },
            "Cleaning old NixOS generations & store:",
        ),
        "optimise" => (
            "sudo nix store optimise".to_string(),
            "Optimising /nix/store (hardlinking duplicates):",
        ),
        "git-status" => (
            format!("git -C {NIXOS_DIR} status -sb && echo && git -C {NIXOS_DIR} diff --stat"),
            "Git status of ~/nixos-config:",
        ),
        other => return ActionFeedback::err(format!("Unknown Nix action: {other}")),
    };

    let rc = run_interactive(&["sh", "-c", &cmd], true, banner);
    if rc == 0 {
        ActionFeedback::ok(format!("{} completed.", action.name))
    } else {
        ActionFeedback::err(format!("{} exited with code {rc}.", action.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nixos_system_generation_link_names() {
        assert_eq!(parse_generation_link_name("system-113-link"), Some(113));
        assert_eq!(parse_generation_link_name("system-1-link"), Some(1));
        assert_eq!(parse_generation_link_name("system"), None);
        assert_eq!(parse_generation_link_name("other-42-link"), None);
    }

    #[test]
    fn mutating_nix_actions_require_confirmation() {
        for id in ["switch", "test", "boot", "update", "clean", "optimise"] {
            let act = NIX_ACTIONS.iter().find(|a| a.id == id).expect("action exists");
            assert!(act.confirm, "{id} must require confirmation");
        }
        let status = NIX_ACTIONS.iter().find(|a| a.id == "git-status").unwrap();
        assert!(!status.confirm);
    }
}
