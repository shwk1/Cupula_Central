use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use crate::catalog::{AI_STOP_ALL_IDS, ServiceDef, ServiceKind, ToolAction, bin_dir, get_service, home_dir, state_dir};
use crate::status::{ServiceState, daemon_log_file, daemon_pid_file, get_service_status, read_daemon_pid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackKind {
    Ok,
    Info,
    Err,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionFeedback {
    pub kind: FeedbackKind,
    pub message: String,
}

impl ActionFeedback {
    pub fn ok(msg: impl Into<String>) -> Self {
        Self { kind: FeedbackKind::Ok, message: msg.into() }
    }
    pub fn info(msg: impl Into<String>) -> Self {
        Self { kind: FeedbackKind::Info, message: msg.into() }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self { kind: FeedbackKind::Err, message: msg.into() }
    }
}

/// Callback used when an operation must suspend raw TUI mode (e.g. sudo prompt or interactive tool).
pub type InteractiveRunner<'a> = &'a mut dyn FnMut(&[&str], bool, &str) -> i32;

pub fn start_daemon(svc: &ServiceDef) -> ActionFeedback {
    if let Err(e) = fs::create_dir_all(state_dir()) {
        return ActionFeedback::err(format!("Failed to create state dir: {e}"));
    }
    if get_service_status(svc).state != ServiceState::Stopped {
        return ActionFeedback::info(format!("{} is already running.", svc.name));
    }
    let cmd_path = svc.resolved_bin_path();
    if !cmd_path.exists() {
        return ActionFeedback::err(format!("Not found: {}", cmd_path.display()));
    }
    let log_path = daemon_log_file(svc);
    let mut log_f = match OpenOptions::new().create(true).append(true).open(&log_path) {
        Ok(f) => f,
        Err(e) => return ActionFeedback::err(format!("Cannot open log {}: {e}", log_path.display())),
    };
    let _ = writeln!(log_f, "\n=== Start {} ===", svc.name);
    let _ = log_f.flush();

    let log_err = match log_f.try_clone() {
        Ok(f) => f,
        Err(e) => return ActionFeedback::err(format!("Cannot clone log fd: {e}")),
    };

    let mut cmd = Command::new(&cmd_path);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(log_f))
        .stderr(Stdio::from(log_err));
    // Detach into its own process group/session so it survives closing the TUI/terminal
    unsafe {
        cmd.pre_exec(|| {
            if libc_setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    match cmd.spawn() {
        Ok(child) => {
            let pid = child.id();
            let _ = fs::write(daemon_pid_file(svc), pid.to_string());
            ActionFeedback::ok(format!(
                "{} started in background (PID {pid}). Log: {}",
                svc.name,
                log_path.display()
            ))
        }
        Err(e) => ActionFeedback::err(format!("Failed to spawn {}: {e}", svc.name)),
    }
}

unsafe extern "C" {
    #[link_name = "setsid"]
    fn libc_setsid() -> i32;
}

pub fn stop_daemon(svc: &ServiceDef) -> ActionFeedback {
    let mut stopped = false;
    if let Some(pid) = read_daemon_pid(svc) {
        // Send SIGTERM to the detached process group (-pid)
        let pg_arg = format!("-{pid}");
        if let Ok(status) = Command::new("kill").args(["-TERM", "--", &pg_arg]).status() {
            stopped = status.success();
        }
        if !stopped
            && let Ok(status) = Command::new("kill").args(["-TERM", &pid.to_string()]).status()
        {
            stopped = status.success();
        }
    }
    if !stopped
        && !svc.pkill_pattern.is_empty()
        && let Ok(status) = Command::new("pkill").args(["-f", svc.pkill_pattern]).status()
    {
        stopped = status.success();
    }
    let _ = fs::remove_file(daemon_pid_file(svc));
    if stopped {
        ActionFeedback::ok(format!("{} stopped.", svc.name))
    } else {
        ActionFeedback::info(format!("{} was not running.", svc.name))
    }
}

pub fn stop_service_now(svc: &ServiceDef, run_interactive: InteractiveRunner<'_>) -> bool {
    match svc.kind {
        ServiceKind::Daemon => stop_daemon(svc).kind == FeedbackKind::Ok,
        ServiceKind::SystemdUser => Command::new("systemctl")
            .args(["--user", "stop", svc.unit_or_bin])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false),
        ServiceKind::SystemdSystem => {
            let banner = format!(
                "Stopping {} ({}) — sudo password may be required:",
                svc.name, svc.unit_or_bin
            );
            run_interactive(&["sudo", "systemctl", "stop", svc.unit_or_bin], false, &banner) == 0
        }
    }
}

pub fn toggle_service(svc: &ServiceDef, run_interactive: InteractiveRunner<'_>) -> ActionFeedback {
    let active = get_service_status(svc).state.is_running();

    if !active
        && let Some(other_id) = svc.exclusive_with
        && let Some(other) = get_service(other_id)
        && get_service_status(other).state != ServiceState::Stopped
    {
        stop_service_now(other, run_interactive);
    }

    match svc.kind {
        ServiceKind::Daemon => {
            if active {
                stop_daemon(svc)
            } else {
                start_daemon(svc)
            }
        }
        ServiceKind::SystemdUser => {
            let action = if active { "stop" } else { "start" };
            let mut cmd = Command::new("systemctl");
            cmd.args(["--user", action]);
            if !active {
                cmd.arg("--no-block");
            }
            cmd.arg(svc.unit_or_bin);
            match cmd.output() {
                Ok(out) if out.status.success() => {
                    if active {
                        ActionFeedback::ok(format!("{}: stopped.", svc.name))
                    } else {
                        ActionFeedback::ok(format!("{}: starting in background...", svc.name))
                    }
                }
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    let detail = if !err.is_empty() { err } else { stdout };
                    ActionFeedback::err(format!("Failed to {action} {}: {detail}", svc.name))
                }
                Err(e) => ActionFeedback::err(format!("systemctl error: {e}")),
            }
        }
        ServiceKind::SystemdSystem => {
            let action = if active { "stop" } else { "start" };
            let banner = format!(
                "{} {} ({}) — sudo password may be required:",
                if active { "Stopping" } else { "Starting" },
                svc.name,
                svc.unit_or_bin
            );
            let rc = if active {
                run_interactive(&["sudo", "systemctl", "stop", svc.unit_or_bin], false, &banner)
            } else {
                run_interactive(
                    &["sudo", "systemctl", "start", "--no-block", svc.unit_or_bin],
                    false,
                    &banner,
                )
            };
            if rc == 0 {
                if active {
                    ActionFeedback::ok(format!("{}: stopped.", svc.name))
                } else {
                    ActionFeedback::ok(format!(
                        "{}: starting in background (verifying model, wait ~20-40s)...",
                        svc.name
                    ))
                }
            } else {
                ActionFeedback::err(format!("Failed to {action} {} (rc={rc}).", svc.name))
            }
        }
    }
}

pub fn stop_all_ai(run_interactive: InteractiveRunner<'_>) -> ActionFeedback {
    let mut stopped_names = Vec::new();
    for &sid in AI_STOP_ALL_IDS {
        if let Some(svc) = get_service(sid)
            && get_service_status(svc).state != ServiceState::Stopped
            && stop_service_now(svc, run_interactive)
        {
            stopped_names.push(svc.name);
        }
    }
    let vram_script = bin_dir().join("liberar_vram");
    let vram_note = if vram_script.exists() {
        let s = vram_script.to_string_lossy().into_owned();
        let rc = run_interactive(&[&s], false, "");
        if rc == 0 {
            " + VRAM freed".to_string()
        } else {
            format!(" (liberar_vram rc={rc})")
        }
    } else {
        String::new()
    };

    if !stopped_names.is_empty() {
        ActionFeedback::ok(format!("Stopped {}{vram_note}.", stopped_names.join(", ")))
    } else {
        ActionFeedback::info(format!("No AI models were running{vram_note}."))
    }
}

pub fn run_tool_action(tool: &ToolAction, run_interactive: InteractiveRunner<'_>) -> ActionFeedback {
    match tool.id {
        "stop-ai" => stop_all_ai(run_interactive),
        "vram" => {
            let script = bin_dir().join("liberar_vram");
            if !script.exists() {
                return ActionFeedback::err(format!("Not found: {}", script.display()));
            }
            let s = script.to_string_lossy().into_owned();
            let rc = run_interactive(&[&s], false, "");
            if rc == 0 {
                ActionFeedback::ok("VRAM freed.")
            } else {
                ActionFeedback::err(format!("liberar_vram exited with code {rc}."))
            }
        }
        "ctx" => {
            let script = bin_dir().join("vram_context_manager");
            if !script.exists() {
                return ActionFeedback::err(format!("Not found: {}", script.display()));
            }
            let s = script.to_string_lossy().into_owned();
            let rc = run_interactive(&[&s], true, "");
            if rc == 0 {
                ActionFeedback::ok("VRAM context check finished.")
            } else {
                ActionFeedback::err(format!("vram_context_manager exited with code {rc}."))
            }
        }
        "backup" => {
            let script = bin_dir().join("restic-home-backup.sh");
            if !script.exists() {
                return ActionFeedback::err(format!("Not found: {}", script.display()));
            }
            let s = script.to_string_lossy().into_owned();
            let rc = run_interactive(&[&s], true, "");
            if rc == 0 {
                ActionFeedback::ok("Restic backup completed.")
            } else {
                ActionFeedback::err(format!("Backup exited with code {rc}."))
            }
        }
        "holyc-temple" => {
            let hcc = bin_dir().join("hcc");
            let hcc_cmd = if hcc.exists() {
                hcc.to_string_lossy().into_owned()
            } else {
                "hcc".to_string()
            };
            let candidates = [
                home_dir().join("Documents/Cupula_Central/holyc/cupula_temple.HC"),
                std::path::PathBuf::from("holyc/cupula_temple.HC"),
            ];
            let Some(script) = candidates.into_iter().find(|p| p.exists()) else {
                return ActionFeedback::err("Not found: holyc/cupula_temple.HC");
            };
            let s = script.to_string_lossy().into_owned();
            let rc = run_interactive(
                &[&hcc_cmd, "-jit", &s],
                true,
                "Running native HolyC module (hcc -jit · x86_64):",
            );
            if rc == 0 {
                ActionFeedback::ok("HolyC module executed via x86_64 JIT.")
            } else {
                ActionFeedback::err(format!("hcc -jit exited with code {rc}."))
            }
        }
        "rog-tui" => {
            let fallback = home_dir().join("Documents/rog-strix-g16-control/target/release/rog-tui");
            let cmd = if std::process::Command::new("rog-tui")
                .arg("--version")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok()
                || std::path::Path::new("/run/current-system/sw/bin/rog-tui").exists()
            {
                "rog-tui".to_string()
            } else if fallback.exists() {
                fallback.to_string_lossy().into_owned()
            } else {
                return ActionFeedback::err("rog-tui not found in PATH or ~/Documents/rog-strix-g16-control.");
            };
            let rc = run_interactive(&[&cmd], false, "");
            if rc == 0 {
                ActionFeedback::ok("Returned from ROG Control (rog-tui).")
            } else {
                ActionFeedback::err(format!("rog-tui exited with code {rc}."))
            }
        }
        "holyc-repl" => {
            let hcc = bin_dir().join("hcc");
            let hcc_cmd = if hcc.exists() {
                hcc.to_string_lossy().into_owned()
            } else {
                "hcc".to_string()
            };
            let rc = run_interactive(
                &[&hcc_cmd, "-repl"],
                false,
                "HolyC Interactive JIT REPL (hcc -repl) · Try: \"Hello God\\n\"; · Ctrl+D to return:",
            );
            if rc == 0 {
                ActionFeedback::ok("Returned from HolyC REPL.")
            } else {
                ActionFeedback::err(format!("hcc -repl exited with code {rc}."))
            }
        }
        other => ActionFeedback::err(format!("Unknown tool: {other}")),
    }
}

pub fn open_service_url(svc: &ServiceDef) -> ActionFeedback {
    if svc.web_url.is_empty() {
        return ActionFeedback::info(format!("{} has no web UI.", svc.name));
    }
    if get_service_status(svc).state != ServiceState::Active {
        return ActionFeedback::info(format!(
            "{} is not active yet — press Enter to start it first.",
            svc.name
        ));
    }
    let mut cmd = Command::new("xdg-open");
    cmd.arg(svc.web_url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            let _ = libc_setsid();
            Ok(())
        });
    }
    match cmd.spawn() {
        Ok(_) => ActionFeedback::ok(format!("Opening {} web UI ({}) in browser...", svc.name, svc.web_url)),
        Err(e) => ActionFeedback::err(format!("Failed to open {}: {e}", svc.web_url)),
    }
}

pub fn get_logs(svc: &ServiceDef, lines: usize) -> Vec<String> {
    let n = lines.max(1);
    match svc.kind {
        ServiceKind::Daemon => {
            let log_path = daemon_log_file(svc);
            match fs::read_to_string(&log_path) {
                Ok(content) => {
                    let all: Vec<String> = content.lines().map(|l| l.to_string()).collect();
                    if all.is_empty() {
                        vec!["(Empty log)".to_string()]
                    } else {
                        let start = all.len().saturating_sub(n);
                        all[start..].to_vec()
                    }
                }
                Err(_) => vec![format!("(No logs yet in {})", log_path.display())],
            }
        }
        ServiceKind::SystemdUser | ServiceKind::SystemdSystem => {
            let mut cmd = Command::new("journalctl");
            cmd.args(["-n", &n.to_string(), "--no-pager"]);
            if svc.kind == ServiceKind::SystemdUser {
                cmd.arg("--user");
            }
            cmd.args(["-u", svc.unit_or_bin]);
            match cmd.output() {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let collected: Vec<String> = stdout.lines().map(|l| l.to_string()).collect();
                    if !collected.is_empty() {
                        collected
                    } else {
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        vec![if stderr.is_empty() {
                            "(No log entries)".to_string()
                        } else {
                            stderr
                        }]
                    }
                }
                Err(e) => vec![format!("(journalctl failed: {e})")],
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_url_rejects_services_without_web_ui() {
        let ollama = get_service("ollama").unwrap();
        let fb = open_service_url(ollama);
        assert_eq!(fb.kind, FeedbackKind::Info);
        assert!(fb.message.contains("has no web UI"));
    }
}
