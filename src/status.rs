use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use crate::catalog::{ServiceDef, ServiceKind, state_dir};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    Active,
    Starting,
    Stopped,
}

impl ServiceState {
    pub fn dot(self) -> &'static str {
        match self {
            ServiceState::Active => "●",
            ServiceState::Starting => "~",
            ServiceState::Stopped => "○",
        }
    }

    pub fn is_running(self) -> bool {
        matches!(self, ServiceState::Active | ServiceState::Starting)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceStatus {
    pub state: ServiceState,
    pub detail: String,
}

pub fn daemon_pid_file(svc: &ServiceDef) -> PathBuf {
    state_dir().join(format!("{}.pid", svc.id))
}

pub fn daemon_log_file(svc: &ServiceDef) -> PathBuf {
    state_dir().join(format!("{}.log", svc.id))
}

pub fn port_open(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

pub fn pgrep_matches(pattern: &str) -> bool {
    if pattern.is_empty() {
        return false;
    }
    Command::new("pgrep")
        .args(["-f", pattern])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn read_daemon_pid(svc: &ServiceDef) -> Option<u32> {
    let raw = fs::read_to_string(daemon_pid_file(svc)).ok()?;
    let pid = raw.trim().parse::<u32>().ok()?;
    if pid_alive(pid) { Some(pid) } else { None }
}

/// Pure classifier for daemon status so state logic is unit-testable without side effects.
pub fn classify_daemon_status(
    port: u16,
    has_pkill_pattern: bool,
    pid: Option<u32>,
    matched_process: bool,
    is_port_open: bool,
) -> ServiceStatus {
    if port > 0 {
        if is_port_open && (matched_process || !has_pkill_pattern) {
            let suffix = pid.map(|p| format!(", PID {p}")).unwrap_or_default();
            return ServiceStatus {
                state: ServiceState::Active,
                detail: format!("ACTIVE (:{port}{suffix})"),
            };
        }
        if matched_process {
            let detail = match pid {
                Some(p) => format!("STARTING (PID {p})"),
                None => "STARTING...".to_string(),
            };
            return ServiceStatus {
                state: ServiceState::Starting,
                detail,
            };
        }
        return ServiceStatus {
            state: ServiceState::Stopped,
            detail: "STOPPED".to_string(),
        };
    }

    if matched_process {
        let detail = match pid {
            Some(p) => format!("ACTIVE (PID {p})"),
            None => "ACTIVE".to_string(),
        };
        return ServiceStatus {
            state: ServiceState::Active,
            detail,
        };
    }

    ServiceStatus {
        state: ServiceState::Stopped,
        detail: "STOPPED".to_string(),
    }
}

/// Pure classifier for `systemctl is-active` output.
pub fn classify_systemd_status(port: u16, raw_state: &str) -> ServiceStatus {
    let state = raw_state.trim();
    let effective = if state.is_empty() { "inactive" } else { state };
    match effective {
        "active" => ServiceStatus {
            state: ServiceState::Active,
            detail: if port > 0 {
                format!("ACTIVE (:{port})")
            } else {
                "ACTIVE".to_string()
            },
        },
        "activating" => ServiceStatus {
            state: ServiceState::Starting,
            detail: "STARTING...".to_string(),
        },
        other => ServiceStatus {
            state: ServiceState::Stopped,
            detail: format!("STOPPED ({other})"),
        },
    }
}

pub fn get_service_status(svc: &ServiceDef) -> ServiceStatus {
    match svc.kind {
        ServiceKind::Daemon => {
            let pid = read_daemon_pid(svc);
            let matched = pid.is_some() || pgrep_matches(svc.pkill_pattern);
            let open = if svc.port > 0 { port_open(svc.port) } else { false };
            classify_daemon_status(svc.port, !svc.pkill_pattern.is_empty(), pid, matched, open)
        }
        ServiceKind::SystemdUser | ServiceKind::SystemdSystem => {
            let mut cmd = Command::new("systemctl");
            if svc.kind == ServiceKind::SystemdUser {
                cmd.arg("--user");
            }
            cmd.args(["is-active", svc.unit_or_bin]);
            let stdout = cmd
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            classify_systemd_status(svc.port, &stdout)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_daemon_states_with_shared_port_isolation() {
        // Port 3080 open by another profile, but our process didn't match -> Stopped
        let s = classify_daemon_status(3080, true, None, false, true);
        assert_eq!(s.state, ServiceState::Stopped);
        assert_eq!(s.detail, "STOPPED");

        // Process matched and port open -> Active
        let s = classify_daemon_status(3080, true, Some(4242), true, true);
        assert_eq!(s.state, ServiceState::Active);
        assert_eq!(s.detail, "ACTIVE (:3080, PID 4242)");

        // Process matched but port not listening yet -> Starting
        let s = classify_daemon_status(8188, true, Some(99), true, false);
        assert_eq!(s.state, ServiceState::Starting);
        assert_eq!(s.detail, "STARTING (PID 99)");

        // Portless daemon (DSH Pet) active
        let s = classify_daemon_status(0, true, Some(77), true, false);
        assert_eq!(s.state, ServiceState::Active);
        assert_eq!(s.detail, "ACTIVE (PID 77)");
    }

    #[test]
    fn classifies_systemd_states() {
        let a = classify_systemd_status(8080, "active\n");
        assert_eq!(a.state, ServiceState::Active);
        assert_eq!(a.detail, "ACTIVE (:8080)");

        let a_no_port = classify_systemd_status(0, "active");
        assert_eq!(a_no_port.detail, "ACTIVE");

        let st = classify_systemd_status(8080, "activating");
        assert_eq!(st.state, ServiceState::Starting);

        let failed = classify_systemd_status(8080, "failed");
        assert_eq!(failed.state, ServiceState::Stopped);
        assert_eq!(failed.detail, "STOPPED (failed)");

        let empty = classify_systemd_status(8080, "");
        assert_eq!(empty.detail, "STOPPED (inactive)");
    }
}
