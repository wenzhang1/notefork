use std::fs;
use std::path::Path;

use serde_json::{json, Value};
use tempfile::tempdir;

use super::*;
use crate::adapters::AdapterError;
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

fn read_jsonl(path: &Path) -> Vec<Value> {
    let raw = fs::read_to_string(path).unwrap();
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect()
}

fn two_turn_fixture(session_id: &str, cwd: &str) -> Vec<Value> {
    vec![
        json!({
            "timestamp": "2026-12-22T01:00:00Z",
            "type": "session_meta",
            "payload": {
                "id": session_id,
                "session_id": session_id,
                "cwd": cwd,
                "runtime_workspace_roots": [cwd],
                "context_window": 200000,
                "git": { "branch": "main" }
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:00:01Z",
            "type": "turn_context",
            "payload": {
                "turn_id": "turn-1",
                "cwd": cwd,
                "model": "gpt-5-codex"
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:00:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "id": "msg-u1",
                "content": [{ "type": "input_text", "text": "Inspect auth middleware" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:00:03Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "id": "msg-a1-mid",
                "content": [{ "type": "output_text", "text": "Let me inspect the auth file." }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:00:04Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "call_id": "call-1",
                "name": "shell",
                "input": { "command": "cat src/auth.rs" }
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:00:05Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "call-1",
                "output": "pub fn check_token() -> bool { true }"
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:00:06Z",
            "type": "response_item",
            "payload": {
                "type": "agent_message",
                "id": "msg-a1-final",
                "message": "# Auth Review\n\nToken checks always return true."
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:00:07Z",
            "type": "token_usage_record",
            "payload": {
                "usage": {
                    "input_tokens": 12000,
                    "cached_input_tokens": 9000,
                    "output_tokens": 450,
                    "total_tokens": 12450
                }
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:00:08Z",
            "type": "event_msg",
            "payload": {
                "type": "task_complete",
                "turn_id": "turn-1"
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:01:00Z",
            "type": "turn_context",
            "payload": {
                "turn_id": "turn-2",
                "cwd": cwd,
                "model": "gpt-5-codex"
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:01:01Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "id": "msg-u2",
                "content": [{ "type": "input_text", "text": "Fix the bypass" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:01:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "id": "msg-a2",
                "content": [{ "type": "output_text", "text": "## Fix Applied\n\nValidated signature." }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:01:03Z",
            "type": "token_usage_record",
            "payload": {
                "usage": {
                    "input_tokens": 18000,
                    "cached_input_tokens": 15000,
                    "output_tokens": 300,
                    "total_tokens": 18300
                }
            }
        }),
        json!({
            "timestamp": "2026-12-22T01:01:04Z",
            "type": "event_msg",
            "payload": {
                "type": "task_complete",
                "turn_id": "turn-2"
            }
        }),
    ]
}

#[test]
fn parses_multistep_turns_and_token_usage_records() {
    let dir = tempdir().unwrap();
    let source = dir
        .path()
        .join("2026/12/22/rollout-2026-12-22T01-00-00-codex-1111.jsonl");
    let records = two_turn_fixture("codex-1111", "/Users/dev/project");
    write_jsonl(&source, &records);

    let (summary, turns) = parse_codex_session(&source).unwrap();

    assert_eq!(summary.id, "codex-1111");
    assert_eq!(summary.harness, HarnessKind::Codex);
    assert_eq!(summary.cwd, "/Users/dev/project");
    assert_eq!(summary.turn_count, 2);
    assert_eq!(summary.title, "Inspect auth middleware");
    assert_eq!(summary.last_context_tokens, Some(18000));
    assert_eq!(summary.last_cache_read_tokens, Some(15000));
    assert_eq!(summary.updated_at, "2026-12-22T01:01:04Z");
    assert_eq!(summary.branch_parent_id, None);

    assert_eq!(turns.len(), 2);

    let t1 = &turns[0];
    assert_eq!(t1.index, 1);
    assert_eq!(t1.user_text, "Inspect auth middleware");
    assert_eq!(
        t1.assistant_markdown,
        "# Auth Review\n\nToken checks always return true."
    );
    assert_eq!(t1.headings, vec!["Auth Review"]);
    assert_eq!(t1.tool_calls.len(), 1);
    assert_eq!(t1.tool_calls[0].id, "call-1");
    assert_eq!(t1.tool_calls[0].name, "shell");
    assert_eq!(t1.tool_calls[0].input_summary, "cat src/auth.rs");
    assert_eq!(
        t1.tool_calls[0].output_summary.as_deref(),
        Some("pub fn check_token() -> bool { true }")
    );
    assert!(!t1.tool_calls[0].is_error);
    assert!(t1.assistant_blocks.iter().any(|b| matches!(
        b,
        AssistantBlock::Text { text, is_intermediate: true }
            if text == "Let me inspect the auth file."
    )));
    assert_eq!(t1.last_context_tokens, Some(12000));
    assert_eq!(t1.last_cache_read_tokens, Some(9000));
    assert_eq!(t1.total_output_tokens, Some(450));
    assert!(!t1.is_before_compaction);
    assert!(!t1.is_truncated);
    assert_eq!(t1.native_anchor_id, "turn-1");

    let t2 = &turns[1];
    assert_eq!(t2.index, 2);
    assert_eq!(t2.user_text, "Fix the bypass");
    assert_eq!(t2.headings, vec!["Fix Applied"]);
    assert_eq!(t2.last_context_tokens, Some(18000));
    assert_eq!(t2.last_cache_read_tokens, Some(15000));
    assert_eq!(t2.total_output_tokens, Some(300));
    assert_eq!(t2.native_anchor_id, "turn-2");
}

#[test]
fn fork_slices_through_target_turn_sets_parent_thread_id_and_cwd() {
    let dir = tempdir().unwrap();
    let sessions_root = dir.path().join("sessions");
    let source = sessions_root.join("2026/12/22/rollout-2026-12-22T01-00-00-old-id.jsonl");
    let records = two_turn_fixture("old-id", "/Users/dev/project");
    write_jsonl(&source, &records);
    let original_bytes = fs::read(&source).unwrap();

    let (_summary, turns) = parse_codex_session(&source).unwrap();
    let target_anchor = &turns[0].native_anchor_id;

    let forked = fork_codex_session(
        &source,
        &sessions_root,
        target_anchor,
        &[],
        Some("/tmp/wt/codex"),
    )
    .unwrap();

    // Source file is strictly read-only.
    assert_eq!(fs::read(&source).unwrap(), original_bytes);

    // Output path layout: <sessions_root>/YYYY/MM/DD/rollout-<ts>-<new_uuid>.jsonl
    assert!(forked.new_file_path.exists());
    let rel = forked.new_file_path.strip_prefix(&sessions_root).unwrap();
    let components: Vec<_> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    assert_eq!(components.len(), 4);
    assert_eq!(components[0].len(), 4);
    assert!(components[0].chars().all(|c| c.is_ascii_digit()));
    assert_eq!(components[1].len(), 2);
    assert!(components[1].chars().all(|c| c.is_ascii_digit()));
    assert_eq!(components[2].len(), 2);
    assert!(components[2].chars().all(|c| c.is_ascii_digit()));
    assert!(components[3].starts_with("rollout-"));
    assert!(components[3].ends_with(&format!("-{}.jsonl", forked.new_session_id)));
    assert_ne!(forked.new_session_id, "old-id");
    assert_eq!(forked.target_cwd, "/tmp/wt/codex");

    // No stray temp files left behind (source and fork may share today's YYYY/MM/DD dir).
    let stray_tmps: Vec<_> = fs::read_dir(forked.new_file_path.parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp."))
        .collect();
    assert!(stray_tmps.is_empty(), "leftover tmp files: {stray_tmps:?}");

    let forked_records = read_jsonl(&forked.new_file_path);
    let meta = &forked_records[0];
    assert_eq!(meta["type"], "session_meta");
    assert_eq!(meta["payload"]["id"], forked.new_session_id);
    assert_eq!(meta["payload"]["session_id"], forked.new_session_id);
    assert_eq!(meta["payload"]["parent_thread_id"], "old-id");
    assert_eq!(meta["payload"]["cwd"], "/tmp/wt/codex");
    assert_eq!(
        meta["payload"]["runtime_workspace_roots"],
        json!(["/tmp/wt/codex"])
    );

    // Every turn_context record has its cwd rewritten.
    let turn_contexts: Vec<&Value> = forked_records
        .iter()
        .filter(|r| r["type"] == "turn_context")
        .collect();
    assert_eq!(turn_contexts.len(), 1);
    assert_eq!(turn_contexts[0]["payload"]["cwd"], "/tmp/wt/codex");

    // Turn 2 is completely omitted.
    let raw_forked = fs::read_to_string(&forked.new_file_path).unwrap();
    assert!(!raw_forked.contains("Fix the bypass"));
    assert!(!raw_forked.contains("Validated signature."));

    let (forked_summary, forked_turns) = parse_codex_session(&forked.new_file_path).unwrap();
    assert_eq!(forked_summary.id, forked.new_session_id);
    assert_eq!(forked_summary.cwd, "/tmp/wt/codex");
    assert_eq!(forked_summary.branch_parent_id.as_deref(), Some("old-id"));
    assert_eq!(forked_turns.len(), 1);
}

#[test]
fn fork_prunes_post_compaction_middle_turn_and_blocks_pre_compaction_prune() {
    let dir = tempdir().unwrap();
    let sessions_root = dir.path().join("sessions");
    let source = sessions_root.join("2026/12/22/rollout-2026-12-22T02-00-00-comp-1.jsonl");
    let records = vec![
        json!({
            "timestamp": "2026-12-22T02:00:00Z",
            "type": "session_meta",
            "payload": {
                "id": "comp-1",
                "session_id": "comp-1",
                "cwd": "/repo"
            }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:01Z",
            "type": "turn_context",
            "payload": { "turn_id": "t1", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "id": "u1",
                "content": [{ "type": "input_text", "text": "Turn 1 pre-compaction" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:03Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "id": "a1",
                "content": [{ "type": "output_text", "text": "Answer 1" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:04Z",
            "type": "event_msg",
            "payload": { "type": "task_complete", "turn_id": "t1" }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:05Z",
            "type": "compacted",
            "payload": { "message": "Compacted earlier turns." }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:06Z",
            "type": "turn_context",
            "payload": { "turn_id": "t2", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:07Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "id": "u2",
                "content": [{ "type": "input_text", "text": "Turn 2 noisy middle" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:08Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "id": "a2",
                "content": [{ "type": "output_text", "text": "Answer 2" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:09Z",
            "type": "event_msg",
            "payload": { "type": "task_complete", "turn_id": "t2" }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:10Z",
            "type": "turn_context",
            "payload": { "turn_id": "t3", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:11Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "id": "u3",
                "content": [{ "type": "input_text", "text": "Turn 3 keep" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:12Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "id": "a3",
                "content": [{ "type": "output_text", "text": "Answer 3" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T02:00:13Z",
            "type": "event_msg",
            "payload": { "type": "task_complete", "turn_id": "t3" }
        }),
    ];
    write_jsonl(&source, &records);

    let (_summary, turns) = parse_codex_session(&source).unwrap();
    assert_eq!(turns.len(), 3);
    assert!(turns[0].is_before_compaction);
    assert!(!turns[1].is_before_compaction);
    assert!(!turns[2].is_before_compaction);

    let err = fork_codex_session(
        &source,
        &sessions_root,
        &turns[2].native_anchor_id,
        &[turns[0].id.clone()],
        None,
    )
    .unwrap_err();
    assert!(matches!(err, AdapterError::PreCompactionPruneBlocked { .. }));

    let forked = fork_codex_session(
        &source,
        &sessions_root,
        &turns[2].native_anchor_id,
        &[turns[1].id.clone()],
        None,
    )
    .unwrap();
    let (_fs, fturns) = parse_codex_session(&forked.new_file_path).unwrap();
    assert_eq!(fturns.len(), 2);
    assert_eq!(fturns[0].user_text, "Turn 1 pre-compaction");
    assert_eq!(fturns[1].user_text, "Turn 3 keep");
    let raw_forked = fs::read_to_string(&forked.new_file_path).unwrap();
    assert!(!raw_forked.contains("Turn 2 noisy middle"));
    assert!(!raw_forked.contains("\"turn_id\":\"t2\""));
}

#[test]
fn handles_partial_trailing_line_and_missing_task_complete_ids() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("rollout-partial.jsonl");
    let complete = [
        json!({
            "timestamp": "2026-12-22T03:00:00Z",
            "type": "session_meta",
            "payload": { "id": "p1", "cwd": "/work" }
        }),
        json!({
            "timestamp": "2026-12-22T03:00:01Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Hello" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T03:00:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "Hi there" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T03:00:03Z",
            "type": "event_msg",
            "payload": { "type": "task_complete" }
        }),
    ];
    let mut content = complete
        .iter()
        .map(|v| serde_json::to_string(v).unwrap() + "\n")
        .collect::<String>();
    content.push_str("{\"type\":\"response_item\",\"payload\":{\"partial\":");
    fs::write(&source, content).unwrap();

    let (summary, turns) = parse_codex_session(&source).unwrap();
    assert_eq!(summary.id, "p1");
    assert_eq!(summary.cwd, "/work");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].assistant_markdown, "Hi there");
    assert_eq!(turns[0].native_anchor_id, "line-3");
}

#[test]
fn unclosed_turn_does_not_absorb_next_turn_context_or_task_started() {
    let dir = tempdir().unwrap();
    let sessions_root = dir.path().join("sessions");
    let source = sessions_root.join("2026/12/22/rollout-unclosed.jsonl");
    let records = vec![
        json!({
            "timestamp": "2026-12-22T04:00:00Z",
            "type": "session_meta",
            "payload": {
                "id": "unclosed-1",
                "session_id": "unclosed-1",
                "cwd": "/repo"
            }
        }),
        json!({
            "timestamp": "2026-12-22T04:00:01Z",
            "type": "event_msg",
            "payload": { "type": "task_started", "turn_id": "t1" }
        }),
        json!({
            "timestamp": "2026-12-22T04:00:02Z",
            "type": "turn_context",
            "payload": { "turn_id": "t1", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-22T04:00:03Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "id": "u1",
                "content": [{ "type": "input_text", "text": "Interrupted turn 1" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T04:00:04Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "id": "a1",
                "content": [{ "type": "output_text", "text": "Partial answer 1" }]
            }
        }),
        // Turn 1 has no task_complete; Turn 2 starts directly.
        json!({
            "timestamp": "2026-12-22T04:01:00Z",
            "type": "event_msg",
            "payload": { "type": "task_started", "turn_id": "t2" }
        }),
        json!({
            "timestamp": "2026-12-22T04:01:01Z",
            "type": "turn_context",
            "payload": { "turn_id": "t2", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-22T04:01:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "id": "u2",
                "content": [{ "type": "input_text", "text": "Follow-up turn 2" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T04:01:03Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "id": "a2",
                "content": [{ "type": "output_text", "text": "Answer 2" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T04:01:04Z",
            "type": "event_msg",
            "payload": { "type": "task_complete", "turn_id": "t2" }
        }),
        json!({
            "timestamp": "2026-12-22T04:02:00Z",
            "type": "event_msg",
            "payload": { "type": "task_started", "turn_id": "t3" }
        }),
        json!({
            "timestamp": "2026-12-22T04:02:01Z",
            "type": "turn_context",
            "payload": { "turn_id": "t3", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-22T04:02:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "id": "u3",
                "content": [{ "type": "input_text", "text": "Turn 3" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T04:02:03Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "id": "a3",
                "content": [{ "type": "output_text", "text": "Answer 3" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T04:02:04Z",
            "type": "event_msg",
            "payload": { "type": "task_complete", "turn_id": "t3" }
        }),
    ];
    write_jsonl(&source, &records);

    let (_summary, turns) = parse_codex_session(&source).unwrap();
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0].id, "t1");
    assert_eq!(turns[0].native_anchor_id, "a1");
    assert_eq!(turns[1].id, "t2");
    assert_eq!(turns[1].native_anchor_id, "t2");
    assert_eq!(turns[2].id, "t3");
    assert_eq!(turns[2].native_anchor_id, "t3");

    // Forking at unclosed Turn 1 must omit Turn 2 (and Turn 3) completely.
    let forked_t1 = fork_codex_session(
        &source,
        &sessions_root,
        &turns[0].native_anchor_id,
        &[],
        None,
    )
    .unwrap();
    let raw_t1 = fs::read_to_string(&forked_t1.new_file_path).unwrap();
    assert!(!raw_t1.contains("Follow-up turn 2"));
    assert!(!raw_t1.contains("Answer 2"));
    assert!(!raw_t1.contains("\"turn_id\":\"t2\""));
    assert!(!raw_t1.contains("\"turn_id\":\"t3\""));
    let (_s1, t1_turns) = parse_codex_session(&forked_t1.new_file_path).unwrap();
    assert_eq!(t1_turns.len(), 1);
    assert_eq!(t1_turns[0].user_text, "Interrupted turn 1");

    // Pruning Turn 2 when forking at Turn 3 must also drop Turn 2's task_started/turn_context.
    let forked_prune_t2 = fork_codex_session(
        &source,
        &sessions_root,
        &turns[2].native_anchor_id,
        &[turns[1].id.clone()],
        None,
    )
    .unwrap();
    let raw_prune = fs::read_to_string(&forked_prune_t2.new_file_path).unwrap();
    assert!(!raw_prune.contains("\"turn_id\":\"t2\""));
    assert!(!raw_prune.contains("Follow-up turn 2"));
    let (_sp, prune_turns) = parse_codex_session(&forked_prune_t2.new_file_path).unwrap();
    assert_eq!(prune_turns.len(), 2);
    assert_eq!(prune_turns[0].user_text, "Interrupted turn 1");
    assert_eq!(prune_turns[1].user_text, "Turn 3");
}

#[test]
fn fork_rewrites_runtime_workspace_roots_on_worktree_fork() {
    let dir = tempdir().unwrap();
    let sessions_root = dir.path().join("sessions");
    let source = sessions_root.join("2026/12/22/rollout-2026-12-22T05-00-00-roots-1.jsonl");
    let records = vec![
        json!({
            "timestamp": "2026-12-22T05:00:00Z",
            "type": "session_meta",
            "payload": {
                "id": "roots-1",
                "session_id": "roots-1",
                "cwd": "/Users/dev/orig-repo",
                "runtime_workspace_roots": ["/Users/dev/orig-repo", "/Users/dev/other"]
            }
        }),
        json!({
            "timestamp": "2026-12-22T05:00:01Z",
            "type": "turn_context",
            "payload": { "turn_id": "t1", "cwd": "/Users/dev/orig-repo" }
        }),
        json!({
            "timestamp": "2026-12-22T05:00:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "id": "u1",
                "content": [{ "type": "input_text", "text": "Start" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T05:00:03Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "id": "a1",
                "content": [{ "type": "output_text", "text": "Done" }]
            }
        }),
    ];
    write_jsonl(&source, &records);

    let (_summary, turns) = parse_codex_session(&source).unwrap();
    let forked = fork_codex_session(
        &source,
        &sessions_root,
        &turns[0].native_anchor_id,
        &[],
        Some("/tmp/wt/isolated-codex"),
    )
    .unwrap();

    let forked_records = read_jsonl(&forked.new_file_path);
    assert_eq!(
        forked_records[0]["payload"]["runtime_workspace_roots"],
        json!(["/tmp/wt/isolated-codex"])
    );
    assert_eq!(forked_records[0]["payload"]["cwd"], "/tmp/wt/isolated-codex");
}

#[test]
fn fast_summary_skips_agents_md_preamble_and_labels_subagents() {
    let dir = tempdir().unwrap();
    let real_path = dir.path().join("rollout-real.jsonl");
    write_jsonl(
        &real_path,
        &[
            json!({
                "timestamp": "2026-12-22T01:00:00Z",
                "type": "session_meta",
                "payload": { "id": "codex-real", "cwd": "/Users/dev/SportsClub" }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "# AGENTS.md instructions for /Users/dev/SportsClub\n\n<INSTRUCTIONS>..." }]
                }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:02Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "看看现在的分支和PR状态" }]
                }
            }),
        ],
    );

    let summary = parse_codex_summary_fast(&real_path).unwrap();
    assert_eq!(summary.title, "看看现在的分支和PR状态");

    let sub_path = dir.path().join("rollout-subagent.jsonl");
    write_jsonl(
        &sub_path,
        &[
            json!({
                "timestamp": "2026-12-22T01:00:00Z",
                "type": "session_meta",
                "payload": {
                    "id": "codex-sub",
                    "cwd": "/Users/dev/SportsClub",
                    "source": {
                        "subagent": {
                            "thread_spawn": {
                                "agent_nickname": "Pasteur",
                                "agent_path": "/root/language_world_review"
                            }
                        }
                    }
                }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "# AGENTS.md instructions for /Users/dev/SportsClub" }]
                }
            }),
        ],
    );
    let sub_summary = parse_codex_summary_fast(&sub_path).unwrap();
    assert_eq!(sub_summary.title, "[Subagent · Pasteur] language_world_review");
}

#[test]
fn subagent_uses_own_id_not_parent_session_id_and_extracts_image_tags() {
    let dir = tempdir().unwrap();
    let path = dir
        .path()
        .join("rollout-2026-12-22T00-00-00-01a27e0a-1590-7b32-a37f-141eec12b84e.jsonl");
    write_jsonl(
        &path,
        &[
            json!({
                "timestamp": "2026-12-22T01:00:00Z",
                "type": "session_meta",
                "payload": {
                    "id": "01a27e0a-1590-7b32-a37f-141eec12b84e",
                    "session_id": "01a278eb-95d3-7ee2-af0a-805ac2ad95b1",
                    "cwd": "/Users/dev/SportsClub"
                }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{
                        "type": "input_text",
                        "text": "<image name=[Image #1] path=\"/var/folders/tmp/shot-1.png\">\n</image>\n\n<image name=[Image #2] path=\"/var/folders/tmp/shot-2.jpg\"></image>\n\n还是有几个问题，[Image #1] 为什么不一样？"
                    }]
                }
            }),
        ],
    );

    assert_eq!(
        extract_codex_uuid_from_path(&path),
        Some("01a27e0a-1590-7b32-a37f-141eec12b84e")
    );

    let fast = parse_codex_summary_fast(&path).unwrap();
    assert_eq!(fast.id, "01a27e0a-1590-7b32-a37f-141eec12b84e");
    assert_eq!(fast.title, "还是有几个问题，[Image #1] 为什么不一样？");

    let indexed = parse_codex_indexed(&path).unwrap();
    assert_eq!(indexed.summary.id, "01a27e0a-1590-7b32-a37f-141eec12b84e");
    assert_eq!(indexed.turns.len(), 1);
    assert_eq!(
        indexed.turns[0].user_text,
        "还是有几个问题，[Image #1] 为什么不一样？"
    );
    assert_eq!(
        indexed.turns[0].user_images,
        vec!["/var/folders/tmp/shot-1.png", "/var/folders/tmp/shot-2.jpg"]
    );

    let (full_summary, full_turns) = parse_codex_session(&path).unwrap();
    assert_eq!(full_summary.id, "01a27e0a-1590-7b32-a37f-141eec12b84e");
    assert_eq!(full_turns[0].user_images, indexed.turns[0].user_images);
}

#[test]
fn filters_system_preambles_and_formats_question_replies() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("rollout-preamble-filter.jsonl");
    write_jsonl(
        &path,
        &[
            json!({
                "timestamp": "2026-12-22T01:00:00Z",
                "type": "session_meta",
                "payload": { "id": "codex-clean", "cwd": "/Users/dev/SportsClub" }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "# AGENTS.md instructions for /Users/dev/SportsClub" }]
                }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:02Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "<environment_context>\n<cwd>/Users/dev/SportsClub</cwd>\n</environment_context>" }]
                }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:03Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "检查分支状态" }]
                }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:04Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": "Checking branch..." }]
                }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:05Z",
                "type": "event_msg",
                "payload": { "type": "task_started", "turn_id": "daemon-rec" }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:06Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "<codex_internal_context source=\"daemon_recovery\">Continue work</codex_internal_context>" }]
                }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:07Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": "Recovered and finished." }]
                }
            }),
            json!({
                "timestamp": "2026-12-22T01:00:08Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{
                        "type": "input_text",
                        "text": "<send_user_message_question_reply>\n[{\"answer\":\"只做本地验收\",\"question\":\"是否允许 CI?\"}]\n</send_user_message_question_reply>"
                    }]
                }
            }),
        ],
    );

    let fast = parse_codex_summary_fast(&path).unwrap();
    assert_eq!(fast.turn_count, 2);
    assert_eq!(fast.title, "检查分支状态");

    let indexed = parse_codex_indexed(&path).unwrap();
    assert_eq!(indexed.turns.len(), 2);
    assert_eq!(indexed.turns[0].user_text, "检查分支状态");
    assert!(indexed.turns[0].assistant_markdown.contains("Recovered and finished."));
    assert_eq!(indexed.turns[1].user_text, "只做本地验收");

    let (_s, full_turns) = parse_codex_session(&path).unwrap();
    assert_eq!(full_turns.len(), 2);
    assert_eq!(full_turns[0].user_text, "检查分支状态");
    assert!(full_turns[0].assistant_markdown.contains("Recovered and finished."));
    assert_eq!(full_turns[1].user_text, "只做本地验收");
}

#[test]
fn preserves_post_compaction_output_during_mid_turn_compaction() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("rollout-mid-turn-compact.jsonl");

    let pre_compact = vec![
        json!({
            "timestamp": "2026-12-25T01:00:00Z",
            "type": "session_meta",
            "payload": { "id": "mid-compact-1", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-25T01:00:01Z",
            "type": "event_msg",
            "payload": { "type": "task_started", "turn_id": "t1" }
        }),
        json!({
            "timestamp": "2026-12-25T01:00:02Z",
            "type": "turn_context",
            "payload": { "turn_id": "t1", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-25T01:00:03Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Continue planning" }]
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:00:04Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "Pre-compaction commentary" }]
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:00:05Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "call_id": "c1",
                "name": "exec_command",
                "input": { "command": "ls" }
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:00:06Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "c1",
                "output": "ok"
            }
        }),
    ];

    let post_compact = vec![
        json!({
            "timestamp": "2026-12-25T01:01:00Z",
            "type": "compacted",
            "payload": {
                "message": "",
                "replacement_history": [{ "type": "message", "role": "assistant", "content": "summary" }]
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:01:01Z",
            "type": "world_state",
            "payload": {}
        }),
        json!({
            "timestamp": "2026-12-25T01:01:02Z",
            "type": "turn_context",
            "payload": { "turn_id": "t1", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-25T01:01:03Z",
            "type": "event_msg",
            "payload": { "type": "thread_settings_applied" }
        }),
        json!({
            "timestamp": "2026-12-25T01:01:04Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "call_id": "c2",
                "name": "exec_command",
                "input": { "command": "git status" }
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:01:05Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "c2",
                "output": "clean"
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:01:06Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "Post-compaction commentary" }]
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:01:07Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call",
                "call_id": "c3",
                "name": "exec_command",
                "input": { "command": "cargo test" }
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:01:08Z",
            "type": "response_item",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "c3",
                "output": "passed"
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:01:09Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "Final answer after compaction" }]
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:01:10Z",
            "type": "event_msg",
            "payload": { "type": "task_complete", "turn_id": "t1" }
        }),
        json!({
            "timestamp": "2026-12-25T01:02:00Z",
            "type": "event_msg",
            "payload": { "type": "task_started", "turn_id": "t2" }
        }),
        json!({
            "timestamp": "2026-12-25T01:02:01Z",
            "type": "turn_context",
            "payload": { "turn_id": "t2", "cwd": "/repo" }
        }),
        json!({
            "timestamp": "2026-12-25T01:02:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Next question" }]
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:02:03Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "Next answer" }]
            }
        }),
        json!({
            "timestamp": "2026-12-25T01:02:04Z",
            "type": "event_msg",
            "payload": { "type": "task_complete", "turn_id": "t2" }
        }),
    ];

    // First write pre-compaction records and index incrementally, then append post-compaction records.
    write_jsonl(&path, &pre_compact);
    let partial = parse_codex_indexed(&path).unwrap();
    assert_eq!(partial.turns.len(), 1);

    let mut all_records = pre_compact;
    all_records.extend(post_compact);
    write_jsonl(&path, &all_records);

    let incremental = parse_codex_indexed_incremental(&path, Some(&partial)).unwrap();
    let fresh = parse_codex_indexed(&path).unwrap();
    let (_summary, dom_turns) = parse_codex_session(&path).unwrap();

    for (label, turns) in [
        ("incremental", &incremental.turns),
        ("fresh_indexed", &fresh.turns),
        ("dom", &dom_turns),
    ] {
        assert_eq!(turns.len(), 2, "{label}: expected 2 turns");
        let t1 = &turns[0];
        assert_eq!(t1.id, "t1", "{label}");
        assert!(t1.is_before_compaction, "{label}: t1 precedes compaction");
        assert_eq!(
            t1.assistant_markdown, "Final answer after compaction",
            "{label}: post-compaction final answer must be preserved"
        );
        assert_eq!(t1.tool_call_count, 3, "{label}: all 3 tool calls across compaction");
        let texts: Vec<(&str, bool)> = t1
            .assistant_blocks
            .iter()
            .filter_map(|b| match b {
                AssistantBlock::Text {
                    text,
                    is_intermediate,
                } => Some((text.as_str(), *is_intermediate)),
                _ => None,
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                ("Pre-compaction commentary", true),
                ("Post-compaction commentary", true),
                ("Final answer after compaction", false),
            ],
            "{label}: commentary and final answer across compaction"
        );

        let t2 = &turns[1];
        assert_eq!(t2.id, "t2", "{label}");
        assert!(!t2.is_before_compaction, "{label}: t2 is post-compaction");
        assert_eq!(t2.assistant_markdown, "Next answer", "{label}");
    }

    let (b_start, b_end) = fresh.turn_byte_ranges[0];
    let steps = parse_codex_turn_steps(&path, "t1", b_start, b_end).unwrap();
    assert_eq!(steps.tool_calls.len(), 3);
}
