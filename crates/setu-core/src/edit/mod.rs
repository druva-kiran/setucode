//! Two-Phase TOCTOU Safe File Edit Engine.
pub mod state;
pub mod v4a;

use crate::edit::state::{FileMetadataRecord, ReadStateManager};
use dashmap::DashMap;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Mutex as TokioMutex;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Error)]
pub enum EditError {
    #[error("File has not been read in this session: {0}")]
    NotRead(PathBuf),
    #[error("File was only partially read; full read required before editing: {0}")]
    PartiallyRead(PathBuf),
    #[error("File changed on disk since read (stale mtime or sha256): {0}")]
    Stale(PathBuf),
    #[error("Target string not found in file: {0}")]
    NotFound(String),
    #[error(
        "Target string found {count} times (ambiguous); provide more context or set replace_all=true"
    )]
    Ambiguous { count: usize },
    #[error("Replacement contains invalid unicode replacement character (U+FFFD)")]
    InvalidUnicode,
    #[error("Overlapping edit spans detected")]
    OverlappingSpans,
    #[error("I/O error editing file: {0}")]
    Io(#[from] std::io::Error),
}

/// Span representing byte offsets in the original file content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchedSpan {
    pub start: usize,
    pub end: usize,
    pub level: MatchLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchLevel {
    Exact,
    TrimEnd,
    IndentationNormalized,
    UnicodeNormalized,
    BlockAnchor,
}

pub struct EditEngine {
    read_state: ReadStateManager,
    file_locks: DashMap<PathBuf, Arc<TokioMutex<()>>>,
}

impl EditEngine {
    pub fn new(read_state: ReadStateManager) -> Self {
        Self {
            read_state,
            file_locks: DashMap::new(),
        }
    }

    pub fn read_state(&self) -> &ReadStateManager {
        &self.read_state
    }

    fn get_file_lock(&self, canonical: &Path) -> Arc<TokioMutex<()>> {
        self.file_locks
            .entry(canonical.to_path_buf())
            .or_insert_with(|| Arc::new(TokioMutex::new(())))
            .clone()
    }

    /// Phase 1: Pre-approval validation (checks ReadState, mtime/sha256, and finds matched spans).
    pub fn validate_and_plan(
        &self,
        path: &Path,
        old_str: &str,
        new_str: &str,
        replace_all: bool,
    ) -> Result<(FileMetadataRecord, String, Vec<MatchedSpan>), EditError> {
        let canonical = dunce_canonicalize(path)?;

        let record = self
            .read_state
            .get(&canonical)
            .ok_or_else(|| EditError::NotRead(canonical.clone()))?;

        if !record.is_full_read {
            return Err(EditError::PartiallyRead(canonical));
        }

        let current_bytes = fs::read(&canonical)?;
        let mut hasher = Sha256::new();
        hasher.update(&current_bytes);
        let current_sha: [u8; 32] = hasher.finalize().into();

        if current_sha != record.sha256 {
            return Err(EditError::Stale(canonical));
        }

        if new_str.contains('\u{FFFD}') {
            return Err(EditError::InvalidUnicode);
        }

        let content = String::from_utf8(current_bytes)
            .map_err(|e| EditError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;

        let spans = find_matching_spans(&content, old_str)?;

        if spans.is_empty() {
            return Err(EditError::NotFound(old_str.to_string()));
        }

        if spans.len() > 1 && !replace_all {
            return Err(EditError::Ambiguous { count: spans.len() });
        }

        Ok((record, content, spans))
    }

    /// Phase 2: Synchronous re-verification and atomic disk commit inside per-file lock.
    pub async fn apply_edit(
        &self,
        path: &Path,
        old_str: &str,
        new_str: &str,
        replace_all: bool,
    ) -> Result<(String, usize), EditError> {
        let canonical = dunce_canonicalize(path)?;
        let lock = self.get_file_lock(&canonical);
        let _guard = lock.lock().await;

        // Phase 1 validation
        let (record, _, _) = self.validate_and_plan(&canonical, old_str, new_str, replace_all)?;

        // Phase 2: Re-read disk bytes immediately before write to prevent TOCTOU race
        let disk_bytes = fs::read(&canonical)?;
        let mut hasher = Sha256::new();
        hasher.update(&disk_bytes);
        let disk_sha: [u8; 32] = hasher.finalize().into();

        if disk_sha != record.sha256 {
            return Err(EditError::Stale(canonical));
        }

        let current_content = String::from_utf8(disk_bytes)
            .map_err(|e| EditError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;

        let spans = find_matching_spans(&current_content, old_str)?;
        if spans.is_empty() {
            return Err(EditError::NotFound(old_str.to_string()));
        }
        if spans.len() > 1 && !replace_all {
            return Err(EditError::Ambiguous { count: spans.len() });
        }

        // Apply back-to-front
        let mut modified = current_content.clone();
        let mut sorted_spans = spans.clone();
        sorted_spans.sort_by_key(|s| s.start);

        // Check non-overlapping
        for i in 0..sorted_spans.len().saturating_sub(1) {
            if sorted_spans[i].end > sorted_spans[i + 1].start {
                return Err(EditError::OverlappingSpans);
            }
        }

        for span in sorted_spans.iter().rev() {
            let replacement = adjust_replacement(&current_content, span, new_str);
            modified.replace_range(span.start..span.end, &replacement);
        }

        // Atomic write to sibling temp file, then rename
        let parent = canonical.parent().unwrap_or_else(|| Path::new("."));
        let temp_file_path = parent.join(format!(".tmp_edit_{}", uuid::Uuid::now_v7()));

        {
            let mut tmp = File::create(&temp_file_path)?;
            tmp.write_all(modified.as_bytes())?;
            tmp.sync_all()?;
        }

        fs::rename(&temp_file_path, &canonical)?;

        // Refresh ReadState
        self.read_state
            .update_after_write(&canonical, modified.as_bytes())
            .map_err(|e| std::io::Error::other(e.to_string()))?;

        let count = spans.len();
        Ok((modified, count))
    }
}

/// 5-Level Bounded Matching Cascade:
/// 1. Exact substring match.
/// 2. Per-line trailing-whitespace (`trim_end`) match.
/// 3. Line-trimmed / common-indentation normalized match.
/// 4. Unicode typography normalized match.
/// 5. Block-anchor match (first + last line trimmed equal, middle Levenshtein >= 0.90).
pub fn find_matching_spans(content: &str, pattern: &str) -> Result<Vec<MatchedSpan>, EditError> {
    if pattern.is_empty() {
        return Ok(Vec::new());
    }

    // Level 1: Exact substring
    let exact_matches: Vec<MatchedSpan> = content
        .match_indices(pattern)
        .map(|(start, _)| MatchedSpan {
            start,
            end: start + pattern.len(),
            level: MatchLevel::Exact,
        })
        .collect();

    if !exact_matches.is_empty() {
        return Ok(exact_matches);
    }

    // Level 2: Per-line trailing-whitespace (trim_end) match
    if let Some(spans) = match_trim_end(content, pattern)
        && !spans.is_empty()
    {
        return Ok(spans);
    }

    // Level 3: Common-indentation normalized match
    if let Some(spans) = match_indentation_normalized(content, pattern)
        && !spans.is_empty()
    {
        return Ok(spans);
    }

    // Level 4: Unicode typography normalized match
    if let Some(spans) = match_unicode_typography(content, pattern)
        && !spans.is_empty()
    {
        return Ok(spans);
    }

    // Level 5: Block-anchor match (first + last line, middle Levenshtein >= 0.90)
    if let Some(spans) = match_block_anchor(content, pattern)
        && !spans.is_empty()
    {
        return Ok(spans);
    }

    Ok(Vec::new())
}

fn match_trim_end(content: &str, pattern: &str) -> Option<Vec<MatchedSpan>> {
    let pattern_lines: Vec<&str> = pattern.lines().map(|l| l.trim_end()).collect();
    if pattern_lines.is_empty() {
        return None;
    }

    let mut spans = Vec::new();
    let content_lines: Vec<(usize, usize, &str)> = line_spans(content);

    if content_lines.len() < pattern_lines.len() {
        return None;
    }

    for i in 0..=content_lines.len() - pattern_lines.len() {
        let mut matched = true;
        for (j, p_line) in pattern_lines.iter().enumerate() {
            if content_lines[i + j].2.trim_end() != *p_line {
                matched = false;
                break;
            }
        }
        if matched {
            let start = content_lines[i].0;
            let end = content_lines[i + pattern_lines.len() - 1].1;
            spans.push(MatchedSpan {
                start,
                end,
                level: MatchLevel::TrimEnd,
            });
        }
    }

    if spans.is_empty() { None } else { Some(spans) }
}

fn match_indentation_normalized(content: &str, pattern: &str) -> Option<Vec<MatchedSpan>> {
    let pattern_lines: Vec<&str> = pattern.lines().collect();
    if pattern_lines.is_empty() {
        return None;
    }

    let pattern_trimmed: Vec<&str> = pattern_lines.iter().map(|l| l.trim()).collect();
    let content_lines = line_spans(content);
    if content_lines.len() < pattern_lines.len() {
        return None;
    }

    let mut spans = Vec::new();
    for i in 0..=content_lines.len() - pattern_lines.len() {
        let mut matched = true;
        for (j, p_trim) in pattern_trimmed.iter().enumerate() {
            if content_lines[i + j].2.trim() != *p_trim {
                matched = false;
                break;
            }
        }
        if matched {
            let start = content_lines[i].0;
            let end = content_lines[i + pattern_lines.len() - 1].1;
            spans.push(MatchedSpan {
                start,
                end,
                level: MatchLevel::IndentationNormalized,
            });
        }
    }

    if spans.is_empty() { None } else { Some(spans) }
}

fn normalize_typography(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '‘' | '’' => '\'',
            '“' | '”' => '"',
            '–' | '—' => '-',
            '…' => '.',
            '\u{00A0}' => ' ',
            other => other,
        })
        .nfc()
        .collect()
}

fn match_unicode_typography(content: &str, pattern: &str) -> Option<Vec<MatchedSpan>> {
    let norm_content = normalize_typography(content);
    let norm_pattern = normalize_typography(pattern);

    let norm_matches: Vec<(usize, &str)> = norm_content.match_indices(&norm_pattern).collect();
    if norm_matches.is_empty() {
        return None;
    }

    let mut spans = Vec::new();
    for (start_char_idx, _) in norm_matches {
        // Map back to byte indices in original content
        let orig_chars: Vec<(usize, char)> = content.char_indices().collect();
        if start_char_idx < orig_chars.len() {
            let start_byte = orig_chars[start_char_idx].0;
            let end_char_idx =
                (start_char_idx + norm_pattern.chars().count()).min(orig_chars.len());
            let end_byte = if end_char_idx < orig_chars.len() {
                orig_chars[end_char_idx].0
            } else {
                content.len()
            };

            spans.push(MatchedSpan {
                start: start_byte,
                end: end_byte,
                level: MatchLevel::UnicodeNormalized,
            });
        }
    }

    if spans.is_empty() { None } else { Some(spans) }
}

fn match_block_anchor(content: &str, pattern: &str) -> Option<Vec<MatchedSpan>> {
    let p_lines: Vec<&str> = pattern.lines().collect();
    // Block anchor requires >= 3 lines
    if p_lines.len() < 3 {
        return None;
    }

    let first_p = p_lines.first().unwrap().trim();
    let last_p = p_lines.last().unwrap().trim();
    let middle_p = p_lines[1..p_lines.len() - 1].join("\n");

    let c_lines = line_spans(content);
    if c_lines.len() < p_lines.len() {
        return None;
    }

    let mut spans = Vec::new();
    let k = p_lines.len();

    for i in 0..=c_lines.len() - k {
        let first_c = c_lines[i].2.trim();
        let last_c = c_lines[i + k - 1].2.trim();

        if first_c == first_p && last_c == last_p {
            let middle_c: String = c_lines[i + 1..i + k - 1]
                .iter()
                .map(|(_, _, l)| l.trim_end_matches(['\r', '\n']))
                .collect::<Vec<&str>>()
                .join("\n");

            let similarity = strsim::normalized_levenshtein(&middle_c, &middle_p);
            // Strictly require normalized Levenshtein similarity >= 0.90
            if similarity >= 0.90 {
                let start = c_lines[i].0;
                let end = c_lines[i + k - 1].1;
                spans.push(MatchedSpan {
                    start,
                    end,
                    level: MatchLevel::BlockAnchor,
                });
            }
        }
    }

    if spans.is_empty() { None } else { Some(spans) }
}

fn adjust_replacement(content: &str, span: &MatchedSpan, new_str: &str) -> String {
    if span.level != MatchLevel::IndentationNormalized {
        return new_str.to_string();
    }

    // Extract target indentation of the first matched line
    let orig_span = &content[span.start..span.end];
    let first_line = orig_span.lines().next().unwrap_or("");
    let indent_len = first_line.len() - first_line.trim_start().len();
    let indent = &first_line[..indent_len];

    let new_lines: Vec<&str> = new_str.lines().collect();
    if new_lines.is_empty() {
        return String::new();
    }

    // Determine replacement common indentation
    let first_new_indent_len = new_lines[0].len() - new_lines[0].trim_start().len();

    let mut adjusted = Vec::new();
    for line in new_lines {
        let cur_indent_len = (line.len() - line.trim_start().len()).min(first_new_indent_len);
        let trimmed_line = &line[cur_indent_len..];
        adjusted.push(format!("{}{}", indent, trimmed_line));
    }

    adjusted.join("\n")
}

fn line_spans(content: &str) -> Vec<(usize, usize, &str)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for line in content.split_inclusive('\n') {
        let end = start + line.len();
        lines.push((start, end, line));
        start = end;
    }
    if start < content.len() {
        lines.push((start, content.len(), &content[start..]));
    }
    lines
}

fn dunce_canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    if path.exists() {
        std::fs::canonicalize(path)
    } else {
        Ok(path.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_5_level_exact_match() {
        let content = "fn main() {\n    println!(\"hello\");\n}\n";
        let spans = find_matching_spans(content, "println!(\"hello\");").unwrap();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].level, MatchLevel::Exact);
    }

    #[test]
    fn test_5_level_trim_end_match() {
        let content = "let x = 1;   \nlet y = 2;\n";
        let spans = find_matching_spans(content, "let x = 1;\nlet y = 2;").unwrap();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].level, MatchLevel::TrimEnd);
    }

    #[test]
    fn test_5_level_indentation_match() {
        let content = "        let a = 1;\n        let b = 2;\n";
        let spans = find_matching_spans(content, "    let a = 1;\n    let b = 2;\n").unwrap();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].level, MatchLevel::IndentationNormalized);
    }

    #[test]
    fn test_5_level_unicode_typography_match() {
        let content = "println!(“hello world”);\n";
        let spans = find_matching_spans(content, "println!(\"hello world\");").unwrap();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].level, MatchLevel::UnicodeNormalized);
    }

    #[test]
    fn test_5_level_block_anchor_similarity_threshold() {
        let content = "def compute():\n    val = calculate_important_subsystem_metric_one() + calculate_important_subsystem_metric_two();\n    return True\n";

        // Minor change: 1 char typo ("twx" vs "two"), similarity ~0.989 >= 0.90 -> Accepted
        let pattern_pass = "def compute():\n    val = calculate_important_subsystem_metric_one() + calculate_important_subsystem_metric_twx();\n    return True";
        let spans_pass = find_matching_spans(content, pattern_pass).unwrap();
        assert_eq!(spans_pass.len(), 1);
        assert_eq!(spans_pass[0].level, MatchLevel::BlockAnchor);

        // Major change: similarity < 0.90 -> Rejected
        let pattern_fail =
            "def compute():\n    val = calculate_something_else_entirely();\n    return True";
        let spans_fail = find_matching_spans(content, pattern_fail).unwrap();
        assert!(spans_fail.is_empty());
    }

    #[tokio::test]
    async fn test_two_phase_toctou_prevention() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("code.rs");
        let initial_text = "pub fn value() -> i32 { 10 }\n";
        std::fs::write(&file_path, initial_text).unwrap();

        let state = ReadStateManager::new(100);
        state
            .record_read(file_path.clone(), initial_text.as_bytes(), true)
            .unwrap();

        let engine = EditEngine::new(state);

        // Modify file on disk out of band
        std::fs::write(&file_path, "pub fn value() -> i32 { 999 }\n").unwrap();

        // Attempt edit; should fail with Stale
        let res = engine
            .apply_edit(
                &file_path,
                "pub fn value() -> i32 { 10 }",
                "pub fn value() -> i32 { 42 }",
                false,
            )
            .await;

        assert!(matches!(res, Err(EditError::Stale(_))));
    }
}
