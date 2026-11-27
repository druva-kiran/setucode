//! Configuration, environment loading, and provider resolution.
#![forbid(unsafe_code)]

use anyhow::Result;
use setu_core::providers::Provider;
use setu_core::providers::anthropic::AnthropicProvider;
use setu_core::providers::gemini::GeminiProvider;
use setu_core::providers::openai::OpenAiProvider;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub provider: String,
    pub model: String,
    pub endpoint: Option<String>,
    pub api_key: String,
    pub workspace: PathBuf,
}

impl AppConfig {
    /// Load configuration by parsing `.env` and inspecting environment variables.
    pub fn load(cwd: &Path) -> Self {
        let env_map = parse_dotenv(cwd);
        let get = |k: &str| -> Option<String> {
            env_map
                .get(k)
                .cloned()
                .or_else(|| std::env::var(k).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };

        let raw_provider = get("LLM_PROVIDER")
            .unwrap_or_default()
            .trim()
            .to_lowercase();

        let openai_endpoint = get("OPENAI_BASE_URL")
            .or_else(|| get("OPENAI_API_BASE"))
            .or_else(|| get("LLM_BASE_URL"));

        let anthropic_endpoint = get("ANTHROPIC_BASE_URL");
        let gemini_endpoint = get("GEMINI_BASE_URL").or_else(|| get("GEMINI_API_ENDPOINT"));

        let raw_model = get("LLM_MODEL").unwrap_or_default().trim().to_string();

        let workspace = get("WORKSPACE_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| cwd.to_path_buf());

        let (provider, model, endpoint, api_key) = if raw_provider == "ollama" {
            let ep = openai_endpoint.unwrap_or_else(|| "http://localhost:11434/v1".to_string());
            let m = if raw_model.is_empty() {
                "llama3.2".to_string()
            } else {
                raw_model
            };
            let key = get("OPENAI_API_KEY").unwrap_or_default();
            ("ollama".to_string(), m, Some(ep), key)
        } else if raw_provider == "openrouter" {
            let ep = openai_endpoint.unwrap_or_else(|| "https://openrouter.ai/api/v1".to_string());
            let m = if raw_model.is_empty() {
                "anthropic/claude-3.5-sonnet".to_string()
            } else {
                raw_model
            };
            let key = get("OPENAI_API_KEY").unwrap_or_default();
            ("openrouter".to_string(), m, Some(ep), key)
        } else if raw_provider == "claude" || raw_provider == "anthropic" {
            let m = if raw_model.is_empty() {
                "claude-3-7-sonnet-20250219".to_string()
            } else {
                raw_model
            };
            let key = get("ANTHROPIC_API_KEY").unwrap_or_default();
            ("claude".to_string(), m, anthropic_endpoint, key)
        } else if raw_provider == "gemini" {
            let m = if raw_model.is_empty() {
                "gemini-2.5-pro".to_string()
            } else {
                raw_model
            };
            let key = get("GEMINI_API_KEY").unwrap_or_default();
            ("gemini".to_string(), m, gemini_endpoint, key)
        } else if raw_provider == "openai" {
            let m = if raw_model.is_empty() {
                "gpt-4o".to_string()
            } else {
                raw_model
            };
            let key = get("OPENAI_API_KEY").unwrap_or_default();
            ("openai".to_string(), m, openai_endpoint, key)
        } else if let Some(ref ep) = openai_endpoint {
            let m = if raw_model.is_empty() {
                "llama3.2".to_string()
            } else {
                raw_model
            };
            let key = get("OPENAI_API_KEY").unwrap_or_default();
            ("custom".to_string(), m, Some(ep.clone()), key)
        } else if let Some(key) = get("ANTHROPIC_API_KEY") {
            let m = if raw_model.is_empty() {
                "claude-3-7-sonnet-20250219".to_string()
            } else {
                raw_model
            };
            ("claude".to_string(), m, anthropic_endpoint, key)
        } else if let Some(key) = get("OPENAI_API_KEY") {
            let m = if raw_model.is_empty() {
                "gpt-4o".to_string()
            } else {
                raw_model
            };
            ("openai".to_string(), m, openai_endpoint, key)
        } else if let Some(key) = get("GEMINI_API_KEY") {
            let m = if raw_model.is_empty() {
                "gemini-2.5-pro".to_string()
            } else {
                raw_model
            };
            ("gemini".to_string(), m, gemini_endpoint, key)
        } else {
            // Default placeholder
            (
                "openai".to_string(),
                "gpt-4o".to_string(),
                None,
                "".to_string(),
            )
        };

        Self {
            provider,
            model,
            endpoint,
            api_key,
            workspace,
        }
    }

    /// Masked string for API key display.
    pub fn masked_key(&self) -> String {
        if self.api_key.is_empty() {
            if self.endpoint.is_some() || self.provider == "ollama" {
                "[none required]".to_string()
            } else {
                "[not configured]".to_string()
            }
        } else if self.api_key.len() <= 8 {
            "********".to_string()
        } else {
            let start = &self.api_key[..4];
            let end = &self.api_key[self.api_key.len() - 4..];
            format!("{}...{}", start, end)
        }
    }
}

/// Parse `.env` candidates into a key-value map without modifying process environment.
pub fn parse_dotenv(cwd: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let candidates = [
        cwd.join(".env"),
        PathBuf::from(".env"),
        PathBuf::from("../.env"),
    ];
    for path in &candidates {
        if path.exists() {
            if let Ok(content) = fs::read_to_string(path) {
                for line in content.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    if let Some((key, val)) = trimmed.split_once('=') {
                        let key = key.trim().to_string();
                        let mut val = val.trim().to_string();
                        if ((val.starts_with('"') && val.ends_with('"'))
                            || (val.starts_with('\'') && val.ends_with('\'')))
                            && val.len() >= 2
                        {
                            val = val[1..val.len() - 1].to_string();
                        }
                        map.insert(key, val);
                    }
                }
            }
            break;
        }
    }
    map
}

/// Update or append a single key/value pair in `.env`.
pub fn update_env_file(cwd: &Path, key: &str, val: &str) -> io::Result<()> {
    let env_path = cwd.join(".env");
    let content = if env_path.exists() {
        fs::read_to_string(&env_path)?
    } else {
        String::new()
    };

    let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
    let mut found = false;
    let prefix = format!("{}=", key);

    for line in &mut lines {
        if line.trim().starts_with(&prefix) {
            *line = format!("{}={}", key, val);
            found = true;
            break;
        }
    }

    if !found {
        lines.push(format!("{}={}", key, val));
    }

    fs::write(&env_path, lines.join("\n") + "\n")?;
    Ok(())
}

/// Build appropriate Provider instance matching user config.
pub fn build_provider_from_config(cfg: &AppConfig) -> Box<dyn Provider> {
    match cfg.provider.as_str() {
        "claude" | "anthropic" => {
            let key = if cfg.api_key.is_empty() {
                "dummy".to_string()
            } else {
                cfg.api_key.clone()
            };
            Box::new(
                AnthropicProvider::new(key, cfg.model.clone()).with_base_url(cfg.endpoint.clone()),
            )
        }
        "gemini" => {
            let key = if cfg.api_key.is_empty() {
                "dummy".to_string()
            } else {
                cfg.api_key.clone()
            };
            Box::new(
                GeminiProvider::new(key, cfg.model.clone()).with_base_url(cfg.endpoint.clone()),
            )
        }
        _ => {
            // "openai", "ollama", "openrouter", "custom"
            let key = if cfg.api_key.is_empty() {
                "no-key-required".to_string()
            } else {
                cfg.api_key.clone()
            };
            Box::new(
                OpenAiProvider::new(key, cfg.model.clone()).with_base_url(cfg.endpoint.clone()),
            )
        }
    }
}

/// Print current configuration in a styled panel.
pub fn show_config(cfg: &AppConfig) {
    println!(
        "\x1b[36m╭─ \x1b[1;37mConfiguration\x1b[0m \x1b[36m────────────────────────────────────────╮\x1b[0m"
    );
    println!(
        "\x1b[36m│\x1b[0m  🤖 \x1b[1mProvider\x1b[0m  : \x1b[1;36m{:<38}\x1b[0m \x1b[36m│\x1b[0m",
        cfg.provider
    );
    println!(
        "\x1b[36m│\x1b[0m  ⚡ \x1b[1mModel\x1b[0m     : \x1b[1;37m{:<38}\x1b[0m \x1b[36m│\x1b[0m",
        cfg.model
    );
    let ep_display = cfg
        .endpoint
        .clone()
        .unwrap_or_else(|| "[default cloud API]".to_string());
    println!(
        "\x1b[36m│\x1b[0m  🌐 \x1b[1mEndpoint\x1b[0m  : \x1b[2;37m{:<38}\x1b[0m \x1b[36m│\x1b[0m",
        ep_display
    );
    println!(
        "\x1b[36m│\x1b[0m  🔑 \x1b[1mAPI Key\x1b[0m   : \x1b[2;37m{:<38}\x1b[0m \x1b[36m│\x1b[0m",
        cfg.masked_key()
    );
    let ws_str = cfg.workspace.display().to_string();
    let ws_truncated = if ws_str.len() > 38 {
        format!("...{}", &ws_str[ws_str.len() - 35..])
    } else {
        ws_str
    };
    println!(
        "\x1b[36m│\x1b[0m  📁 \x1b[1mWorkspace\x1b[0m : \x1b[2;37m{:<38}\x1b[0m \x1b[36m│\x1b[0m",
        ws_truncated
    );
    println!("\x1b[36m╰────────────────────────────────────────────────────────╯\x1b[0m\n");
}

/// Interactive setup wizard identical to the Python flow.
pub fn run_setup_wizard(cwd: &Path) -> Result<AppConfig> {
    println!("\n\x1b[36m──────────────────────────────────────────────────\x1b[0m");
    println!("  \x1b[1;37mSetuCode Setup Wizard\x1b[0m");
    println!("\x1b[36m──────────────────────────────────────────────────\x1b[0m\n");
    println!("Select your LLM provider:\n");
    println!("  1. Claude (Anthropic)");
    println!("  2. OpenAI (Official)");
    println!("  3. Gemini (Google)");
    println!("  4. Custom Endpoint (Ollama, OpenRouter, LMStudio, vLLM)\n");

    let stdin = io::stdin();
    let choice: String;
    loop {
        print!("Enter 1, 2, 3, or 4: ");
        io::stdout().flush()?;
        let mut line = String::new();
        stdin.read_line(&mut line)?;
        let trimmed = line.trim();
        if matches!(trimmed, "1" | "2" | "3" | "4") {
            choice = trimmed.to_string();
            break;
        }
    }

    let (provider, key_env, default_model, default_endpoint_key) = match choice.as_str() {
        "1" => (
            "claude",
            "ANTHROPIC_API_KEY",
            "claude-3-7-sonnet-20250219",
            "ANTHROPIC_BASE_URL",
        ),
        "2" => ("openai", "OPENAI_API_KEY", "gpt-4o", "OPENAI_BASE_URL"),
        "3" => (
            "gemini",
            "GEMINI_API_KEY",
            "gemini-2.5-pro",
            "GEMINI_BASE_URL",
        ),
        _ => ("openai", "OPENAI_API_KEY", "llama3.2", "OPENAI_BASE_URL"),
    };

    let mut endpoint = String::new();
    let mut api_key = String::new();

    if choice == "4" {
        print!("Custom Base URL [http://localhost:11434/v1]: ");
        io::stdout().flush()?;
        let mut line = String::new();
        stdin.read_line(&mut line)?;
        let trimmed = line.trim();
        endpoint = if trimmed.is_empty() {
            "http://localhost:11434/v1".to_string()
        } else {
            trimmed.to_string()
        };

        print!("API Key (optional for local models): ");
        io::stdout().flush()?;
        let mut key_line = String::new();
        stdin.read_line(&mut key_line)?;
        let trimmed_key = key_line.trim();
        if !trimmed_key.is_empty() {
            api_key = trimmed_key.to_string();
        }
    } else {
        print!("{}: ", key_env);
        io::stdout().flush()?;
        let mut key_line = String::new();
        stdin.read_line(&mut key_line)?;
        api_key = key_line.trim().to_string();

        print!("Custom Base URL (press Enter to skip): ");
        io::stdout().flush()?;
        let mut ep_line = String::new();
        stdin.read_line(&mut ep_line)?;
        let trimmed = ep_line.trim();
        if !trimmed.is_empty() {
            endpoint = trimmed.to_string();
        }
    }

    print!("Model name [{}]: ", default_model);
    io::stdout().flush()?;
    let mut model_line = String::new();
    stdin.read_line(&mut model_line)?;
    let model = if model_line.trim().is_empty() {
        default_model.to_string()
    } else {
        model_line.trim().to_string()
    };

    print!("Workspace path [{}]: ", cwd.display());
    io::stdout().flush()?;
    let mut ws_line = String::new();
    stdin.read_line(&mut ws_line)?;
    let workspace_str = if ws_line.trim().is_empty() {
        cwd.display().to_string()
    } else {
        ws_line.trim().to_string()
    };

    // Save to .env
    update_env_file(cwd, "LLM_PROVIDER", provider)?;
    update_env_file(cwd, "LLM_MODEL", &model)?;
    if !api_key.is_empty() {
        update_env_file(cwd, key_env, &api_key)?;
    }
    if !endpoint.is_empty() {
        update_env_file(cwd, default_endpoint_key, &endpoint)?;
    }
    update_env_file(cwd, "WORKSPACE_ROOT", &workspace_str)?;

    println!("\n\x1b[32m✓ Configuration saved to .env\x1b[0m");
    println!("  Provider : \x1b[1;36m{}\x1b[0m", provider);
    println!("  Model    : \x1b[1;37m{}\x1b[0m", model);
    if !endpoint.is_empty() {
        println!("  Endpoint : \x1b[2;37m{}\x1b[0m", endpoint);
    }
    println!("  Workspace: {}\n", workspace_str);

    Ok(AppConfig::load(cwd))
}
