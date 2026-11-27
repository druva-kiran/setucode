//! Read tools: read_file and list_directory with ReadState integration.
use crate::edit::state::{ReadError, ReadStateManager};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ToolReadError {
    #[error("File not found: {0}")]
    NotFound(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Read error: {0}")]
    ReadState(#[from] ReadError),
    #[error(
        "File exceeds maximum allowed size ({size} bytes > {max} bytes); pass allow_large=true to override"
    )]
    FileTooLarge { size: usize, max: usize },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadFileInput {
    pub path: String,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
    pub allow_large: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadFileOutput {
    pub content: String,
    pub total_lines: usize,
    pub total_bytes: usize,
    pub is_full_read: bool,
    pub line_offset: usize,
}

pub fn execute_read_file(
    root: &Path,
    input: ReadFileInput,
    read_state: &ReadStateManager,
    max_lines: usize,
    max_bytes: usize,
) -> Result<ReadFileOutput, ToolReadError> {
    let full_path = if Path::new(&input.path).is_absolute() {
        PathBuf::from(&input.path)
    } else {
        root.join(&input.path)
    };

    if !full_path.exists() {
        return Err(ToolReadError::NotFound(input.path));
    }

    let bytes = fs::read(&full_path)?;
    let total_bytes = bytes.len();

    let allow_large = input.allow_large.unwrap_or(false);
    if total_bytes > max_bytes && !allow_large && input.limit.is_none() {
        return Err(ToolReadError::FileTooLarge {
            size: total_bytes,
            max: max_bytes,
        });
    }

    let text = String::from_utf8_lossy(&bytes).to_string();
    let all_lines: Vec<&str> = text.lines().collect();
    let total_lines = all_lines.len();

    let offset = input.offset.unwrap_or(1).max(1) - 1; // 1-indexed to 0-indexed
    let limit = input.limit.unwrap_or(max_lines);

    let is_full_read = offset == 0 && limit >= total_lines && total_bytes <= max_bytes;

    let selected_lines = if offset < total_lines {
        let end = (offset + limit).min(total_lines);
        &all_lines[offset..end]
    } else {
        &[]
    };

    // Format with line numbers: "LINE_NUM|CONTENT"
    let mut formatted = String::new();
    for (i, line) in selected_lines.iter().enumerate() {
        let line_num = offset + i + 1;
        formatted.push_str(&format!("{:>5}| {}\n", line_num, line));
    }

    // Register with ReadState
    read_state.record_read(full_path, &bytes, is_full_read)?;

    Ok(ReadFileOutput {
        content: formatted,
        total_lines,
        total_bytes,
        is_full_read,
        line_offset: offset + 1,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListDirectoryInput {
    pub path: Option<String>,
    pub max_depth: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListDirectoryOutput {
    pub entries: Vec<DirectoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectoryEntry {
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

pub fn execute_list_directory(
    root: &Path,
    input: ListDirectoryInput,
) -> Result<ListDirectoryOutput, std::io::Error> {
    let target = match input.path {
        Some(p) => {
            if Path::new(&p).is_absolute() {
                PathBuf::from(p)
            } else {
                root.join(p)
            }
        }
        None => root.to_path_buf(),
    };

    let mut entries = Vec::new();
    if target.exists() && target.is_dir() {
        for entry in fs::read_dir(target)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            entries.push(DirectoryEntry {
                name: entry.file_name().to_string_lossy().to_string(),
                is_dir: meta.is_dir(),
                size_bytes: meta.len(),
            });
        }
    }

    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(ListDirectoryOutput { entries })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_read_file_pagination_and_read_state() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("test.txt");
        let content = "line 1\nline 2\nline 3\nline 4\nline 5\n";
        fs::write(&file_path, content).unwrap();

        let state = ReadStateManager::new(10);
        let out = execute_read_file(
            dir.path(),
            ReadFileInput {
                path: "test.txt".into(),
                offset: Some(2),
                limit: Some(2),
                allow_large: None,
            },
            &state,
            100,
            1000,
        )
        .unwrap();

        assert_eq!(out.total_lines, 5);
        assert!(!out.is_full_read);
        assert!(out.content.contains("    2| line 2"));
        assert!(out.content.contains("    3| line 3"));

        // Now full read
        let full_out = execute_read_file(
            dir.path(),
            ReadFileInput {
                path: "test.txt".into(),
                offset: Some(1),
                limit: Some(10),
                allow_large: None,
            },
            &state,
            100,
            1000,
        )
        .unwrap();

        assert!(full_out.is_full_read);
    }
}
