//! macOS Seatbelt sandbox isolation.
use crate::{SandboxConfig, SandboxError, SandboxStatus};
use std::process::Command;

pub struct MacOsSandbox {
    #[allow(dead_code)]
    config: SandboxConfig,
}

impl MacOsSandbox {
    pub fn new(config: SandboxConfig) -> Self {
        Self { config }
    }

    pub fn check_status(&self) -> SandboxStatus {
        SandboxStatus::Unavailable("Running on non-macOS".into())
    }

    pub fn wrap_command(&self, _cmd: &mut Command) -> Result<(), SandboxError> {
        Ok(())
    }
}
