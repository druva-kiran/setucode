//! V4A apply_patch parser and atomic applicator.
use crate::edit::{EditError, find_matching_spans};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum V4aError {
    #[error("Malformed patch header: {0}")]
    MalformedHeader(String),
    #[error("Target file error: {0}")]
    FileError(String),
    #[error("Hunk context not found in {file}: {context}")]
    HunkMismatch { file: PathBuf, context: String },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Edit error: {0}")]
    Edit(#[from] EditError),
}

#[derive(Debug, Clone, PartialEq)]
pub enum PatchAction {
    AddFile { path: PathBuf, content: String },
    DeleteFile { path: PathBuf },
    MoveFile { from: PathBuf, to: PathBuf },
    UpdateFile { path: PathBuf, hunks: Vec<Hunk> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hunk {
    pub context_header: Option<String>,
    pub old_lines: Vec<String>,
    pub new_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct V4aPatch {
    pub actions: Vec<PatchAction>,
}

pub struct V4aParser;

impl V4aParser {
    pub fn parse(input: &str) -> Result<V4aPatch, V4aError> {
        let lines: Vec<&str> = input.lines().collect();
        let mut idx = 0;

        // Skip to *** Begin Patch
        while idx < lines.len() && !lines[idx].trim().starts_with("*** Begin Patch") {
            idx += 1;
        }

        if idx >= lines.len() {
            return Err(V4aError::MalformedHeader(
                "Missing '*** Begin Patch'".into(),
            ));
        }
        idx += 1;

        let mut actions = Vec::new();

        while idx < lines.len() {
            let line = lines[idx].trim();
            if line.starts_with("*** End Patch") {
                break;
            }

            if line.starts_with("*** Add File:") {
                let path_str = line.trim_start_matches("*** Add File:").trim();
                let path = PathBuf::from(path_str);
                idx += 1;
                let mut content_lines = Vec::new();
                while idx < lines.len() && !lines[idx].trim().starts_with("*** End of File") {
                    let l = lines[idx];
                    let line_content = if let Some(stripped) = l.strip_prefix('+') {
                        stripped
                    } else {
                        l
                    };
                    content_lines.push(line_content);
                    idx += 1;
                }
                if idx < lines.len() {
                    idx += 1; // skip *** End of File
                }
                actions.push(PatchAction::AddFile {
                    path,
                    content: content_lines.join("\n"),
                });
            } else if line.starts_with("*** Delete File:") {
                let path_str = line.trim_start_matches("*** Delete File:").trim();
                actions.push(PatchAction::DeleteFile {
                    path: PathBuf::from(path_str),
                });
                idx += 1;
            } else if line.starts_with("*** Update File:") {
                let path_str = line.trim_start_matches("*** Update File:").trim();
                let path = PathBuf::from(path_str);
                idx += 1;

                let mut hunks = Vec::new();
                let mut current_hunk: Option<Hunk> = None;

                while idx < lines.len() {
                    let cur = lines[idx];
                    let trimmed = cur.trim();
                    if trimmed.starts_with("*** End of File") || trimmed.starts_with("***") {
                        break;
                    }

                    if trimmed.starts_with("@@") {
                        if let Some(h) = current_hunk.take() {
                            hunks.push(h);
                        }
                        current_hunk = Some(Hunk {
                            context_header: Some(trimmed.to_string()),
                            old_lines: Vec::new(),
                            new_lines: Vec::new(),
                        });
                        idx += 1;
                        continue;
                    }

                    if let Some(ref mut h) = current_hunk {
                        if let Some(stripped) = cur.strip_prefix('-') {
                            h.old_lines.push(stripped.to_string());
                        } else if let Some(stripped) = cur.strip_prefix('+') {
                            h.new_lines.push(stripped.to_string());
                        } else if let Some(stripped) = cur.strip_prefix(' ') {
                            h.old_lines.push(stripped.to_string());
                            h.new_lines.push(stripped.to_string());
                        } else {
                            h.old_lines.push(cur.to_string());
                            h.new_lines.push(cur.to_string());
                        }
                    } else {
                        // Start implicit hunk if none
                        current_hunk = Some(Hunk {
                            context_header: None,
                            old_lines: Vec::new(),
                            new_lines: Vec::new(),
                        });
                        continue;
                    }
                    idx += 1;
                }

                if let Some(h) = current_hunk.take() {
                    hunks.push(h);
                }

                if idx < lines.len() && lines[idx].trim().starts_with("*** End of File") {
                    idx += 1;
                }

                actions.push(PatchAction::UpdateFile { path, hunks });
            } else {
                idx += 1;
            }
        }

        Ok(V4aPatch { actions })
    }

    /// Apply patch atomically: pre-validates all hunks, writes if all valid.
    pub fn apply(root: &Path, patch: &V4aPatch) -> Result<(), V4aError> {
        // Step 1: Pre-validation phase
        let mut updates_to_apply = Vec::new();

        for action in &patch.actions {
            match action {
                PatchAction::AddFile { path, content } => {
                    let full = root.join(path);
                    updates_to_apply.push((full, None, Some(content.clone())));
                }
                PatchAction::DeleteFile { path } => {
                    let full = root.join(path);
                    if !full.exists() {
                        return Err(V4aError::FileError(format!(
                            "File to delete does not exist: {}",
                            full.display()
                        )));
                    }
                    updates_to_apply.push((full, None, None));
                }
                PatchAction::MoveFile { from, to } => {
                    let full_from = root.join(from);
                    let full_to = root.join(to);
                    if !full_from.exists() {
                        return Err(V4aError::FileError(format!(
                            "Source file does not exist: {}",
                            full_from.display()
                        )));
                    }
                    let content = fs::read_to_string(&full_from)?;
                    updates_to_apply.push((full_from, None, None)); // delete old
                    updates_to_apply.push((full_to, None, Some(content))); // add new
                }
                PatchAction::UpdateFile { path, hunks } => {
                    let full = root.join(path);
                    let content = fs::read_to_string(&full)?;
                    let mut updated = content.clone();

                    for hunk in hunks {
                        let old_text = hunk.old_lines.join("\n");
                        let new_text = hunk.new_lines.join("\n");
                        let spans = find_matching_spans(&updated, &old_text)?;
                        if spans.is_empty() {
                            return Err(V4aError::HunkMismatch {
                                file: full.clone(),
                                context: old_text,
                            });
                        }
                        // Apply first match
                        let span = spans[0];
                        updated.replace_range(span.start..span.end, &new_text);
                    }
                    updates_to_apply.push((full, Some(content), Some(updated)));
                }
            }
        }

        // Step 2: Atomic commit phase
        for (target, _, maybe_content) in updates_to_apply {
            if let Some(content) = maybe_content {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(target, content)?;
            } else {
                if target.exists() {
                    fs::remove_file(target)?;
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_v4a_parse_and_apply() {
        let dir = tempdir().unwrap();
        let target_file = dir.path().join("hello.txt");
        fs::write(&target_file, "line1\nold_line2\nline3\n").unwrap();

        let patch_text = r#"
*** Begin Patch
*** Update File: hello.txt
@@ @@
 line1
-old_line2
+new_line2
 line3
*** End of File
*** End Patch
"#;

        let patch = V4aParser::parse(patch_text).unwrap();
        assert_eq!(patch.actions.len(), 1);

        V4aParser::apply(dir.path(), &patch).unwrap();
        let updated = fs::read_to_string(&target_file).unwrap();
        assert_eq!(updated, "line1\nnew_line2\nline3\n");
    }
}
