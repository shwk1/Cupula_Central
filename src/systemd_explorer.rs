use std::process::Command;

use crate::control::{ActionFeedback, InteractiveRunner};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemdUnit {
    pub name: String,
    pub user_scope: bool,
    pub active: String,
    pub sub: String,
    pub description: String,
}

impl SystemdUnit {
    pub fn is_failed(&self) -> bool {
        self.active == "failed"
    }
}

pub fn parse_systemctl_units(output: &str, user_scope: bool) -> Vec<SystemdUnit> {
    let mut out = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let name = cols[0].to_string();
        let active = cols[2].to_string();
        let sub = cols[3].to_string();
        let description = if cols.len() > 4 {
            cols[4..].join(" ")
        } else {
            String::new()
        };
        out.push(SystemdUnit {
            name,
            user_scope,
            active,
            sub,
            description,
        });
    }
    out
}

fn query_units(args: &[&str], user_scope: bool) -> Vec<SystemdUnit> {
    let mut cmd = Command::new("systemctl");
    if user_scope {
        cmd.arg("--user");
    }
    cmd.args(args);
    cmd.args(["--no-legend", "--plain", "--no-pager"]);
    cmd.output()
        .ok()
        .map(|o| parse_systemctl_units(&String::from_utf8_lossy(&o.stdout), user_scope))
        .unwrap_or_default()
}

/// Samples failed units (system + user) first, followed by running user services.
pub fn sample_systemd_units() -> Vec<SystemdUnit> {
    let mut all = Vec::new();
    all.extend(query_units(&["list-units", "--failed"], false));
    all.extend(query_units(&["list-units", "--failed"], true));
    let mut running_user = query_units(
        &["list-units", "--type=service", "--state=running"],
        true,
    );
    running_user.truncate(14);
    for u in running_user {
        if !all.iter().any(|x| x.name == u.name && x.user_scope == u.user_scope) {
            all.push(u);
        }
    }
    all
}

pub fn restart_systemd_unit(
    unit: &SystemdUnit,
    run_interactive: InteractiveRunner<'_>,
) -> ActionFeedback {
    if unit.user_scope {
        match Command::new("systemctl")
            .args(["--user", "restart", &unit.name])
            .output()
        {
            Ok(o) if o.status.success() => ActionFeedback::ok(format!("Restarted {} (user).", unit.name)),
            Ok(o) => ActionFeedback::err(format!(
                "Failed to restart {}: {}",
                unit.name,
                String::from_utf8_lossy(&o.stderr).trim()
            )),
            Err(e) => ActionFeedback::err(format!("systemctl error: {e}")),
        }
    } else {
        let banner = format!("Restarting system unit {} (sudo):", unit.name);
        let rc = run_interactive(&["sudo", "systemctl", "restart", &unit.name], false, &banner);
        if rc == 0 {
            ActionFeedback::ok(format!("Restarted {} (system).", unit.name))
        } else {
            ActionFeedback::err(format!("Failed to restart {} (rc={rc}).", unit.name))
        }
    }
}

pub fn fetch_unit_logs(unit: &SystemdUnit, lines: usize) -> Vec<String> {
    let mut cmd = Command::new("journalctl");
    cmd.args(["-n", &lines.max(1).to_string(), "--no-pager"]);
    if unit.user_scope {
        cmd.arg("--user");
    }
    cmd.args(["-u", &unit.name]);
    match cmd.output() {
        Ok(o) => {
            let out: Vec<String> = String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l.to_string())
                .collect();
            if out.is_empty() {
                vec!["(No journal entries)".to_string()]
            } else {
                out
            }
        }
        Err(e) => vec![format!("(journalctl failed: {e})")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_systemctl_unit_lines() {
        let sample = "pipewire.service loaded active running PipeWire Multimedia Service\nfoo.service loaded failed failed Broken Demo\n";
        let units = parse_systemctl_units(sample, true);
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].name, "pipewire.service");
        assert!(!units[0].is_failed());
        assert!(units[1].is_failed());
        assert_eq!(units[1].description, "Broken Demo");
    }
}
