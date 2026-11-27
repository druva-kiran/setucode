//! Append-Only JSONL DAG store and relative-path SQLite index.
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Record not found: {0}")]
    NotFound(Uuid),
}

/// A node in the append-only JSONL DAG.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DagRecord {
    pub uuid: Uuid,
    pub parent_uuid: Option<Uuid>,
    pub ts: i64,
    #[serde(rename = "type")]
    pub record_type: String,
    pub payload: serde_json::Value,
}

pub struct SessionStore {
    base_dir: PathBuf,
    sqlite_conn: Arc<Mutex<Connection>>,
}

impl SessionStore {
    pub fn new(base_dir: PathBuf) -> Result<Self, StoreError> {
        fs::create_dir_all(&base_dir)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&base_dir, fs::Permissions::from_mode(0o700));
        }

        let db_path = base_dir.join("index.sqlite");
        let conn = Connection::open(&db_path)?;

        // WAL mode for high concurrency
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS records (
                uuid TEXT PRIMARY KEY,
                parent_uuid TEXT,
                rel_path TEXT NOT NULL,
                offset INTEGER NOT NULL,
                length INTEGER NOT NULL,
                ts INTEGER NOT NULL,
                record_type TEXT NOT NULL
            )",
            [],
        )?;

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_parent ON records (parent_uuid)",
            [],
        )?;

        Ok(Self {
            base_dir,
            sqlite_conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Compute project hash for path partition.
    pub fn project_hash(project_root: &Path) -> String {
        let mut hasher = Sha256::new();
        hasher.update(project_root.to_string_lossy().as_bytes());
        format!("{:x}", hasher.finalize())[..16].to_string()
    }

    /// Append a new record to the session DAG.
    pub fn append_record(
        &self,
        project_root: &Path,
        session_id: Uuid,
        record: DagRecord,
    ) -> Result<(), StoreError> {
        let p_hash = Self::project_hash(project_root);
        let rel_dir = PathBuf::from("sessions").join(p_hash);
        let abs_dir = self.base_dir.join(&rel_dir);
        fs::create_dir_all(&abs_dir)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&abs_dir, fs::Permissions::from_mode(0o700));
        }

        let file_name = format!("{}.jsonl", session_id);
        let rel_file = rel_dir.join(&file_name);
        let abs_file = self.base_dir.join(&rel_file);

        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&abs_file)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&abs_file, fs::Permissions::from_mode(0o600));
        }

        let offset = file.seek(SeekFrom::End(0))?;
        let json_line = serde_json::to_string(&record)?;
        let line_bytes = format!("{}\n", json_line).into_bytes();
        let length = line_bytes.len();

        file.write_all(&line_bytes)?;
        file.sync_data()?;

        let parent_str = record.parent_uuid.map(|u| u.to_string());
        let uuid_str = record.uuid.to_string();
        let rel_path_str = rel_file.to_string_lossy().to_string();

        let conn = self.sqlite_conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO records (uuid, parent_uuid, rel_path, offset, length, ts, record_type)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                uuid_str,
                parent_str,
                rel_path_str,
                offset as i64,
                length as i64,
                record.ts,
                record.record_type
            ],
        )?;

        Ok(())
    }

    /// Read a single record by UUID seeking directly to offset.
    pub fn read_record(&self, uuid: Uuid) -> Result<DagRecord, StoreError> {
        let conn = self.sqlite_conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT rel_path, offset, length FROM records WHERE uuid = ?1")?;

        let (rel_path, offset, length): (String, i64, i64) = stmt
            .query_row(params![uuid.to_string()], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => StoreError::NotFound(uuid),
                other => StoreError::Sqlite(other),
            })?;

        let abs_path = self.base_dir.join(rel_path);
        let mut file = File::open(abs_path)?;
        file.seek(SeekFrom::Start(offset as u64))?;

        let mut buf = vec![0u8; length as usize];
        std::io::Read::read_exact(&mut file, &mut buf)?;

        let record: DagRecord = serde_json::from_slice(&buf)?;
        Ok(record)
    }

    /// Reconstruct the linear active branch from head_uuid back to root.
    pub fn load_active_branch(&self, head_uuid: Uuid) -> Result<Vec<DagRecord>, StoreError> {
        let mut branch = Vec::new();
        let mut cur = Some(head_uuid);

        while let Some(u) = cur {
            let record = self.read_record(u)?;
            cur = record.parent_uuid;
            branch.push(record);
        }

        branch.reverse();
        Ok(branch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_append_and_read_dag() {
        let dir = tempdir().unwrap();
        let store = SessionStore::new(dir.path().to_path_buf()).unwrap();
        let project_root = Path::new("/workspace/test_repo");
        let session_id = Uuid::now_v7();

        let root_uuid = Uuid::now_v7();
        let root_record = DagRecord {
            uuid: root_uuid,
            parent_uuid: None,
            ts: 1000,
            record_type: "user_turn".into(),
            payload: serde_json::json!({ "text": "start" }),
        };

        store
            .append_record(project_root, session_id, root_record)
            .unwrap();

        let child_uuid = Uuid::now_v7();
        let child_record = DagRecord {
            uuid: child_uuid,
            parent_uuid: Some(root_uuid),
            ts: 2000,
            record_type: "agent_turn".into(),
            payload: serde_json::json!({ "text": "running" }),
        };

        store
            .append_record(project_root, session_id, child_record)
            .unwrap();

        let branch = store.load_active_branch(child_uuid).unwrap();
        assert_eq!(branch.len(), 2);
        assert_eq!(branch[0].uuid, root_uuid);
        assert_eq!(branch[1].uuid, child_uuid);
    }

    #[test]
    fn test_moving_base_dir_preserves_resume() {
        let dir1 = tempdir().unwrap();
        let base1 = dir1.path().join("base1");
        let store1 = SessionStore::new(base1.clone()).unwrap();

        let project_root = Path::new("/workspace/my_project");
        let session_id = Uuid::now_v7();
        let record_uuid = Uuid::now_v7();

        store1
            .append_record(
                project_root,
                session_id,
                DagRecord {
                    uuid: record_uuid,
                    parent_uuid: None,
                    ts: 12345,
                    record_type: "step".into(),
                    payload: serde_json::json!({ "ok": true }),
                },
            )
            .unwrap();

        // Simulate moving ~/.setucode to a new location
        let dir2 = tempdir().unwrap();
        let base2 = dir2.path().join("base2");
        fs_extra_copy_dir(&base1, &base2).unwrap();

        let store2 = SessionStore::new(base2).unwrap();
        let loaded = store2.read_record(record_uuid).unwrap();
        assert_eq!(loaded.uuid, record_uuid);
        assert_eq!(loaded.ts, 12345);
    }

    fn fs_extra_copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            let target = dst.join(entry.file_name());
            if ft.is_dir() {
                fs_extra_copy_dir(&entry.path(), &target)?;
            } else {
                fs::copy(entry.path(), target)?;
            }
        }
        Ok(())
    }
}
