//! Main-screen ratatui renderer and DEC 2026 synchronized output (P2-T9).
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use std::io::{self, Write};
use unicode_width::UnicodeWidthStr;

/// RAII Guard ensuring DEC Mode 2026 Synchronized Output (`\x1b[?2026l`) is ALWAYS closed on drop,
/// even in the event of an unexpected panic (P2-T9 Invariant 2).
pub struct Dec2026SyncGuard<W: Write> {
    writer: Option<W>,
}

impl<W: Write> Dec2026SyncGuard<W> {
    pub fn begin(mut writer: W) -> io::Result<Self> {
        writer.write_all(b"\x1b[?2026h")?;
        writer.flush()?;
        Ok(Self {
            writer: Some(writer),
        })
    }

    pub fn end(mut self) -> io::Result<()> {
        if let Some(mut w) = self.writer.take() {
            w.write_all(b"\x1b[?2026l")?;
            w.flush()?;
        }
        Ok(())
    }
}

impl<W: Write> Drop for Dec2026SyncGuard<W> {
    fn drop(&mut self) {
        if let Some(mut w) = self.writer.take() {
            let _ = w.write_all(b"\x1b[?2026l");
            let _ = w.flush();
        }
    }
}

/// Truncate a status line strictly to terminal display width minus 1 using unicode-width,
/// preventing terminal line wrapping from triggering scroll storms (P2-T9 Invariant 3).
pub fn format_safe_status_line(text: &str, max_cols: usize) -> String {
    let limit = max_cols.saturating_sub(1);
    let mut current_width = 0;
    let mut result = String::new();

    for ch in text.chars() {
        let ch_str = ch.to_string();
        let w = UnicodeWidthStr::width(ch_str.as_str());
        if current_width + w > limit {
            break;
        }
        result.push(ch);
        current_width += w;
    }

    result
}

pub struct TuiRenderer;

impl TuiRenderer {
    pub fn render_frame(
        frame: &mut Frame,
        status_text: &str,
        transcript_lines: &[String],
        composer_text: &str,
        permission_mode: &str,
    ) {
        let area = frame.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Min(5),    // Transcript scroll region
                Constraint::Length(3), // Composer input
                Constraint::Length(1), // Safe status bar
            ])
            .split(area);

        // 1. Transcript
        let visible_items: Vec<Line> = transcript_lines
            .iter()
            .rev()
            .take(chunks[0].height.saturating_sub(2) as usize)
            .rev()
            .map(|s| Line::from(s.as_str()))
            .collect();

        let transcript_widget = Paragraph::new(visible_items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" SetuCode Session "),
        );
        frame.render_widget(transcript_widget, chunks[0]);

        // 2. Composer
        let composer_widget = Paragraph::new(composer_text).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Input (Enter: submit, Shift+Tab: mode) "),
        );
        frame.render_widget(composer_widget, chunks[1]);

        // 3. Status Bar (strictly truncated to cols - 1)
        let full_status = format!(" Mode: [{}] | {}", permission_mode, status_text);
        let safe_status = format_safe_status_line(&full_status, chunks[2].width as usize);

        let status_widget = Paragraph::new(Span::styled(
            safe_status,
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));
        frame.render_widget(status_widget, chunks[2]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dec2026_sync_guard_emits_sequences_and_handles_drop() {
        let mut buffer = Vec::new();
        {
            let _guard = Dec2026SyncGuard::begin(&mut buffer).unwrap();
        }
        assert_eq!(buffer, b"\x1b[?2026h\x1b[?2026l");
    }

    #[test]
    fn test_format_safe_status_line_truncation() {
        let long_status = "Mode: [manual] | Very long status text that exceeds the terminal display width by a large margin";
        let truncated = format_safe_status_line(long_status, 20);
        assert!(UnicodeWidthStr::width(truncated.as_str()) <= 19);
        assert!(truncated.starts_with("Mode: [manual]"));
    }
}
