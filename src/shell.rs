use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellLineKind {
    Prompt,
    Stdout,
    Stderr,
    Meta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellLine {
    pub text: String,
    pub kind: ShellLineKind,
}

#[derive(Debug, Clone)]
pub enum ShellEvent {
    Line(ShellLine),
    Finished { code: i32 },
}

pub struct RunningCommand {
    pub pid: u32,
    rx: Receiver<ShellEvent>,
}

unsafe extern "C" {
    #[link_name = "setsid"]
    fn libc_setsid() -> i32;
}

impl RunningCommand {
    pub fn spawn(cmd_line: &str, cwd: &Path) -> Result<Self, String> {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", cmd_line])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // Own session/process group so Ctrl+C can cancel child trees cleanly.
        unsafe {
            cmd.pre_exec(|| {
                let _ = libc_setsid();
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn shell command: {e}"))?;
        let pid = child.id();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (tx, rx) = mpsc::channel::<ShellEvent>();

        thread::spawn(move || {
            let tx_err = tx.clone();
            let err_handle = stderr.map(|err_pipe| {
                thread::spawn(move || {
                    let reader = BufReader::new(err_pipe);
                    for line in reader.lines().map_while(Result::ok) {
                        if tx_err
                            .send(ShellEvent::Line(ShellLine {
                                text: line,
                                kind: ShellLineKind::Stderr,
                            }))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
            });

            if let Some(out_pipe) = stdout {
                let reader = BufReader::new(out_pipe);
                for line in reader.lines().map_while(Result::ok) {
                    if tx
                        .send(ShellEvent::Line(ShellLine {
                            text: line,
                            kind: ShellLineKind::Stdout,
                        }))
                        .is_err()
                    {
                        break;
                    }
                }
            }

            if let Some(h) = err_handle {
                let _ = h.join();
            }

            let code = child
                .wait()
                .ok()
                .and_then(|s| s.code())
                .unwrap_or(-1);
            let _ = tx.send(ShellEvent::Finished { code });
        });

        Ok(Self { pid, rx })
    }

    pub fn try_recv(&self) -> Option<ShellEvent> {
        self.rx.try_recv().ok()
    }

    pub fn cancel(&self) {
        let pg = format!("-{}", self.pid);
        let _ = Command::new("kill").args(["-TERM", "--", &pg]).status();
    }
}

impl Drop for RunningCommand {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Resolves a `cd` argument against `cwd`, supporting `~`, `~/...`, relative and absolute paths.
pub fn resolve_cd_target(cwd: &Path, arg: &str, home: &Path) -> PathBuf {
    let trimmed = arg.trim();
    if trimmed.is_empty() || trimmed == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home.join(rest);
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    }
}

pub fn format_short_cwd(cwd: &Path, home: &Path) -> String {
    if let Ok(rel) = cwd.strip_prefix(home) {
        if rel.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", rel.display())
        }
    } else {
        cwd.display().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_cd_targets_and_short_cwd() {
        let home = Path::new("/home/shwki");
        let cwd = Path::new("/home/shwki/Documents");
        assert_eq!(resolve_cd_target(cwd, "", home), PathBuf::from("/home/shwki"));
        assert_eq!(resolve_cd_target(cwd, "~", home), PathBuf::from("/home/shwki"));
        assert_eq!(
            resolve_cd_target(cwd, "~/Videos", home),
            PathBuf::from("/home/shwki/Videos")
        );
        assert_eq!(
            resolve_cd_target(cwd, "Cupula_Central", home),
            PathBuf::from("/home/shwki/Documents/Cupula_Central")
        );
        assert_eq!(resolve_cd_target(cwd, "/tmp", home), PathBuf::from("/tmp"));
        assert_eq!(format_short_cwd(cwd, home), "~/Documents");
        assert_eq!(format_short_cwd(home, home), "~");
    }
}
