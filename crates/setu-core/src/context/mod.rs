//! Context management: static-first prompt assembly, truncation, pruning, and compaction.
pub mod compact;
pub mod prompt;
pub mod prune;
pub mod truncate;

pub use compact::Compactor;
pub use prompt::{EnvironmentContext, PrefixHashes, PrefixSection, PromptAssembler};
pub use prune::prune_history;
pub use truncate::truncate_tool_output;
