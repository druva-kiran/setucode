//! Mutation tools: edit_file, write_file, move_file, and v4a_patch.
use crate::edit::v4a::{V4aError, V4aParser};
use crate::edit::{EditEngine, EditError};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ToolEditError {
    #[error("Edit failed: {0}")]
    Edit(#[from] EditError),
    #[error("V4A patch failed: {0}")]
    V4a(#[from] V4aError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditFileInput {
    pub path: String,
    pub old_str: String,
    pub new_str: String,
    pub replace_all: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditFileOutput {
    pub path: String,
    pub replacements: usize,
    pub success: bool,
}

pub async fn execute_edit_file(
    root: &Path,
    input: EditFileInput,
    engine: &EditEngine,
) -> Result<EditFileOutput, ToolEditError> {
    let full_path = if Path::new(&input.path).is_absolute() {
        PathBuf::from(&input.path)
    } else {
        root.join(&input.path)
    };

    let replace_all = input.replace_all.unwrap_or(false);
    let (_modified, count) = engine
        .apply_edit(&full_path, &input.old_str, &input.new_str, replace_all)
        .await?;

    Ok(EditFileOutput {
        path: input.path,
        replacements: count,
        success: true,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteFileInput {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteFileOutput {
    pub path: String,
    pub bytes_written: usize,
    pub success: bool,
}

pub fn execute_write_file(
    root: &Path,
    input: WriteFileInput,
    engine: &EditEngine,
) -> Result<WriteFileOutput, ToolEditError> {
    let full_path = if Path::new(&input.path).is_absolute() {
        PathBuf::from(&input.path)
    } else {
        root.join(&input.path)
    };

    if let Some(parent) = full_path.parent() {
        fs::create_dir_all(parent)?;
    }

    fs::write(&full_path, input.content.as_bytes())?;

    // Refresh ReadState to full read
    engine
        .read_state()
        .update_after_write(&full_path, input.content.as_bytes())
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    Ok(WriteFileOutput {
        path: input.path,
        bytes_written: input.content.len(),
        success: true,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveFileInput {
    pub source: String,
    pub destination: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveFileOutput {
    pub from: String,
    pub to: String,
    pub success: bool,
}

pub fn execute_move_file(
    root: &Path,
    input: MoveFileInput,
) -> Result<MoveFileOutput, std::io::Error> {
    let from_path = if Path::new(&input.source).is_absolute() {
        PathBuf::from(&input.source)
    } else {
        root.join(&input.source)
    };

    let to_path = if Path::new(&input.destination).is_absolute() {
        PathBuf::from(&input.destination)
    } else {
        root.join(&input.destination)
    };

    if let Some(parent) = to_path.parent() {
        fs::create_dir_all(parent)?;
    }

    fs::rename(from_path, to_path)?;

    Ok(MoveFileOutput {
        from: input.source,
        to: input.destination,
        success: true,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyPatchInput {
    pub patch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyPatchOutput {
    pub actions_applied: usize,
    pub success: bool,
}

pub fn execute_apply_patch(
    root: &Path,
    input: ApplyPatchInput,
) -> Result<ApplyPatchOutput, ToolEditError> {
    let patch = V4aParser::parse(&input.patch)?;
    let actions_count = patch.actions.len();
    V4aParser::apply(root, &patch)?;

    Ok(ApplyPatchOutput {
        actions_applied: actions_count,
        success: true,
    })
}
