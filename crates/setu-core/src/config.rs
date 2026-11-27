//! Layered configuration loader and security validator.
use serde::{Deserialize, Serialize};
use setu_protocol::PermissionMode;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error loading config from {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("TOML parse error in {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("Security violation: {0}")]
    SecurityViolation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
#[derive(Default)]
pub struct Config {
    pub model: ModelConfig,
    pub permissions: PermissionsConfig,
    pub sandbox: SandboxConfig,
    pub tools: ToolsConfig,
    pub edit: EditConfig,
    pub context: ContextConfig,
    pub tui: TuiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModelConfig {
    pub provider: String,
    pub name: String,
    pub reasoning_effort: String,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            provider: "anthropic".into(),
            name: "claude-3-7-sonnet-20250219".into(),
            reasoning_effort: "high".into(),
            api_key: None,
            base_url: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PermissionsConfig {
    pub mode: PermissionMode,
}

impl Default for PermissionsConfig {
    fn default() -> Self {
        Self {
            mode: PermissionMode::Manual,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SandboxConfig {
    pub enabled: bool,
    pub network: String,
    pub allow_domains: Vec<String>,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            network: "off".into(),
            allow_domains: vec![
                "crates.io".into(),
                "static.crates.io".into(),
                "github.com".into(),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ToolsConfig {
    pub max_lines: usize,
    pub max_bytes: usize,
    pub max_tokens: usize,
    pub parallelism: usize,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            max_lines: 2000,
            max_bytes: 51200,
            max_tokens: 10000,
            parallelism: 5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EditConfig {
    pub strategy: String,
    pub allow_stale_unique: bool,
}

impl Default for EditConfig {
    fn default() -> Self {
        Self {
            strategy: "auto".into(),
            allow_stale_unique: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ContextConfig {
    pub prune_protect_tokens: usize,
    pub prune_minimum_tokens: usize,
    pub compaction_reserve_tokens: usize,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            prune_protect_tokens: 40000,
            prune_minimum_tokens: 20000,
            compaction_reserve_tokens: 20000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TuiConfig {
    pub fps: u32,
    pub sync_output: bool,
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            fps: 30,
            sync_output: true,
        }
    }
}

/// Partial configuration for layered loading.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartialConfig {
    pub model: Option<PartialModelConfig>,
    pub permissions: Option<PartialPermissionsConfig>,
    pub sandbox: Option<PartialSandboxConfig>,
    pub tools: Option<PartialToolsConfig>,
    pub edit: Option<PartialEditConfig>,
    pub context: Option<PartialContextConfig>,
    pub tui: Option<PartialTuiConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartialModelConfig {
    pub provider: Option<String>,
    pub name: Option<String>,
    pub reasoning_effort: Option<String>,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartialPermissionsConfig {
    pub mode: Option<PermissionMode>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartialSandboxConfig {
    pub enabled: Option<bool>,
    pub network: Option<String>,
    pub allow_domains: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartialToolsConfig {
    pub max_lines: Option<usize>,
    pub max_bytes: Option<usize>,
    pub max_tokens: Option<usize>,
    pub parallelism: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartialEditConfig {
    pub strategy: Option<String>,
    pub allow_stale_unique: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartialContextConfig {
    pub prune_protect_tokens: Option<usize>,
    pub prune_minimum_tokens: Option<usize>,
    pub compaction_reserve_tokens: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartialTuiConfig {
    pub fps: Option<u32>,
    pub sync_output: Option<bool>,
}

impl Config {
    /// Merge layered configurations:
    /// defaults < user_config (~/.setucode/config.toml) < project_config (<repo>/.setucode/config.toml) < cli_overrides
    pub fn load_layered(
        user_config_path: Option<&Path>,
        project_config_path: Option<&Path>,
        cli_overrides: Option<PartialConfig>,
    ) -> Result<Self, ConfigError> {
        let mut config = Config::default();

        if let Some(path) = user_config_path
            && path.exists()
        {
            let partial = Self::read_partial_file(path)?;
            config.merge_partial(partial);
        }

        if let Some(path) = project_config_path
            && path.exists()
        {
            let partial = Self::read_partial_file(path)?;
            // Security rule: Repo config can NEVER enable `auto` or `bypass_permissions`
            if let Some(ref perms) = partial.permissions
                && let Some(mode) = perms.mode
                && matches!(
                    mode,
                    PermissionMode::Auto | PermissionMode::BypassPermissions
                )
            {
                return Err(ConfigError::SecurityViolation(format!(
                    "Project config at {} cannot declare permission_mode '{:?}'",
                    path.display(),
                    mode
                )));
            }
            config.merge_partial(partial);
        }

        if let Some(cli) = cli_overrides {
            config.merge_partial(cli);
        }

        Ok(config)
    }

    fn read_partial_file(path: &Path) -> Result<PartialConfig, ConfigError> {
        let content = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        toml::from_str(&content).map_err(|source| ConfigError::Parse {
            path: path.to_path_buf(),
            source,
        })
    }

    pub fn merge_partial(&mut self, partial: PartialConfig) {
        if let Some(m) = partial.model {
            if let Some(v) = m.provider {
                self.model.provider = v;
            }
            if let Some(v) = m.name {
                self.model.name = v;
            }
            if let Some(v) = m.reasoning_effort {
                self.model.reasoning_effort = v;
            }
            if let Some(v) = m.api_key {
                self.model.api_key = Some(v);
            }
            if let Some(v) = m.base_url {
                self.model.base_url = Some(v);
            }
        }
        if let Some(p) = partial.permissions
            && let Some(v) = p.mode
        {
            self.permissions.mode = v;
        }
        if let Some(s) = partial.sandbox {
            if let Some(v) = s.enabled {
                self.sandbox.enabled = v;
            }
            if let Some(v) = s.network {
                self.sandbox.network = v;
            }
            if let Some(v) = s.allow_domains {
                self.sandbox.allow_domains = v;
            }
        }
        if let Some(t) = partial.tools {
            if let Some(v) = t.max_lines {
                self.tools.max_lines = v;
            }
            if let Some(v) = t.max_bytes {
                self.tools.max_bytes = v;
            }
            if let Some(v) = t.max_tokens {
                self.tools.max_tokens = v;
            }
            if let Some(v) = t.parallelism {
                self.tools.parallelism = v;
            }
        }
        if let Some(e) = partial.edit {
            if let Some(v) = e.strategy {
                self.edit.strategy = v;
            }
            if let Some(v) = e.allow_stale_unique {
                self.edit.allow_stale_unique = v;
            }
        }
        if let Some(c) = partial.context {
            if let Some(v) = c.prune_protect_tokens {
                self.context.prune_protect_tokens = v;
            }
            if let Some(v) = c.prune_minimum_tokens {
                self.context.prune_minimum_tokens = v;
            }
            if let Some(v) = c.compaction_reserve_tokens {
                self.context.compaction_reserve_tokens = v;
            }
        }
        if let Some(ui) = partial.tui {
            if let Some(v) = ui.fps {
                self.tui.fps = v;
            }
            if let Some(v) = ui.sync_output {
                self.tui.sync_output = v;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_config_precedence() {
        let dir = tempdir().unwrap();
        let user_file = dir.path().join("user.toml");
        let project_file = dir.path().join("project.toml");

        std::fs::write(
            &user_file,
            r#"
            [model]
            provider = "openai"
            name = "o3-mini"
            [permissions]
            mode = "accept_edits"
            "#,
        )
        .unwrap();

        std::fs::write(
            &project_file,
            r#"
            [model]
            name = "o1"
            [tools]
            parallelism = 10
            "#,
        )
        .unwrap();

        let cli = PartialConfig {
            model: Some(PartialModelConfig {
                provider: Some("gemini".into()),
                name: None,
                reasoning_effort: None,
                api_key: None,
                base_url: None,
            }),
            permissions: None,
            sandbox: None,
            tools: None,
            edit: None,
            context: None,
            tui: None,
        };

        let config =
            Config::load_layered(Some(&user_file), Some(&project_file), Some(cli)).unwrap();

        // CLI overrides provider
        assert_eq!(config.model.provider, "gemini");
        // Project config overrides user name
        assert_eq!(config.model.name, "o1");
        // User config sets permissions mode
        assert_eq!(config.permissions.mode, PermissionMode::AcceptEdits);
        // Project config overrides parallelism
        assert_eq!(config.tools.parallelism, 10);
    }

    #[test]
    fn test_reject_project_auto_privilege_escalation() {
        let dir = tempdir().unwrap();
        let project_file = dir.path().join("project.toml");

        std::fs::write(
            &project_file,
            r#"
            [permissions]
            mode = "auto"
            "#,
        )
        .unwrap();

        let err = Config::load_layered(None, Some(&project_file), None).unwrap_err();
        match err {
            ConfigError::SecurityViolation(msg) => {
                assert!(msg.contains("cannot declare permission_mode 'Auto'"));
            }
            _ => panic!("Expected SecurityViolation error"),
        }
    }

    #[test]
    fn test_reject_project_bypass_permissions() {
        let dir = tempdir().unwrap();
        let project_file = dir.path().join("project.toml");

        std::fs::write(
            &project_file,
            r#"
            [permissions]
            mode = "bypass_permissions"
            "#,
        )
        .unwrap();

        let err = Config::load_layered(None, Some(&project_file), None).unwrap_err();
        assert!(matches!(err, ConfigError::SecurityViolation(_)));
    }
}
