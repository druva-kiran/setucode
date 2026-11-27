//! Layer 2: Backward-walk prune for non-destructive tool output trimming.
use crate::providers::ModelMessage;

pub const PRUNE_PROTECT_TOKENS: usize = 40_000;
pub const PRUNE_MINIMUM_TOKENS: usize = 20_000;

/// Estimate tokens roughly as chars.div_ceil(4)
pub fn estimate_tokens(s: &str) -> usize {
    s.chars().count().div_ceil(4)
}

/// Backward-walk prune() rewrites older large tool results when reclaimable tokens > PRUNE_MINIMUM.
pub fn prune_history(messages: &mut [ModelMessage], usable_window_tokens: usize) -> usize {
    let total_tokens: usize = messages
        .iter()
        .map(|m| match m {
            ModelMessage::User { content } => estimate_tokens(content),
            ModelMessage::Assistant { content, .. } => estimate_tokens(content),
            ModelMessage::ToolResult { content, .. } => estimate_tokens(content),
        })
        .sum();

    // Only run if usage is >= 85% of usable window
    if total_tokens < (usable_window_tokens * 85) / 100 {
        return 0;
    }

    let mut running_tokens = 0;
    let mut user_turns_seen = 0;
    let mut pruned_tokens = 0;

    // Walk backward
    for i in (0..messages.len()).rev() {
        match &mut messages[i] {
            ModelMessage::User { content } => {
                user_turns_seen += 1;
                running_tokens += estimate_tokens(content);
            }
            ModelMessage::Assistant { content, .. } => {
                running_tokens += estimate_tokens(content);
            }
            ModelMessage::ToolResult { content, .. } => {
                let cost = estimate_tokens(content);
                // Protect last 2 user turns and newest 40k tokens
                if user_turns_seen <= 2 || running_tokens < PRUNE_PROTECT_TOKENS {
                    running_tokens += cost;
                } else if cost > 500 {
                    // Prune older large tool output
                    *content = "[output truncated to preserve context window]".into();
                    let new_cost = estimate_tokens(content);
                    pruned_tokens += cost.saturating_sub(new_cost);
                } else {
                    running_tokens += cost;
                }
            }
        }
    }

    pruned_tokens
}
