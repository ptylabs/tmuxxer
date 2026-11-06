use std::env;
use std::io;
#[cfg(unix)]
use std::io::IsTerminal;
#[cfg(unix)]
use std::os::fd::AsFd;
use std::path::Path;
use std::process::{Command, Stdio};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TmuxError {
    #[error("tmux {action} failed for '{target}'")]
    CommandFailed {
        action: &'static str,
        target: String,
    },
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl From<TmuxError> for io::Error {
    fn from(error: TmuxError) -> Self {
        if let TmuxError::Io(error) = error {
            error
        } else {
            io::Error::other(error)
        }
    }
}

/// Name of the tmux-compatible executable: `tmux`, or `psmux` on Windows
/// when only psmux is installed.
pub fn program() -> &'static str {
    static PROGRAM: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    PROGRAM.get_or_init(|| {
        if cfg!(windows) && !on_path("tmux") && on_path("psmux") {
            "psmux"
        } else {
            "tmux"
        }
    })
}

fn on_path(name: &str) -> bool {
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&paths).any(|dir| dir.join(format!("{name}.exe")).is_file())
}

pub trait TmuxCommand {
    fn inside_tmux(&self) -> bool;
    fn server_running(&self) -> bool;
    fn sessions(&self) -> Vec<String>;
    fn has_session(&self, name: &str) -> bool;
    fn new_session(&self, name: &str, dir: &Path, detached: bool) -> Result<(), TmuxError>;
    fn new_session_with_command(
        &self,
        name: &str,
        command: &str,
        detached: bool,
    ) -> Result<(), TmuxError>;
    fn switch_client(&self, name: &str) -> Result<(), TmuxError>;
    fn attach(&self, name: &str) -> Result<(), TmuxError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemTmux;

impl TmuxCommand for SystemTmux {
    fn inside_tmux(&self) -> bool {
        env::var_os("TMUX").is_some()
    }

    fn server_running(&self) -> bool {
        Command::new(program())
            .args(["list-sessions"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn sessions(&self) -> Vec<String> {
        let output = Command::new(program())
            .args(["list-sessions", "-F", "#{session_name}"])
            .output();

        match output {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            _ => Vec::new(),
        }
    }

    fn has_session(&self, name: &str) -> bool {
        Command::new(program())
            .args(["has-session", "-t", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn new_session(&self, name: &str, dir: &Path, detached: bool) -> Result<(), TmuxError> {
        let dir = dir.to_string_lossy();
        let mut cmd = Command::new(program());
        cmd.arg("new-session");
        if detached {
            cmd.arg("-d");
        }
        cmd.args(["-s", name, "-c", dir.as_ref()]);
        if !detached {
            connect_terminal_input(&mut cmd)?;
        }
        let status = cmd.status()?;
        if status.success() {
            Ok(())
        } else {
            Err(TmuxError::CommandFailed {
                action: "new-session",
                target: name.to_string(),
            })
        }
    }

    fn new_session_with_command(
        &self,
        name: &str,
        command: &str,
        detached: bool,
    ) -> Result<(), TmuxError> {
        let mut cmd = Command::new(program());
        cmd.arg("new-session");
        if detached {
            cmd.arg("-d");
        }
        cmd.args(["-s", name, command]);
        if !detached {
            connect_terminal_input(&mut cmd)?;
        }
        let status = cmd.status()?;
        if status.success() {
            Ok(())
        } else {
            Err(TmuxError::CommandFailed {
                action: "new-session",
                target: name.to_string(),
            })
        }
    }

    fn switch_client(&self, name: &str) -> Result<(), TmuxError> {
        let status = Command::new(program())
            .args(["switch-client", "-t", name])
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(TmuxError::CommandFailed {
                action: "switch-client",
                target: name.to_string(),
            })
        }
    }

    fn attach(&self, name: &str) -> Result<(), TmuxError> {
        let mut cmd = Command::new(program());
        cmd.args(["attach", "-t", name]);
        connect_terminal_input(&mut cmd)?;
        let status = cmd.status()?;
        if status.success() {
            Ok(())
        } else {
            Err(TmuxError::CommandFailed {
                action: "attach",
                target: name.to_string(),
            })
        }
    }
}

#[cfg(unix)]
fn connect_terminal_input(cmd: &mut Command) -> io::Result<()> {
    // ZLE disconnects stdin. Duplicate a real terminal descriptor instead of
    // opening /dev/tty, which tmux explicitly rejects as a client terminal.
    if io::stdout().is_terminal() {
        cmd.stdin(Stdio::from(io::stdout().as_fd().try_clone_to_owned()?));
    } else if io::stderr().is_terminal() {
        cmd.stdin(Stdio::from(io::stderr().as_fd().try_clone_to_owned()?));
    } else if !io::stdin().is_terminal() {
        return Err(io::Error::other(
            "tmux requires a terminal to attach a client",
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn connect_terminal_input(_cmd: &mut Command) -> io::Result<()> {
    // Windows shells (PowerShell) keep the console attached; psmux inherits it.
    Ok(())
}
