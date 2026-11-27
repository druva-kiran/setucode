//! Layer 1: Spill-to-disk tool output truncation.
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct TruncatedOutput {
    pub display_text: String,
    pub spilled_path: Option<PathBuf>,
    pub original_bytes: usize,
    pub original_lines: usize,
    pub was_truncated: bool,
}

/// Truncate tool output if exceeding max_lines or max_bytes, spilling full output to disk.
pub fn truncate_tool_output(
    call_id: &str,
    output: &str,
    spill_dir: &Path,
    max_lines: usize,
    max_bytes: usize,
) -> TruncatedOutput {
    let bytes = output.as_bytes();
    let original_bytes = bytes.len();
    let lines: Vec<&str> = output.lines().collect();
    let original_lines = lines.len();

    if original_lines <= max_lines && original_bytes <= max_bytes {
        return TruncatedOutput {
            display_text: output.to_string(),
            spilled_path: None,
            original_bytes,
            original_lines,
            was_truncated: false,
        };
    }

    // Spill full output to disk
    let _ = fs::create_dir_all(spill_dir);
    let spill_path = spill_dir.join(format!("{}.txt", call_id));
    let _ = fs::write(&spill_path, bytes);

    // Keep head and tail in RAM
    let head_lines = (max_lines / 2).min(lines.len());
    let tail_lines = (max_lines / 2).min(lines.len().saturating_sub(head_lines));

    let head_slice = &lines[..head_lines];
    let tail_start = lines.len().saturating_sub(tail_lines);
    let tail_slice = &lines[tail_start..];

    let omitted_lines = lines.len().saturating_sub(head_lines + tail_lines);

    let mut display = head_slice.join("\n");
    display.push_str(&format!(
        "\n\n[... {} lines omitted; full output ({} bytes) spilled to {} ...]\n\n",
        omitted_lines,
        original_bytes,
        spill_path.display()
    ));
    display.push_str(&tail_slice.join("\n"));

    TruncatedOutput {
        display_text: display,
        spilled_path: Some(spill_path),
        original_bytes,
        original_lines,
        was_truncated: true,
    }
}
