//! Async turn state machine, 2-tier doom-loop detector, and 3-layer error recovery.
use crate::bus::EventBus;
use crate::context::PromptAssembler;
use crate::hooks::HookRunner;
use crate::providers::{ModelEvent, ModelMessage, Provider, ProviderError};
use crate::shadowgit::ShadowGit;
use crate::tools::{ToolCallRequest, ToolRegistry};
use futures::StreamExt;
use setu_protocol::*;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::sync::Arc;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Error)]
pub enum AgentLoopError {
    #[error("Doom loop detected: {0}")]
    DoomLoop(String),
    #[error("Provider error: {0}")]
    Provider(#[from] ProviderError),
    #[error("Cancelled by user")]
    Cancelled,
    #[error("Maximum turns reached: {0}")]
    MaxTurns(usize),
}

/// Call history tracking for Two-Tier Doom-Loop Detector (P2-T4).
#[derive(Debug, Clone)]
struct ToolCallRecord {
    name: String,
    #[allow(dead_code)]
    args_hash: String,
    is_error: bool,
    is_read_or_poll: bool,
}

pub struct DoomLoopDetector {
    consecutive_identical_count: usize,
    last_call: Option<(String, String)>,
    recent_window: VecDeque<ToolCallRecord>,
}

impl DoomLoopDetector {
    pub fn new() -> Self {
        Self {
            consecutive_identical_count: 0,
            last_call: None,
            recent_window: VecDeque::with_capacity(10),
        }
    }

    /// Inspect a tool call and check Tier 1 and Tier 2 invariants.
    pub fn record_and_check(
        &mut self,
        name: &str,
        args_json: &serde_json::Value,
        is_error: bool,
    ) -> Result<(), AgentLoopError> {
        let args_hash = {
            let mut h = Sha256::new();
            h.update(args_json.to_string().as_bytes());
            format!("{:x}", h.finalize())
        };

        // Tier 1: 3 consecutive identical (tool_name, args_hash) calls
        if let Some((last_name, last_hash)) = &self.last_call {
            if last_name == name && last_hash == &args_hash {
                self.consecutive_identical_count += 1;
                if self.consecutive_identical_count >= 3 {
                    return Err(AgentLoopError::DoomLoop(format!(
                        "Tier 1: Identical tool '{}' executed 3 consecutive times",
                        name
                    )));
                }
            } else {
                self.consecutive_identical_count = 1;
                self.last_call = Some((name.to_string(), args_hash.clone()));
            }
        } else {
            self.consecutive_identical_count = 1;
            self.last_call = Some((name.to_string(), args_hash.clone()));
        }

        // Tier 2: 10-call sliding window inspection
        let is_read_or_poll =
            name == "read_file" || name == "list_directory" || name == "glob" || name == "grep";

        if self.recent_window.len() >= 10 {
            self.recent_window.pop_front();
        }
        self.recent_window.push_back(ToolCallRecord {
            name: name.to_string(),
            args_hash,
            is_error,
            is_read_or_poll,
        });

        // Check if same tool failed 4+ times in window
        let failures = self
            .recent_window
            .iter()
            .filter(|r| r.name == name && r.is_error)
            .count();
        if failures >= 4 {
            return Err(AgentLoopError::DoomLoop(format!(
                "Tier 2: Tool '{}' failed 4+ times in recent window",
                name
            )));
        }

        // Check if 8+ consecutive read/poll tools without mutations
        let mut read_streak = 0;
        for r in self.recent_window.iter().rev() {
            if r.is_read_or_poll {
                read_streak += 1;
            } else {
                break;
            }
        }
        if read_streak >= 8 {
            return Err(AgentLoopError::DoomLoop(
                "Tier 2: 8 consecutive read/poll tools without progress".into(),
            ));
        }

        Ok(())
    }
}

impl Default for DoomLoopDetector {
    fn default() -> Self {
        Self::new()
    }
}

/// Agent Turn Executor.
pub struct AgentTurnExecutor {
    event_bus: Arc<EventBus>,
    tool_registry: Arc<ToolRegistry>,
    shadowgit: Option<Arc<ShadowGit>>,
    hook_runner: Arc<std::sync::Mutex<HookRunner>>,
    max_turns: usize,
}

impl AgentTurnExecutor {
    pub fn new(
        event_bus: Arc<EventBus>,
        tool_registry: Arc<ToolRegistry>,
        shadowgit: Option<Arc<ShadowGit>>,
        hook_runner: Arc<std::sync::Mutex<HookRunner>>,
        max_turns: usize,
    ) -> Self {
        Self {
            event_bus,
            tool_registry,
            shadowgit,
            hook_runner,
            max_turns,
        }
    }

    /// Execute a full turn from user prompt to completion.
    pub async fn execute_turn(
        &self,
        prompt: &str,
        assembler: &PromptAssembler,
        provider: &dyn Provider,
        cancel: CancellationToken,
        steering_rx: &mut tokio::sync::mpsc::Receiver<String>,
    ) -> Result<String, AgentLoopError> {
        let turn_id = TurnId::new();
        let mut doom_detector = DoomLoopDetector::new();
        let mut history: Vec<ModelMessage> = Vec::new();

        self.event_bus.publish(Event::TurnStarted { turn: turn_id });

        // Add user prompt item
        let user_item_id = ItemId::new();
        self.event_bus.publish(Event::ItemStarted {
            turn: turn_id,
            item: user_item_id,
            kind: ItemKind::UserMessage {
                text: prompt.to_string(),
                attachments: vec![],
            },
        });
        self.event_bus.publish(Event::ItemCompleted {
            item: user_item_id,
            kind: ItemKind::UserMessage {
                text: prompt.to_string(),
                attachments: vec![],
            },
            status: ItemStatus::Completed,
        });

        history.push(ModelMessage::User {
            content: prompt.to_string(),
        });

        let mut turn_count = 0;
        let mut final_response = String::new();

        while turn_count < self.max_turns {
            turn_count += 1;

            if cancel.is_cancelled() {
                self.event_bus.publish(Event::TurnCompleted {
                    turn: turn_id,
                    reason: StopReason::Interrupted,
                });
                return Err(AgentLoopError::Cancelled);
            }

            // Drain any pending steering input at step boundary (P2-T1)
            while let Ok(steering_text) = steering_rx.try_recv() {
                let steer_item_id = ItemId::new();
                self.event_bus.publish(Event::ItemStarted {
                    turn: turn_id,
                    item: steer_item_id,
                    kind: ItemKind::Steering {
                        text: steering_text.clone(),
                    },
                });
                self.event_bus.publish(Event::ItemCompleted {
                    item: steer_item_id,
                    kind: ItemKind::Steering {
                        text: steering_text.clone(),
                    },
                    status: ItemStatus::Completed,
                });
                history.push(ModelMessage::User {
                    content: format!("[User Steering Note]: {}", steering_text),
                });
            }

            // ShadowGit step snapshot tracking (P2-T8)
            let snapshot_hash = if let Some(ref sg) = self.shadowgit {
                sg.track().ok()
            } else {
                None
            };

            let req = assembler.assemble_request(history.clone(), None, None);

            // Stream from provider
            let mut stream = match provider.stream(req, cancel.clone()).await {
                Ok(s) => s,
                Err(err) => {
                    self.event_bus.publish(Event::Error {
                        fatal: true,
                        message: err.to_string(),
                    });
                    self.event_bus.publish(Event::TurnCompleted {
                        turn: turn_id,
                        reason: StopReason::DoomLoopAborted,
                    });
                    return Err(AgentLoopError::Provider(err));
                }
            };

            let mut current_text = String::new();
            let mut tool_calls = Vec::new();
            let mut agent_item_id = ItemId::new();
            let mut has_started_agent_msg = false;
            let mut turn_usage = Usage::default();

            while let Some(event_res) = stream.next().await {
                if cancel.is_cancelled() {
                    self.event_bus.publish(Event::ItemCompleted {
                        item: agent_item_id,
                        kind: ItemKind::AgentMessage { text: current_text },
                        status: ItemStatus::Cancelled,
                    });
                    self.event_bus.publish(Event::TurnCompleted {
                        turn: turn_id,
                        reason: StopReason::Interrupted,
                    });
                    return Err(AgentLoopError::Cancelled);
                }

                let event = match event_res {
                    Ok(e) => e,
                    Err(e) => {
                        self.event_bus.publish(Event::Error {
                            fatal: false,
                            message: e.to_string(),
                        });
                        continue;
                    }
                };

                match event {
                    ModelEvent::TextDelta(chunk) => {
                        if !has_started_agent_msg {
                            has_started_agent_msg = true;
                            agent_item_id = ItemId::new();
                            self.event_bus.publish(Event::ItemStarted {
                                turn: turn_id,
                                item: agent_item_id,
                                kind: ItemKind::AgentMessage {
                                    text: String::new(),
                                },
                            });
                        }
                        current_text.push_str(&chunk);
                        self.event_bus.publish(Event::ItemDelta {
                            item: agent_item_id,
                            delta: Delta::Text { chunk },
                        });
                    }
                    ModelEvent::ToolCallCompleted {
                        call_id,
                        name,
                        args,
                    } => {
                        tool_calls.push(ToolCallRequest {
                            call_id: CallId::new(call_id),
                            name,
                            args,
                        });
                    }
                    ModelEvent::Usage(u) => {
                        turn_usage = u;
                    }
                    ModelEvent::TurnDone { .. } => {}
                    _ => {}
                }
            }

            if has_started_agent_msg {
                self.event_bus.publish(Event::ItemCompleted {
                    item: agent_item_id,
                    kind: ItemKind::AgentMessage {
                        text: current_text.clone(),
                    },
                    status: ItemStatus::Completed,
                });
                history.push(ModelMessage::Assistant {
                    content: current_text.clone(),
                    raw: None,
                });
                final_response = current_text;
            }

            self.event_bus.publish(Event::StepFinished {
                turn: turn_id,
                snapshot_hash,
                usage: turn_usage,
            });

            // If model made no tool calls, check Stop safeguard and conclude
            if tool_calls.is_empty() {
                let safeguard_check = {
                    let guard = self.hook_runner.lock().unwrap();
                    guard.evaluate_stop_safeguard(prompt)
                };

                if let Err(msg) = safeguard_check {
                    // Inject nudge and continue loop
                    history.push(ModelMessage::User {
                        content: format!("[System Safeguard]: {}", msg),
                    });
                    continue;
                }

                self.event_bus.publish(Event::TurnCompleted {
                    turn: turn_id,
                    reason: StopReason::EndTurn,
                });
                return Ok(final_response);
            }

            // Check doom loop for each tool call
            for call in &tool_calls {
                doom_detector.record_and_check(&call.name, &call.args, false)?;
            }

            // Dispatch tool calls
            for call in &tool_calls {
                let tool_item_id = ItemId::new();
                self.event_bus.publish(Event::ItemStarted {
                    turn: turn_id,
                    item: tool_item_id,
                    kind: ItemKind::ToolCall {
                        call_id: call.call_id.clone(),
                        name: call.name.clone(),
                        args: call.args.clone(),
                    },
                });
            }

            let responses = self.tool_registry.dispatch_all(tool_calls).await;

            for resp in responses {
                if !resp.is_error && (resp.name == "edit_file" || resp.name == "write_file") {
                    let mut guard = self.hook_runner.lock().unwrap();
                    guard.record_file_mutation();
                }

                history.push(ModelMessage::ToolResult {
                    call_id: resp.call_id.0.clone(),
                    content: resp.output.clone(),
                    is_error: resp.is_error,
                });

                let status = if resp.is_error {
                    ItemStatus::Failed
                } else {
                    ItemStatus::Completed
                };

                let item_id = ItemId::new();
                self.event_bus.publish(Event::ItemCompleted {
                    item: item_id,
                    kind: ItemKind::ToolCall {
                        call_id: resp.call_id,
                        name: resp.name,
                        args: serde_json::Value::Null,
                    },
                    status,
                });
            }
        }

        self.event_bus.publish(Event::TurnCompleted {
            turn: turn_id,
            reason: StopReason::MaxTurns,
        });
        Err(AgentLoopError::MaxTurns(self.max_turns))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::state::ReadStateManager;
    use crate::testkit::ScriptedLlm;
    use tempfile::tempdir;

    #[tokio::test]
    async fn test_agent_loop_with_scripted_llm() {
        let dir = tempdir().unwrap();
        let (bus, _durable_rx) = EventBus::new();
        let bus = Arc::new(bus);
        let registry = Arc::new(ToolRegistry::new(
            dir.path().to_path_buf(),
            ReadStateManager::new(10),
        ));
        let hook_runner = Arc::new(std::sync::Mutex::new(HookRunner::new(false)));

        let executor = AgentTurnExecutor::new(bus.clone(), registry, None, hook_runner, 5);

        let llm = ScriptedLlm::new();
        llm.enqueue_turn(vec![
            ModelEvent::TextDelta("I will read the file.".into()),
            ModelEvent::ToolCallCompleted {
                call_id: "call_1".into(),
                name: "read_file".into(),
                args: serde_json::json!({ "path": "test.txt" }),
            },
        ]);
        llm.enqueue_turn(vec![
            ModelEvent::TextDelta("File processed successfully.".into()),
            ModelEvent::TurnDone {
                stop_reason: StopReason::EndTurn,
                raw: ProviderRaw::Anthropic(vec![]),
            },
        ]);

        // Write a test file
        std::fs::write(dir.path().join("test.txt"), "hello world\n").unwrap();

        let assembler = PromptAssembler::new(vec![], "system".into(), "".into(), "".into());
        let cancel = CancellationToken::new();
        let (_steering_tx, mut steering_rx) = tokio::sync::mpsc::channel(10);

        let final_text = executor
            .execute_turn("Read the file", &assembler, &llm, cancel, &mut steering_rx)
            .await
            .unwrap();

        assert_eq!(final_text, "File processed successfully.");
    }

    #[test]
    fn test_doom_loop_tier1_consecutive() {
        let mut detector = DoomLoopDetector::new();
        let args = serde_json::json!({ "path": "file.rs" });

        assert!(detector.record_and_check("read_file", &args, false).is_ok());
        assert!(detector.record_and_check("read_file", &args, false).is_ok());
        let res = detector.record_and_check("read_file", &args, false);
        assert!(res.is_err());
        assert!(res.unwrap_err().to_string().contains("Tier 1"));
    }
}
