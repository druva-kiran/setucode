//! ReadState tracking for TOCTOU-safe edits.
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ReadError {
    #[error("File not found: {0}")]
    NotFound(PathBuf),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Binary file rejected: {0}")]
    BinaryRejected(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
}

#[derive(Debug, Clone)]
pub struct FileMetadataRecord {
    pub mtime_ms_floor: u64,
    pub sha256: [u8; 32],
    pub is_full_read: bool,
    pub line_ending: LineEnding,
    pub has_utf8_bom: bool,
}

/// LRU-bounded ReadState tracker (cap 4,096 paths).
#[derive(Clone)]
pub struct ReadStateManager {
    inner: Arc<Mutex<InnerState>>,
}

struct InnerState {
    records: HashMap<PathBuf, FileMetadataRecord>,
    lru_order: Vec<PathBuf>,
    cap: usize,
}

impl ReadStateManager {
    pub fn new(cap: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(InnerState {
                records: HashMap::new(),
                lru_order: Vec::new(),
                cap,
            })),
        }
    }

    pub fn record_read(
        &self,
        path: PathBuf,
        content_bytes: &[u8],
        is_full_read: bool,
    ) -> Result<FileMetadataRecord, ReadError> {
        let canonical = dunce_canonicalize(&path).unwrap_or(path);

        // Detect binary (null byte in first 8KB)
        let check_len = content_bytes.len().min(8192);
        if content_bytes[..check_len].contains(&0) {
            return Err(ReadError::BinaryRejected(canonical));
        }

        let has_utf8_bom = content_bytes.starts_with(b"\xEF\xBB\xBF");
        let line_ending = if content_bytes.windows(2).any(|w| w == b"\r\n") {
            LineEnding::Crlf
        } else {
            LineEnding::Lf
        };

        let mut hasher = Sha256::new();
        hasher.update(content_bytes);
        let sha256: [u8; 32] = hasher.finalize().into();

        let mtime_ms_floor = fs::metadata(&canonical)
            .and_then(|m| m.modified())
            .map(|t| {
                t.duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64
            })
            .unwrap_or(0);

        let record = FileMetadataRecord {
            mtime_ms_floor,
            sha256,
            is_full_read,
            line_ending,
            has_utf8_bom,
        };

        let mut inner = self.inner.lock().unwrap();
        if inner.records.len() >= inner.cap
            && !inner.records.contains_key(&canonical)
            && !inner.lru_order.is_empty()
        {
            let oldest = inner.lru_order.remove(0);
            inner.records.remove(&oldest);
        }

        inner.lru_order.retain(|p| p != &canonical);
        inner.lru_order.push(canonical.clone());
        inner.records.insert(canonical, record.clone());

        Ok(record)
    }

    pub fn get(&self, path: &Path) -> Option<FileMetadataRecord> {
        let canonical = dunce_canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut inner = self.inner.lock().unwrap();
        if let Some(record) = inner.records.get(&canonical).cloned() {
            inner.lru_order.retain(|p| p != &canonical);
            inner.lru_order.push(canonical);
            Some(record)
        } else {
            None
        }
    }

    pub fn update_after_write(
        &self,
        path: &Path,
        new_bytes: &[u8],
    ) -> Result<FileMetadataRecord, ReadError> {
        self.record_read(path.to_path_buf(), new_bytes, true)
    }
}

impl Default for ReadStateManager {
    fn default() -> Self {
        Self::new(4096)
    }
}

fn dunce_canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    if path.exists() {
        std::fs::canonicalize(path)
    } else {
        Ok(path.to_path_buf())
    }
}
