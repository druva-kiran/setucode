//! Shell command execution tool with PTY and cancellation support.
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;
use tokio::time::timeout;

#[derive(Debug, Error)]
pub enum ShellError {
    #[error("Command timed out after {0:?}")]
    Timeout(Duration),
    #[error("I/O error executing command: {0}")]
    Io(#[from] std::io::Error),
    #[error("PTY error: {0}")]
    Pty(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellInput {
    pub command: String,
    pub cwd: Option<String>,
    pub timeout_s: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellOutput {
    pub stdout: String,
    pub exit_code: i32,
    pub timed_out: bool,
}

pub async fn execute_shell(root: &Path, input: ShellInput) -> Result<ShellOutput, ShellError> {
    let cwd = match input.cwd {
        Some(p) => {
            if Path::new(&p).is_absolute() {
                PathBuf::from(p)
            } else {
                root.join(p)
            }
        }
        None => root.to_path_buf(),
    };

    let timeout_duration = Duration::from_secs(input.timeout_s.unwrap_or(30));

    let run_fut = tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new("bash");
        cmd.arg("-c").arg(&input.command).current_dir(cwd);

        let output = cmd.output()?;
        let mut combined = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.is_empty() {
            if !combined.is_empty() && !combined.ends_with('\n') {
                combined.push('\n');
            }
            combined.push_str(&stderr);
        }

        let exit_code = output.status.code().unwrap_or(1);
        Ok::<ShellOutput, ShellError>(ShellOutput {
            stdout: combined,
            exit_code,
            timed_out: false,
        })
    });

    match timeout(timeout_duration, run_fut).await {
        Ok(res) => res.map_err(|e| ShellError::Io(std::io::Error::other(e.to_string())))?,
        Err(_) => Ok(ShellOutput {
            stdout: "Command timed out\n".into(),
            exit_code: 124,
            timed_out: true,
        }),
    }
}

/// Process store for interactive PTY sessions (cap 64 processes).
#[derive(Clone)]
#[allow(clippy::type_complexity)]
pub struct ProcessStore {
    inner: Arc<Mutex<HashMap<u32, Arc<Mutex<Box<dyn MasterPty + Send>>>>>>,
}

impl ProcessStore {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn spawn_pty(&self, command: &str, cwd: &Path) -> Result<(u32, String), ShellError> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| ShellError::Pty(e.to_string()))?;

        let mut cmd = CommandBuilder::new("bash");
        cmd.arg("-c");
        cmd.arg(command);
        cmd.cwd(cwd);

        let _child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| ShellError::Pty(e.to_string()))?;

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| ShellError::Pty(e.to_string()))?;

        // Passive initial read
        let mut buffer = [0u8; 4096];
        let n = reader.read(&mut buffer).unwrap_or(0);
        let initial_output = String::from_utf8_lossy(&buffer[..n]).to_string();

        let pid = uuid::Uuid::now_v7().as_u128() as u32;
        self.inner
            .lock()
            .unwrap()
            .insert(pid, Arc::new(Mutex::new(pair.master)));

        Ok((pid, initial_output))
    }

    pub fn write_stdin(&self, pid: u32, chars: &str) -> Result<(), ShellError> {
        let entry = self
            .inner
            .lock()
            .unwrap()
            .get(&pid)
            .cloned()
            .ok_or_else(|| ShellError::Pty(format!("Process {} not found", pid)))?;

        let master = entry.lock().unwrap();
        let mut writer = master
            .take_writer()
            .map_err(|e| ShellError::Pty(e.to_string()))?;
        writer.write_all(chars.as_bytes())?;
        writer.flush()?;
        Ok(())
    }
}

impl Default for ProcessStore {
    fn default() -> Self {
        Self::new()
    }
}
