//! Testkit: Scripted LLM, offline VCR cassette recorder/replayer, and TempRepo fixture.
use crate::providers::{
    Capabilities, ModelEvent, ModelRequest, Provider, ProviderError, ProviderId,
};
use async_trait::async_trait;
use futures::stream::{self, BoxStream};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

/// In-memory scripted LLM for zero-network deterministic testing.
#[derive(Clone)]
pub struct ScriptedLlm {
    id: ProviderId,
    capabilities: Capabilities,
    queued_turns: Arc<Mutex<VecDeque<Vec<ModelEvent>>>>,
    recorded_requests: Arc<Mutex<Vec<ModelRequest>>>,
}

impl ScriptedLlm {
    pub fn new() -> Self {
        Self {
            id: ProviderId::from("scripted-llm"),
            capabilities: Capabilities::default(),
            queued_turns: Arc::new(Mutex::new(VecDeque::new())),
            recorded_requests: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Enqueue a sequence of events to return on the next call to `stream()`.
    pub fn enqueue_turn(&self, events: Vec<ModelEvent>) {
        self.queued_turns.lock().unwrap().push_back(events);
    }

    /// Retrieve recorded requests sent to this LLM.
    pub fn recorded_requests(&self) -> Vec<ModelRequest> {
        self.recorded_requests.lock().unwrap().clone()
    }
}

impl Default for ScriptedLlm {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for ScriptedLlm {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn stream(
        &self,
        req: ModelRequest,
        _cancel: CancellationToken,
    ) -> Result<BoxStream<'static, Result<ModelEvent, ProviderError>>, ProviderError> {
        self.recorded_requests.lock().unwrap().push(req);

        let events = self
            .queued_turns
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::InvalidRequest("ScriptedLlm queue is empty".into()))?;

        let stream_items: Vec<Result<ModelEvent, ProviderError>> =
            events.into_iter().map(Ok).collect();
        Ok(Box::pin(stream::iter(stream_items)))
    }
}

/// Offline VCR Replay Provider (P1-T10).
pub struct ReplayProvider {
    #[allow(dead_code)]
    inner_id: ProviderId,
    #[allow(dead_code)]
    capabilities: Capabilities,
    #[allow(dead_code)]
    cassettes_dir: PathBuf,
}

impl ReplayProvider {
    pub fn new(id: ProviderId, cassettes_dir: PathBuf) -> Self {
        Self {
            inner_id: id,
            capabilities: Capabilities::default(),
            cassettes_dir,
        }
    }

    /// Compute deterministic hash of request.
    pub fn hash_request(req: &ModelRequest) -> String {
        let mut hasher = Sha256::new();
        hasher.update(req.system_prompt.as_bytes());
        for msg in &req.messages {
            let s = serde_json::to_string(msg).unwrap_or_default();
            hasher.update(s.as_bytes());
        }
        for tool in &req.tools {
            hasher.update(tool.name.as_bytes());
        }
        format!("{:x}", hasher.finalize())
    }
}

/// Git-initialized temporary workspace fixture for tests.
pub struct TempRepo {
    dir: TempDir,
}

impl TempRepo {
    pub fn new() -> Result<Self, std::io::Error> {
        let dir = TempDir::new()?;
        let path = dir.path();

        // Run git init
        let status = Command::new("git")
            .arg("init")
            .arg("-q")
            .current_dir(path)
            .status()?;

        if !status.success() {
            return Err(std::io::Error::other("git init failed"));
        }

        // Configure git user
        Command::new("git")
            .args(["config", "user.name", "Test Runner"])
            .current_dir(path)
            .status()?;
        Command::new("git")
            .args(["config", "user.email", "test@setucode.local"])
            .current_dir(path)
            .status()?;

        // Create initial README and commit
        std::fs::write(path.join("README.md"), "# Test Workspace\n")?;
        Command::new("git")
            .args(["add", "README.md"])
            .current_dir(path)
            .status()?;
        Command::new("git")
            .args(["commit", "-m", "Initial commit", "-q"])
            .current_dir(path)
            .status()?;

        Ok(Self { dir })
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn write_file(
        &self,
        rel_path: impl AsRef<Path>,
        content: &str,
    ) -> std::io::Result<PathBuf> {
        let full_path = self.path().join(rel_path);
        if let Some(parent) = full_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&full_path, content)?;
        Ok(full_path)
    }

    pub fn read_file(&self, rel_path: impl AsRef<Path>) -> std::io::Result<String> {
        std::fs::read_to_string(self.path().join(rel_path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[tokio::test]
    async fn test_scripted_llm_queue() {
        let llm = ScriptedLlm::new();
        let cancel = CancellationToken::new();

        llm.enqueue_turn(vec![
            ModelEvent::TextDelta("Hello".into()),
            ModelEvent::TextDelta(" World".into()),
        ]);

        let req = ModelRequest {
            system_prompt: "You are an assistant".into(),
            messages: vec![],
            tools: vec![],
            reasoning_effort: None,
            temperature: None,
        };

        let mut stream = llm.stream(req, cancel).await.unwrap();
        let mut chunks = Vec::new();
        while let Some(item) = stream.next().await {
            chunks.push(item.unwrap());
        }

        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0], ModelEvent::TextDelta("Hello".into()));
        assert_eq!(chunks[1], ModelEvent::TextDelta(" World".into()));
        assert_eq!(llm.recorded_requests().len(), 1);
    }

    #[test]
    fn test_temp_repo_fixture() {
        let repo = TempRepo::new().unwrap();
        assert!(repo.path().join(".git").exists());
        assert!(repo.path().join("README.md").exists());

        repo.write_file("src/main.rs", "fn main() {}\n").unwrap();
        let content = repo.read_file("src/main.rs").unwrap();
        assert_eq!(content, "fn main() {}\n");
    }
}
