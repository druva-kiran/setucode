//! Strictness-first policy engine and permission rule evaluator (P3-T1).
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub mod bash_ast;
pub mod modes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleDecision {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyRule {
    pub pattern: String,
    pub decision: RuleDecision,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PolicyConfig {
    #[serde(default)]
    pub rules: Vec<PolicyRule>,
}

pub struct PolicyEngine {
    rules: Vec<(Regex, RuleDecision, Option<String>)>,
}

impl PolicyEngine {
    pub fn new(config: PolicyConfig) -> Result<Self, regex::Error> {
        let mut compiled = Vec::new();
        for r in config.rules {
            let re = Regex::new(&r.pattern)?;
            compiled.push((re, r.decision, r.reason));
        }
        Ok(Self { rules: compiled })
    }

    /// Evaluate input command or path against all rules.
    /// Invariant: Strictness-first — strictest decision (`deny > ask > allow`) wins across all matching rules (P3-T1).
    pub fn evaluate(&self, input: &str) -> (RuleDecision, Option<String>) {
        let mut strictest = RuleDecision::Allow;
        let mut matched_reason = None;

        for (re, decision, reason) in &self.rules {
            if re.is_match(input) && *decision > strictest {
                strictest = *decision;
                matched_reason = reason.clone();
            }
        }

        (strictest, matched_reason)
    }

    /// Convenience check for file paths.
    pub fn evaluate_path(&self, path: &Path) -> (RuleDecision, Option<String>) {
        self.evaluate(&path.to_string_lossy())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strictest_decision_wins_regardless_of_order() {
        let config = PolicyConfig {
            rules: vec![
                PolicyRule {
                    pattern: ".*".into(),
                    decision: RuleDecision::Allow,
                    reason: Some("allow all".into()),
                },
                PolicyRule {
                    pattern: "^cargo test".into(),
                    decision: RuleDecision::Ask,
                    reason: Some("ask cargo test".into()),
                },
                PolicyRule {
                    pattern: "rm -rf".into(),
                    decision: RuleDecision::Deny,
                    reason: Some("deny destructive rm".into()),
                },
            ],
        };

        let engine = PolicyEngine::new(config).unwrap();

        // Matches both 'allow all' and 'deny destructive rm' -> Deny wins
        let (decision, reason) = engine.evaluate("rm -rf target");
        assert_eq!(decision, RuleDecision::Deny);
        assert_eq!(reason, Some("deny destructive rm".into()));

        // Matches 'allow all' and 'ask cargo test' -> Ask wins
        let (decision, reason) = engine.evaluate("cargo test --all");
        assert_eq!(decision, RuleDecision::Ask);
        assert_eq!(reason, Some("ask cargo test".into()));

        // Matches only 'allow all' -> Allow wins
        let (decision, _) = engine.evaluate("git status");
        assert_eq!(decision, RuleDecision::Allow);
    }
}
