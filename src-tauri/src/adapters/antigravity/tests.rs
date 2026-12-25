use std::fs;
use std::path::Path;

use rusqlite::Connection;
use serde_json::{json, Value};
use tempfile::tempdir;

use super::*;
use crate::models::{AssistantBlock, HarnessKind};

fn write_jsonl(path: &Path, records: &[Value]) {
    let mut content = String::new();
    for rec in records {
        content.push_str(&serde_json::to_string(rec).unwrap());
        content.push('\n');
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn truncated_transcript_records() -> Vec<Value> {
    vec![
        json!({
            "step_index": 0,
            "type": "SYSTEM_MESSAGE",
            "created_at": "2026-12-22T01:00:00Z",
            "content": "system prompt"
        }),
        json!({
            "step_index": 1,
            "type": "USER_INPUT",
            "created_at": "2026-12-22T01:00:01Z",
            "content": "Summarize the caching layer design."
        }),
        json!({
            "step_index": 2,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-22T01:00:05Z",
            "model": "gemini-3-pro",
            "thinking": "Let me read the cache module first.",
            "tool_calls": [
                {
                    "id": "tc-1",
                    "name": "read_file",
                    "args": { "path": "src/cache.rs" },
                    "output": "pub struct Cache;"
                }
            ],
            "content": "# Cache Overview\n\nTruncated...[truncated]",
            "truncated_fields": ["content"],
            "input_tokens": 14500,
            "cache_read_tokens": 11000,
            "output_tokens": 620
        }),
        json!({
            "step_index": 3,
            "type": "GENERIC",
            "created_at": "2026-12-22T01:00:06Z",
            "content": "generic event"
        }),
    ]
}

#[test]
fn hydrates_truncated_content_from_transcript_full() {
    let dir = tempdir().unwrap();
    let logs_dir = dir.path().join("conv-abc/.system_generated/logs");
    let transcript = logs_dir.join("transcript.jsonl");
    let transcript_full = logs_dir.join("transcript_full.jsonl");

    let compact = truncated_transcript_records();
    write_jsonl(&transcript, &compact);

    let full_markdown = "# Cache Overview\n\n## Eviction Policy\n\nUses LRU with TTL bounds and zero external dependencies.";
    let mut full = compact.clone();
    full[2]["content"] = Value::String(full_markdown.to_string());
    full[2]["truncated_fields"] = json!([]);
    write_jsonl(&transcript_full, &full);

    let (summary, turns) = parse_antigravity_session(&transcript).unwrap();

    assert_eq!(summary.id, "conv-abc");
    assert_eq!(summary.harness, HarnessKind::Antigravity);
    assert_eq!(summary.title, "Summarize the caching layer design.");
    assert_eq!(summary.turn_count, 1);
    assert_eq!(summary.last_context_tokens, Some(14500));
    assert_eq!(summary.last_cache_read_tokens, Some(11000));
    assert_eq!(summary.updated_at, "2026-12-22T01:00:05Z");

    assert_eq!(turns.len(), 1);
    let t = &turns[0];
    assert_eq!(t.index, 1);
    assert_eq!(t.user_text, "Summarize the caching layer design.");
    assert_eq!(t.assistant_markdown, full_markdown);
    assert_eq!(t.headings, vec!["Cache Overview", "Eviction Policy"]);
    assert_eq!(
        t.thinking.as_deref(),
        Some("Let me read the cache module first.")
    );
    assert!(!t.is_truncated);
    assert_eq!(t.tool_calls.len(), 1);
    assert_eq!(t.tool_calls[0].id, "tc-1");
    assert_eq!(t.tool_calls[0].name, "read_file");
    assert_eq!(t.tool_calls[0].input_summary, "src/cache.rs");
    assert_eq!(
        t.tool_calls[0].output_summary.as_deref(),
        Some("pub struct Cache;")
    );
    assert!(t
        .assistant_blocks
        .iter()
        .any(|b| matches!(b, AssistantBlock::ToolCall { .. })));
    assert_eq!(t.last_context_tokens, Some(14500));
    assert_eq!(t.last_cache_read_tokens, Some(11000));
    assert_eq!(t.total_output_tokens, Some(620));
}

#[test]
fn falls_back_gracefully_when_transcript_full_missing_or_short() {
    // Case 1: transcript_full.jsonl is completely missing.
    let dir_missing = tempdir().unwrap();
    let transcript_missing = dir_missing
        .path()
        .join("conv-missing/.system_generated/logs/transcript.jsonl");
    let compact = truncated_transcript_records();
    write_jsonl(&transcript_missing, &compact);

    let (_summary, turns) = parse_antigravity_session(&transcript_missing).unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(
        turns[0].assistant_markdown,
        "# Cache Overview\n\nTruncated...[truncated]"
    );
    assert!(turns[0].is_truncated);

    // Case 2: transcript_full.jsonl exists but is shorter than transcript.jsonl.
    let dir_short = tempdir().unwrap();
    let logs_dir = dir_short.path().join("conv-short/.system_generated/logs");
    let transcript_short = logs_dir.join("transcript.jsonl");
    let transcript_full_short = logs_dir.join("transcript_full.jsonl");
    write_jsonl(&transcript_short, &compact);
    write_jsonl(&transcript_full_short, &compact[..2]);

    let (_summary, turns_short) = parse_antigravity_session(&transcript_short).unwrap();
    assert_eq!(turns_short.len(), 1);
    assert_eq!(
        turns_short[0].assistant_markdown,
        "# Cache Overview\n\nTruncated...[truncated]"
    );
    assert!(turns_short[0].is_truncated);
}

#[test]
fn builds_deterministic_prose_only_handoff_with_budget_warning() {
    let dir = tempdir().unwrap();
    let transcript = dir
        .path()
        .join("conv-handoff/.system_generated/logs/transcript.jsonl");
    let records = vec![
        json!({
            "step_index": 1,
            "type": "USER_INPUT",
            "created_at": "2026-12-22T01:00:01Z",
            "content": "First question about auth"
        }),
        json!({
            "step_index": 2,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-22T01:00:02Z",
            "thinking": "Internal secret reasoning",
            "tool_calls": [
                {
                    "id": "tc-secret",
                    "name": "run_command",
                    "args": { "command": "secret-tool-json-payload" },
                    "output": "raw-tool-output-blob"
                }
            ],
            "content": "First assistant answer."
        }),
        json!({
            "step_index": 3,
            "type": "USER_INPUT",
            "created_at": "2026-12-22T01:01:01Z",
            "content": "Unselected turn prompt"
        }),
        json!({
            "step_index": 4,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-22T01:01:02Z",
            "content": "Unselected turn reply."
        }),
        json!({
            "step_index": 5,
            "type": "USER_INPUT",
            "created_at": "2026-12-22T01:02:01Z",
            "content": "Third question about rollout"
        }),
        json!({
            "step_index": 6,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-22T01:02:02Z",
            "content": "Third assistant answer."
        }),
    ];
    write_jsonl(&transcript, &records);

    let (_summary, turns) = parse_antigravity_session(&transcript).unwrap();
    let selected = vec![turns[0].id.clone(), turns[2].id.clone()];

    let payload_ok = build_antigravity_handoff(&turns, &selected, 10_000);
    let payload_repeat = build_antigravity_handoff(&turns, &selected, 10_000);

    assert_eq!(payload_ok, payload_repeat);
    assert_eq!(payload_ok.included_turns, 2);
    assert_eq!(payload_ok.char_count, payload_ok.markdown.chars().count());
    assert!(!payload_ok.exceeds_budget);

    assert!(payload_ok.markdown.contains("First question about auth"));
    assert!(payload_ok.markdown.contains("First assistant answer."));
    assert!(payload_ok.markdown.contains("Third question about rollout"));
    assert!(payload_ok.markdown.contains("Third assistant answer."));
    assert!(!payload_ok.markdown.contains("Unselected turn prompt"));
    assert!(!payload_ok.markdown.contains("Unselected turn reply."));
    assert!(!payload_ok.markdown.contains("secret-tool-json-payload"));
    assert!(!payload_ok.markdown.contains("raw-tool-output-blob"));
    assert!(!payload_ok.markdown.contains("Internal secret reasoning"));

    let payload_over = build_antigravity_handoff(&turns, &selected, payload_ok.char_count - 1);
    assert!(payload_over.exceeds_budget);
    assert_eq!(payload_over.char_count, payload_ok.char_count);

    let payload_exact = build_antigravity_handoff(&turns, &selected, payload_ok.char_count);
    assert!(!payload_exact.exceeds_budget);
}

#[test]
fn hydrates_by_step_index_and_ignores_partial_trailing_line() {
    let dir = tempdir().unwrap();
    let logs_dir = dir.path().join("conv-step/.system_generated/logs");
    let transcript = logs_dir.join("transcript.jsonl");
    let transcript_full = logs_dir.join("transcript_full.jsonl");

    let mut compact = json!({
        "step_index": 5,
        "type": "USER_INPUT",
        "created_at": "2026-12-22T01:00:01Z",
        "content": "Ask"
    })
    .to_string();
    compact.push('\n');
    compact.push_str(
        &json!({
            "step_index": 6,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-22T01:00:02Z",
            "content": "short...",
            "truncated_fields": ["content"]
        })
        .to_string(),
    );
    compact.push('\n');
    compact.push_str("{\"step_index\":7,\"type\":\"USER_INPUT\",\"content\":\"half");
    fs::create_dir_all(&logs_dir).unwrap();
    fs::write(&transcript, compact).unwrap();

    // Full file starts with step_index 6 directly on line 0 (shifted line offset).
    write_jsonl(
        &transcript_full,
        &[json!({
            "step_index": 6,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-22T01:00:02Z",
            "content": "Full hydrated answer by step_index."
        })],
    );

    let (_summary, turns) = parse_antigravity_session(&transcript).unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(
        turns[0].assistant_markdown,
        "Full hydrated answer by step_index."
    );
    assert!(!turns[0].is_truncated);
}

#[test]
fn cleans_user_request_metadata_tags_and_extracts_uploaded_images() {
    let dir = tempdir().unwrap();
    let transcript = dir
        .path()
        .join("conv-clean/.system_generated/logs/transcript.jsonl");
    let raw_content = "\
<USER_REQUEST>
ok，我觉得现在效果还不错，还有几个问题：
1. 图片可以展示吗？
</USER_REQUEST>
<ADDITIONAL_METADATA>
The current local time is: 2026-12-22T17:16:18-08:00.

The user has uploaded 2 image(s):
- /Users/dev/.gemini/antigravity/brain/conv-clean/.user_uploaded/media_1.jpg
- /Users/dev/.gemini/antigravity/brain/conv-clean/.user_uploaded/media_2.png
You can embed these images in an artifact if you need the USER to review them.
</ADDITIONAL_METADATA>";

    write_jsonl(
        &transcript,
        &[
            json!({
                "step_index": 1,
                "type": "USER_INPUT",
                "created_at": "2026-12-22T01:00:01Z",
                "content": raw_content
            }),
            json!({
                "step_index": 2,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-22T01:00:02Z",
                "content": "Sure, I can render them."
            }),
        ],
    );

    let (summary, turns) = parse_antigravity_session(&transcript).unwrap();
    assert_eq!(summary.title, "ok，我觉得现在效果还不错，还有几个问题：");
    assert_eq!(turns.len(), 1);
    assert_eq!(
        turns[0].user_text,
        "ok，我觉得现在效果还不错，还有几个问题：\n1. 图片可以展示吗？"
    );
    assert_eq!(
        turns[0].user_images,
        vec![
            "/Users/dev/.gemini/antigravity/brain/conv-clean/.user_uploaded/media_1.jpg",
            "/Users/dev/.gemini/antigravity/brain/conv-clean/.user_uploaded/media_2.png",
        ]
    );

    let fast = parse_antigravity_summary_fast(&transcript).unwrap();
    assert_eq!(fast.title, "ok，我觉得现在效果还不错，还有几个问题：");
}

#[test]
fn loads_antigravity_conversation_summaries_db_metadata_and_subagent_flag() {
    let dir = tempdir().unwrap();
    let agy_home = dir.path().join(".gemini/antigravity");
    let brain = agy_home.join("brain");
    fs::create_dir_all(&brain).unwrap();

    let conn = Connection::open(agy_home.join("conversation_summaries.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE conversation_summaries (
            conversation_id TEXT PRIMARY KEY,
            title TEXT NOT NULL DEFAULT '',
            preview TEXT NOT NULL DEFAULT '',
            workspace_uris TEXT NOT NULL DEFAULT '',
            parent_conversation_id TEXT NOT NULL DEFAULT '',
            nesting_depth INTEGER NOT NULL DEFAULT 0
        );
        INSERT INTO conversation_summaries VALUES (
            'conv-main',
            'AI Coding Tools Feature Discussion',
            'AI Coding Tools Feature Discussion',
            '[\"file:///Users/dev/workspace/Sports%20Club\"]',
            '',
            0
        );
        INSERT INTO conversation_summaries VALUES (
            'conv-sub',
            '',
            '',
            '[]',
            'conv-main',
            1
        );",
    )
    .unwrap();

    let meta = load_antigravity_metadata(&brain);
    let main_meta = meta.get("conv-main").unwrap();
    assert_eq!(
        main_meta.title.as_deref(),
        Some("AI Coding Tools Feature Discussion")
    );
    assert_eq!(
        main_meta.cwd.as_deref(),
        Some("/Users/dev/workspace/Sports Club")
    );
    assert!(!main_meta.is_subagent);

    let sub_meta = meta.get("conv-sub").unwrap();
    assert!(sub_meta.is_subagent);
}

#[test]
fn preserves_artifact_approval_prefix_when_user_request_tag_is_empty() {
    let raw = "Comments on artifact URI: file:///Users/dev/design-spec.md\n\nThe user has approved this document.\n\n\n<USER_REQUEST>\n\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-12-22.\n</ADDITIONAL_METADATA>";
    let (cleaned, images) = clean_antigravity_user_text_and_images(raw);
    assert!(images.is_empty());
    assert_eq!(
        cleaned,
        "Comments on artifact URI: file:///Users/dev/design-spec.md\n\nThe user has approved this document."
    );
}

#[test]
fn hydrates_truncated_tool_calls_from_transcript_full_for_modified_files_diff() {
    let dir = tempdir().unwrap();
    let logs = dir.path().join(".system_generated").join("logs");
    fs::create_dir_all(&logs).unwrap();
    let compact = logs.join("transcript.jsonl");
    let full = logs.join("transcript_full.jsonl");

    write_jsonl(
        &compact,
        &[
            json!({
                "type": "USER_INPUT",
                "step_index": 1,
                "created_at": "2026-12-23T10:00:00Z",
                "content": "Update FileViewer"
            }),
            json!({
                "type": "PLANNER_RESPONSE",
                "step_index": 2,
                "created_at": "2026-12-23T10:00:05Z",
                "content": "Updated FileViewer.",
                "truncated_fields": ["tool_calls"],
                "tool_calls": [{
                    "name": "edit_file",
                    "args": {
                        "Path": "\"/repo/src/FileViewer.tsx\"",
                        "Edits": "[{\"Target\":\"old\", ... [truncated]"
                    }
                }]
            }),
        ],
    );

    write_jsonl(
        &full,
        &[
            json!({
                "type": "USER_INPUT",
                "step_index": 1,
                "created_at": "2026-12-23T10:00:00Z",
                "content": "Update FileViewer"
            }),
            json!({
                "type": "PLANNER_RESPONSE",
                "step_index": 2,
                "created_at": "2026-12-23T10:00:05Z",
                "content": "Updated FileViewer.",
                "tool_calls": [{
                    "name": "edit_file",
                    "args": {
                        "Path": "\"/repo/src/FileViewer.tsx\"",
                        "Edits": "[{\"Target\":\"const a = 1;\\nconst b = 2;\",\"Replacement\":\"const a = 1;\\nconst b = 20;\\nconst c = 30;\"}]"
                    }
                }]
            }),
        ],
    );

    let (_summary, turns) = parse_antigravity_session(&compact).unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].modified_files.len(), 1);
    let mf = &turns[0].modified_files[0];
    assert_eq!(mf.path, "/repo/src/FileViewer.tsx");
    assert_eq!(mf.added_lines, 2);
    assert_eq!(mf.removed_lines, 1);
    let diff = mf.diff_preview.as_deref().expect("hydrated diff_preview");
    assert!(diff.contains("-const b = 2;"));
    assert!(diff.contains("+const b = 20;"));
    assert!(diff.contains("+const c = 30;"));
}
