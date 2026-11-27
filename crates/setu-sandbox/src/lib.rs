//! Sandbox isolation for SetuCode child processes.
// Allow isolated, documented unsafe blocks for low-level process controls on Unix
#![allow(unsafe_code)]

pub mod linux;
pub mod macos;
pub mod proxy;

use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SandboxError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Sandbox unavailable: {0}")]
    Unavailable(String),
    #[error("Configuration error: {0}")]
    Config(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxStatus {
    Available,
    Degraded(String),
    Unavailable(String),
}

#[derive(Debug, Clone)]
pub struct SandboxConfig {
    pub enabled: bool,
    pub workspace_root: PathBuf,
    pub allow_network: bool,
    pub allowed_domains: Vec<String>,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            workspace_root: PathBuf::from("."),
            allow_network: false,
            allowed_domains: Vec::new(),
        }
    }
}
