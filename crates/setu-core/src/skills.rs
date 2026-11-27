//! Hierarchical instructions, path-scoped rules, and on-demand SKILL.md expansion (P4-T5).
use globset::Glob;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillMetadata {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct PathScopedRule {
    pub glob_pattern: String,
    pub content: String,
}

pub struct InstructionLoader;

impl InstructionLoader {
    /// Discover and layer instructions up to 32 KiB combined cap:
    /// ~/.setucode/AGENTS.md -> repo/AGENTS.md (or CLAUDE.md) -> AGENTS.local.md
    pub fn load_layered_instructions(repo_root: &Path) -> String {
        const MAX_TOTAL_BYTES: usize = 32 * 1024; // 32 KiB cap
        let mut combined = String::new();

        // 1. User-level AGENTS.md
        if let Ok(home) = std::env::var("HOME") {
            let user_agents = PathBuf::from(home).join(".setucode").join("AGENTS.md");
            if user_agents.exists()
                && let Ok(text) = fs::read_to_string(&user_agents)
            {
                combined.push_str("<!-- User-level AGENTS.md -->\n");
                combined.push_str(&text);
                combined.push('\n');
            }
        }

        // 2. Repo-level AGENTS.md (fallback CLAUDE.md)
        let repo_agents = repo_root.join("AGENTS.md");
        let claude_md = repo_root.join("CLAUDE.md");
        if repo_agents.exists() {
            if let Ok(text) = fs::read_to_string(&repo_agents) {
                combined.push_str("<!-- Project AGENTS.md -->\n");
                combined.push_str(&text);
                combined.push('\n');
            }
        } else if claude_md.exists()
            && let Ok(text) = fs::read_to_string(&claude_md)
        {
            combined.push_str("<!-- Project CLAUDE.md fallback -->\n");
            combined.push_str(&text);
            combined.push('\n');
        }

        // 3. Local gitignored AGENTS.local.md
        let local_agents = repo_root.join("AGENTS.local.md");
        if local_agents.exists()
            && let Ok(text) = fs::read_to_string(&local_agents)
        {
            combined.push_str("<!-- Local AGENTS.local.md -->\n");
            combined.push_str(&text);
            combined.push('\n');
        }

        if combined.len() > MAX_TOTAL_BYTES {
            combined.truncate(MAX_TOTAL_BYTES);
            combined.push_str("\n[Combined instructions truncated to 32 KiB cap]");
        }

        combined
    }

    /// Load path-scoped rule if target path matches the rule's glob pattern.
    pub fn match_path_scoped_rules(rules: &[PathScopedRule], target_path: &Path) -> Vec<String> {
        let mut matches = Vec::new();
        let target_str = target_path.to_string_lossy();

        for rule in rules {
            if let Ok(glob) = Glob::new(&rule.glob_pattern) {
                let matcher = glob.compile_matcher();
                if matcher.is_match(&*target_str) {
                    matches.push(rule.content.clone());
                }
            }
        }

        matches
    }

    /// On-demand progressive expansion of SKILL.md with $ARGUMENTS substitution.
    pub fn expand_skill(content: &str, arguments: &str) -> String {
        content.replace("$ARGUMENTS", arguments)
    }

    /// Discover available SKILL.md modules in standard directory paths.
    pub fn discover_skills(repo_root: &Path) -> Vec<SkillMetadata> {
        let mut results = Vec::new();
        let search_dirs = [
            repo_root.join(".agents").join("skills"),
            repo_root.join("skills"),
            repo_root.join(".setucode").join("skills"),
        ];

        for dir in &search_dirs {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        let skill_file = path.join("SKILL.md");
                        if skill_file.exists() {
                            let name = path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string();
                            let description = fs::read_to_string(&skill_file)
                                .ok()
                                .and_then(|t| {
                                    t.lines()
                                        .find(|l| !l.trim().is_empty())
                                        .map(|l| l.trim_start_matches('#').trim().to_string())
                                })
                                .unwrap_or_else(|| "Custom skill".into());
                            results.push(SkillMetadata {
                                name,
                                description,
                                path: skill_file,
                            });
                        }
                    }
                }
            }
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_layered_instructions_loading_and_claude_fallback() {
        let dir = tempdir().unwrap();
        let repo = dir.path();

        // Write CLAUDE.md fallback
        fs::write(repo.join("CLAUDE.md"), "Instruction from Claude.md\n").unwrap();
        let loaded = InstructionLoader::load_layered_instructions(repo);
        assert!(loaded.contains("Instruction from Claude.md"));

        // When AGENTS.md exists, it takes precedence
        fs::write(repo.join("AGENTS.md"), "Instruction from AGENTS.md\n").unwrap();
        let loaded2 = InstructionLoader::load_layered_instructions(repo);
        assert!(loaded2.contains("Instruction from AGENTS.md"));
        assert!(!loaded2.contains("Instruction from Claude.md"));
    }

    #[test]
    fn test_path_scoped_rules_matching() {
        let rules = vec![
            PathScopedRule {
                glob_pattern: "**/*.rs".into(),
                content: "Rule for Rust files".into(),
            },
            PathScopedRule {
                glob_pattern: "**/*.py".into(),
                content: "Rule for Python files".into(),
            },
        ];

        let matched = InstructionLoader::match_path_scoped_rules(&rules, Path::new("src/main.rs"));
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0], "Rule for Rust files");
    }

    #[test]
    fn test_skill_arguments_expansion() {
        let skill_template = "Execute deployment to target: $ARGUMENTS.";
        let expanded = InstructionLoader::expand_skill(skill_template, "staging-us-east-1");
        assert_eq!(expanded, "Execute deployment to target: staging-us-east-1.");
    }
}
