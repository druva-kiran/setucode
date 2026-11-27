//! Composer input state and permission mode cycling (P2-T9).
use setu_protocol::PermissionMode;

pub struct Composer {
    text: String,
    mode: PermissionMode,
}

impl Composer {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            mode: PermissionMode::Manual,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn mode(&self) -> PermissionMode {
        self.mode
    }

    pub fn push_char(&mut self, c: char) {
        self.text.push(c);
    }

    pub fn pop_char(&mut self) {
        self.text.pop();
    }

    pub fn clear(&mut self) -> String {
        let prev = self.text.clone();
        self.text.clear();
        prev
    }

    /// Cycle permission mode on Shift+Tab: Manual -> AcceptEdits -> Plan -> Auto (P2-T9).
    pub fn cycle_mode(&mut self) {
        self.mode = match self.mode {
            PermissionMode::Manual => PermissionMode::AcceptEdits,
            PermissionMode::AcceptEdits => PermissionMode::Plan,
            PermissionMode::Plan => PermissionMode::Auto,
            PermissionMode::Auto | PermissionMode::DontAsk | PermissionMode::BypassPermissions => {
                PermissionMode::Manual
            }
        };
    }

    /// Check if current text is a slash command.
    pub fn parse_slash_command(&self) -> Option<(&str, &str)> {
        let trimmed = self.text.trim();
        if let Some(cmd_text) = trimmed.strip_prefix('/') {
            let mut parts = cmd_text.splitn(2, ' ');
            let cmd = parts.next().unwrap_or("");
            let args = parts.next().unwrap_or("").trim();
            Some((cmd, args))
        } else {
            None
        }
    }
}

impl Default for Composer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_composer_mode_cycling() {
        let mut composer = Composer::new();
        assert_eq!(composer.mode(), PermissionMode::Manual);

        composer.cycle_mode();
        assert_eq!(composer.mode(), PermissionMode::AcceptEdits);

        composer.cycle_mode();
        assert_eq!(composer.mode(), PermissionMode::Plan);

        composer.cycle_mode();
        assert_eq!(composer.mode(), PermissionMode::Auto);

        composer.cycle_mode();
        assert_eq!(composer.mode(), PermissionMode::Manual);
    }

    #[test]
    fn test_parse_slash_command() {
        let mut composer = Composer::new();
        composer.push_char('/');
        for c in "rewind 2".chars() {
            composer.push_char(c);
        }

        let parsed = composer.parse_slash_command();
        assert_eq!(parsed, Some(("rewind", "2")));
    }
}
