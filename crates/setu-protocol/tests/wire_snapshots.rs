use setu_protocol::*;
use uuid::Uuid;

#[test]
fn test_wire_roundtrip_event() {
    let thread_id = ThreadId(Uuid::from_u128(1));
    let turn_id = TurnId(Uuid::from_u128(2));
    let item_id = ItemId(Uuid::from_u128(3));

    let events = vec![
        Event::ThreadStarted { thread: thread_id },
        Event::TurnStarted { turn: turn_id },
        Event::ItemStarted {
            turn: turn_id,
            item: item_id,
            kind: ItemKind::UserMessage {
                text: "Hello, SetuCode!".into(),
                attachments: vec![Attachment {
                    path: "src/main.rs".into(),
                    mime: Some("text/rust".into()),
                }],
            },
        },
        Event::ItemDelta {
            item: item_id,
            delta: Delta::Text {
                chunk: "Hi there".into(),
            },
        },
        Event::ItemCompleted {
            item: item_id,
            kind: ItemKind::AgentMessage {
                text: "Hi there".into(),
            },
            status: ItemStatus::Completed,
        },
        Event::StepFinished {
            turn: turn_id,
            snapshot_hash: Some("sha256:abcd".into()),
            usage: Usage {
                input_uncached: 100,
                cache_read: 200,
                cache_write: 50,
                output: 40,
                reasoning: 10,
            },
        },
        Event::TurnCompleted {
            turn: turn_id,
            reason: StopReason::EndTurn,
        },
    ];

    for event in &events {
        let serialized = serde_json::to_string(event).expect("must serialize");
        let deserialized: Event = serde_json::from_str(&serialized).expect("must deserialize");
        assert_eq!(event, &deserialized);
    }
}

#[test]
fn test_wire_roundtrip_ops() {
    let turn_id = TurnId(Uuid::from_u128(42));
    let req_id = Uuid::from_u128(99);

    let ops = vec![
        Op::UserTurn {
            text: "Do something".into(),
            attachments: vec![],
        },
        Op::Interrupt { turn: turn_id },
        Op::Steer {
            text: "Stop and focus on tests".into(),
        },
        Op::ApprovalDecision {
            request_id: req_id,
            decision: Decision::AllowOnce,
        },
        Op::SetPermissionMode(PermissionMode::Auto),
        Op::Rewind {
            to_step: 3,
            scope: RewindScope::Both,
        },
        Op::Compact,
        Op::Shutdown,
    ];

    for op in &ops {
        let json = serde_json::to_string(op).expect("serialize op");
        let deserialized: Op = serde_json::from_str(&json).expect("deserialize op");
        assert_eq!(op, &deserialized);
    }
}

#[test]
fn test_usage_calculation() {
    let usage = Usage {
        input_uncached: 100,
        cache_read: 400,
        cache_write: 0,
        output: 50,
        reasoning: 20,
    };
    assert_eq!(usage.prompt_total(), 500);
    assert!((usage.cache_hit_ratio() - 0.8).abs() < 1e-6);
}

#[test]
fn test_wire_snapshots() {
    let turn_id = TurnId(Uuid::from_u128(0x12345678_1234_5678_1234_567812345678));
    let item_id = ItemId(Uuid::from_u128(0xabcdef01_abcd_ef01_abcd_ef01abcdef01));
    let call_id = CallId::new("call_12345");

    let item = ItemKind::ToolCall {
        call_id,
        name: "read_file".into(),
        args: serde_json::json!({
            "path": "src/lib.rs",
            "offset": 1,
            "limit": 100
        }),
    };

    let start_event = Event::ItemStarted {
        turn: turn_id,
        item: item_id,
        kind: item,
    };

    let json = serde_json::to_string_pretty(&start_event).expect("serialize pretty");
    insta::assert_snapshot!("item_started_tool_call", json);
}
