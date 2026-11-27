//! Terminal user interface for SetuCode.
#![forbid(unsafe_code)]

pub mod composer;
pub mod renderer;

use composer::Composer;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TuiError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Terminal error: {0}")]
    Terminal(String),
}

pub struct AppState {
    pub composer: Composer,
    pub transcript: Vec<String>,
    pub status: String,
    pub is_dirty: bool,
    pub frame_duration: Duration,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            composer: Composer::new(),
            transcript: Vec::new(),
            status: "Ready".to_string(),
            is_dirty: true,
            // 33 ms tick for ~30 FPS rendering (P2-T9 Invariant 1)
            frame_duration: Duration::from_millis(33),
        }
    }

    pub fn append_transcript(&mut self, line: String) {
        self.transcript.push(line);
        self.is_dirty = true;
    }

    pub fn set_status(&mut self, status: String) {
        self.status = status;
        self.is_dirty = true;
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_state_fps_invariant() {
        let state = AppState::new();
        assert_eq!(state.frame_duration, Duration::from_millis(33));
        assert!(state.is_dirty);
    }
}
