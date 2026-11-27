//! Search tools: glob and grep using ignore and regex.
use globset::Glob;
use ignore::WalkBuilder;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SearchError {
    #[error("Regex error: {0}")]
    Regex(#[from] regex::Error),
    #[error("Glob pattern error: {0}")]
    Glob(#[from] globset::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobInput {
    pub pattern: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobOutput {
    pub matches: Vec<String>,
}

pub fn execute_glob(root: &Path, input: GlobInput) -> Result<GlobOutput, SearchError> {
    let base_dir = match input.path {
        Some(p) => {
            if Path::new(&p).is_absolute() {
                PathBuf::from(p)
            } else {
                root.join(p)
            }
        }
        None => root.to_path_buf(),
    };

    let glob = Glob::new(&input.pattern)?.compile_matcher();
    let mut matches = Vec::new();

    let walker = WalkBuilder::new(&base_dir)
        .hidden(false)
        .git_ignore(true)
        .build();

    for entry in walker.flatten() {
        let p = entry.path();
        if glob.is_match(p) {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(p)
                .to_string_lossy()
                .to_string();
            matches.push(rel);
        }
    }

    matches.sort();
    Ok(GlobOutput { matches })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepInput {
    pub pattern: String,
    pub path: Option<String>,
    pub file_glob: Option<String>,
    pub max_matches: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepMatch {
    pub path: String,
    pub line_number: usize,
    pub line_content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepOutput {
    pub matches: Vec<GrepMatch>,
    pub total_matches: usize,
}

pub fn execute_grep(root: &Path, input: GrepInput) -> Result<GrepOutput, SearchError> {
    let base_dir = match input.path {
        Some(p) => {
            if Path::new(&p).is_absolute() {
                PathBuf::from(p)
            } else {
                root.join(p)
            }
        }
        None => root.to_path_buf(),
    };

    let re = Regex::new(&input.pattern)?;
    let file_matcher = if let Some(fg) = input.file_glob {
        Some(Glob::new(&fg)?.compile_matcher())
    } else {
        None
    };

    let max_matches = input.max_matches.unwrap_or(100);
    let mut matches = Vec::new();

    let walker = WalkBuilder::new(&base_dir)
        .hidden(false)
        .git_ignore(true)
        .build();

    for entry in walker.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }

        if let Some(ref matcher) = file_matcher
            && !matcher.is_match(p)
        {
            continue;
        }

        if let Ok(content) = fs::read_to_string(p) {
            for (idx, line) in content.lines().enumerate() {
                if re.is_match(line) {
                    let rel = p
                        .strip_prefix(root)
                        .unwrap_or(p)
                        .to_string_lossy()
                        .to_string();
                    matches.push(GrepMatch {
                        path: rel,
                        line_number: idx + 1,
                        line_content: line.to_string(),
                    });
                    if matches.len() >= max_matches {
                        break;
                    }
                }
            }
        }

        if matches.len() >= max_matches {
            break;
        }
    }

    let total = matches.len();
    Ok(GrepOutput {
        matches,
        total_matches: total,
    })
}
