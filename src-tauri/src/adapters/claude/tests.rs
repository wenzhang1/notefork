use std::fs;

use serde_json::{json, Value};
use tempfile::tempdir;

use super::*;
use std::path::Path;
use crate::adapters::{atomic_write, extract_headings, parse_complete_lines, AdapterError};
use crate::models::{AssistantBlock, HarnessKind};

fn write_jsonl(path: &Path, records: &[Value]) {
    let mut content = String::new();
    for rec in records {
        content.push_str(&serde_json::to_string(rec).unwrap());
        content.push('\n');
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

fn user_text_record(
    uuid: &str,
    parent_uuid: Option<&str>,
    session_id: &str,
    cwd: &str,
    ts: &str,
    text: &str,
) -> Value {
    json!({
        "type": "user",
        "uuid": uuid,
        "parentUuid": parent_uuid,
        "sessionId": session_id,
        "cwd": cwd,
        "timestamp": ts,
        "isSidechain": false,
        "message": {
            "role": "user",
            "content": text
        }
    })
}

fn assistant_record(
    uuid: &str,
    parent_uuid: &str,
    session_id: &str,
    cwd: &str,
    ts: &str,
    content: Value,
    usage: Option<Value>,
) -> Value {
    let mut message = json!({
        "role": "assistant",
        "content": content
    });
    if let Some(u) = usage {
        message["usage"] = u;
    }
    json!({
        "type": "assistant",
        "uuid": uuid,
        "parentUuid": parent_uuid,
        "sessionId": session_id,
        "cwd": cwd,
        "timestamp": ts,
        "isSidechain": false,
        "message": message
    })
}

fn last_prompt_record(session_id: &str, leaf_uuid: &str, cwd: &str, prompt: &str) -> Value {
    json!({
        "type": "last-prompt",
        "sessionId": session_id,
        "leafUuid": leaf_uuid,
        "cwd": cwd,
        "lastPrompt": prompt
    })
}

fn three_turn_compacted_fixture(session_id: &str, cwd: &str) -> Vec<Value> {
    vec![
        user_text_record("u1", None, session_id, cwd, "2026-12-22T01:00:00Z", "Analyze auth"),
        assistant_record(
            "a1",
            "u1",
            session_id,
            cwd,
            "2026-12-22T01:00:05Z",
            json!([{ "type": "text", "text": "# Auth Overview\nInitial analysis." }]),
            Some(json!({
                "input_tokens": 100,
                "cache_creation_input_tokens": 200,
                "cache_read_input_tokens": 300,
                "output_tokens": 50
            })),
        ),
        json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "cb1",
            "parentUuid": "a1",
            "sessionId": session_id,
            "cwd": cwd,
            "timestamp": "2026-12-22T01:01:00Z",
            "isSidechain": false
        }),
        user_text_record(
            "u2",
            Some("cb1"),
            session_id,
            cwd,
            "2026-12-22T01:02:00Z",
            "Draft middleware",
        ),
        assistant_record(
            "a2",
            "u2",
            session_id,
            cwd,
            "2026-12-22T01:02:10Z",
            json!([{ "type": "text", "text": "## Middleware\nUse bearer token." }]),
            Some(json!({
                "input_tokens": 400,
                "cache_creation_input_tokens": 100,
                "cache_read_input_tokens": 500,
                "output_tokens": 80
            })),
        ),
        user_text_record(
            "u3",
            Some("a2"),
            session_id,
            cwd,
            "2026-12-22T01:03:00Z",
            "Finalize plan",
        ),
        assistant_record(
            "a3",
            "u3",
            session_id,
            cwd,
            "2026-12-22T01:03:10Z",
            json!([{ "type": "text", "text": "## Final Plan\nShip it." }]),
            Some(json!({
                "input_tokens": 600,
                "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 900,
                "output_tokens": 120
            })),
        ),
        last_prompt_record(session_id, "a3", cwd, "Finalize plan"),
    ]
}

#[test]
fn parses_multistep_tool_loop_and_resolves_active_rewind_leaf() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("sess-1.jsonl");
    let sid = "sess-1";
    let cwd = "/Users/dev/project";

    let records = vec![
        user_text_record(
            "u1",
            None,
            sid,
            cwd,
            "2026-12-22T01:00:00Z",
            "Inspect auth module",
        ),
        // Meta user record should NOT start a new turn.
        json!({
            "type": "user",
            "uuid": "u1-meta",
            "parentUuid": "u1",
            "sessionId": sid,
            "cwd": cwd,
            "timestamp": "2026-12-22T01:00:01Z",
            "isSidechain": false,
            "isMeta": true,
            "message": {
                "role": "user",
                "content": "system meta note"
            }
        }),
        assistant_record(
            "a1-step1",
            "u1-meta",
            sid,
            cwd,
            "2026-12-22T01:00:02Z",
            json!([
                { "type": "thinking", "thinking": "Let me inspect the auth file first." },
                { "type": "text", "text": "Checking the auth handler." },
                { "type": "tool_use", "id": "tu-1", "name": "Read", "input": { "file_path": "src/auth.rs" } }
            ]),
            Some(json!({
                "input_tokens": 500,
                "cache_creation_input_tokens": 1000,
                "cache_read_input_tokens": 200,
                "output_tokens": 40
            })),
        ),
        // Tool result user record should NOT start a new turn.
        json!({
            "type": "user",
            "uuid": "u1-tr",
            "parentUuid": "a1-step1",
            "sessionId": sid,
            "cwd": cwd,
            "timestamp": "2026-12-22T01:00:03Z",
            "isSidechain": false,
            "message": {
                "role": "user",
                "content": [
                    {
                        "type": "tool_result",
                        "tool_use_id": "tu-1",
                        "content": "pub fn verify() -> bool { true }",
                        "is_error": false
                    }
                ]
            }
        }),
        // Abandoned /rewind sibling leaf branching off u1-tr — NOT pointed to by last-prompt.
        assistant_record(
            "a1-abandoned",
            "u1-tr",
            sid,
            cwd,
            "2026-12-22T01:00:04Z",
            json!([{ "type": "text", "text": "# Abandoned\nWrong branch." }]),
            Some(json!({
                "input_tokens": 9999,
                "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 0,
                "output_tokens": 999
            })),
        ),
        // Active leaf pointed to by last-prompt.leafUuid.
        assistant_record(
            "a1-final",
            "u1-tr",
            sid,
            cwd,
            "2026-12-22T01:00:05Z",
            json!([{ "type": "text", "text": "# Findings\n## Summary\nAuth always returns true.\n### Next Steps\nAdd token checks." }]),
            Some(json!({
                "input_tokens": 1200,
                "cache_creation_input_tokens": 300,
                "cache_read_input_tokens": 4500,
                "output_tokens": 160
            })),
        ),
        last_prompt_record(sid, "a1-final", cwd, "Inspect auth module"),
    ];

    write_jsonl(&file, &records);

    let (summary, turns) = parse_claude_session(&file).unwrap();
    assert_eq!(summary.id, sid);
    assert_eq!(summary.harness, HarnessKind::Claude);
    assert_eq!(summary.cwd, cwd);
    assert_eq!(summary.turn_count, 1);
    assert_eq!(summary.last_context_tokens, Some(1200 + 300 + 4500));
    assert_eq!(summary.last_cache_read_tokens, Some(4500));

    assert_eq!(turns.len(), 1);
    let turn = &turns[0];
    assert_eq!(turn.id, "u1");
    assert_eq!(turn.native_anchor_id, "a1-final");
    assert_eq!(turn.user_text, "Inspect auth module");
    assert_eq!(turn.tool_calls.len(), 1);
    assert_eq!(turn.tool_calls[0].id, "tu-1");
    assert_eq!(turn.tool_calls[0].name, "Read");
    assert_eq!(
        turn.tool_calls[0].output_summary.as_deref(),
        Some("pub fn verify() -> bool { true }")
    );
    assert!(!turn.tool_calls[0].is_error);
    assert!(!turn.assistant_markdown.contains("Abandoned"));
    assert!(turn.assistant_markdown.contains("Auth always returns true."));
    assert_eq!(
        turn.thinking.as_deref(),
        Some("Let me inspect the auth file first.")
    );

    let has_intermediate_prose = turn.assistant_blocks.iter().any(|b| match b {
        AssistantBlock::Text {
            text,
            is_intermediate,
        } => text == "Checking the auth handler." && *is_intermediate,
        _ => false,
    });
    assert!(
        has_intermediate_prose,
        "expected intermediate narrative prose in assistant_blocks: {:?}",
        turn.assistant_blocks
    );

    assert_eq!(turn.last_context_tokens, Some(1200 + 300 + 4500));
    assert_eq!(turn.last_cache_read_tokens, Some(4500));
    assert_eq!(turn.total_output_tokens, Some(40 + 160));
    assert_eq!(turn.headings, vec!["Findings", "Summary", "Next Steps"]);
}

#[test]
fn parses_records_appended_after_last_prompt_checkpoint() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("live.jsonl");
    let sid = "sess-live";
    let cwd = "/Users/dev/project";

    let records = vec![
        user_text_record("u1", None, sid, cwd, "2026-12-24T04:00:00Z", "Fix the parser"),
        assistant_record(
            "a1-step1",
            "u1",
            sid,
            cwd,
            "2026-12-24T04:00:05Z",
            json!([
                { "type": "thinking", "thinking": "Inspecting parser." },
                { "type": "tool_use", "id": "tu-1", "name": "Edit", "input": { "file_path": "src/parser.rs" } }
            ]),
            Some(json!({
                "input_tokens": 1000,
                "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 500,
                "output_tokens": 30
            })),
        ),
        json!({
            "type": "user",
            "uuid": "u1-tr",
            "parentUuid": "a1-step1",
            "sessionId": sid,
            "cwd": cwd,
            "timestamp": "2026-12-24T04:00:06Z",
            "isSidechain": false,
            "message": {
                "role": "user",
                "content": [
                    {
                        "type": "tool_result",
                        "tool_use_id": "tu-1",
                        "content": "ok",
                        "is_error": false
                    }
                ]
            }
        }),
        // Checkpoint written mid-turn, before the final response streamed in.
        last_prompt_record(sid, "u1-tr", cwd, "Fix the parser"),
        // Records appended after the checkpoint continue the same branch.
        assistant_record(
            "a1-final",
            "u1-tr",
            sid,
            cwd,
            "2026-12-24T04:00:10Z",
            json!([{ "type": "text", "text": "Parser fixed and verified." }]),
            Some(json!({
                "input_tokens": 1200,
                "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 800,
                "output_tokens": 60
            })),
        ),
    ];

    write_jsonl(&file, &records);
    let (summary, turns) = parse_claude_session(&file).unwrap();
    assert_eq!(summary.turn_count, 1);
    assert_eq!(turns.len(), 1);
    let turn = &turns[0];
    assert_eq!(turn.id, "u1");
    assert!(
        turn.assistant_markdown.contains("Parser fixed and verified."),
        "assistant text appended after last-prompt must be included: {:?}",
        turn.assistant_markdown
    );
    assert_eq!(turn.native_anchor_id, "a1-final");
    assert_eq!(turn.tool_calls.len(), 1);
    assert_eq!(turn.tool_calls[0].id, "tu-1");
    assert_eq!(turn.total_output_tokens, Some(30 + 60));
    assert_eq!(turn.last_context_tokens, Some(1200 + 800));
}

#[test]
fn keeps_last_prompt_leaf_when_abandoned_branch_appended_later() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("rewind.jsonl");
    let sid = "sess-rewind";
    let cwd = "/Users/dev/project";

    let records = vec![
        user_text_record("u1", None, sid, cwd, "2026-12-24T04:00:00Z", "Inspect"),
        assistant_record(
            "a1",
            "u1",
            sid,
            cwd,
            "2026-12-24T04:00:05Z",
            json!([{ "type": "text", "text": "Active answer." }]),
            None,
        ),
        last_prompt_record(sid, "a1", cwd, "Inspect"),
        // Abandoned sibling branch appended after the checkpoint.
        assistant_record(
            "a1-abandoned",
            "u1",
            sid,
            cwd,
            "2026-12-24T04:00:06Z",
            json!([{ "type": "text", "text": "Abandoned answer." }]),
            None,
        ),
    ];

    write_jsonl(&file, &records);
    let (_summary, turns) = parse_claude_session(&file).unwrap();
    assert_eq!(turns.len(), 1);
    let turn = &turns[0];
    assert!(turn.assistant_markdown.contains("Active answer."));
    assert!(!turn.assistant_markdown.contains("Abandoned answer."));
    assert_eq!(turn.native_anchor_id, "a1");
}

#[test]
fn detects_compaction_boundary_and_blocks_pre_compaction_prune() {
    let dir = tempdir().unwrap();
    let projects_root = dir.path().join("projects");
    let source = dir.path().join("compacted.jsonl");
    write_jsonl(&source, &three_turn_compacted_fixture("sess-c", "/tmp/repo"));

    let (_summary, turns) = parse_claude_session(&source).unwrap();
    assert_eq!(turns.len(), 3);
    assert!(turns[0].is_before_compaction);
    assert!(!turns[1].is_before_compaction);
    assert!(!turns[2].is_before_compaction);

    let err = fork_claude_session(&source, &projects_root, "a3", &[turns[0].id.clone()], None)
        .expect_err("pruning pre-compaction turn must fail");
    assert!(
        matches!(err, AdapterError::PreCompactionPruneBlocked { .. }),
        "unexpected error: {err:?}"
    );
}

#[test]
fn fork_preserves_prefix_rewrites_session_id_and_worktree_cwd_atomically() {
    let dir = tempdir().unwrap();
    let projects_root = dir.path().join("projects");
    let source = dir.path().join("source.jsonl");
    write_jsonl(&source, &three_turn_compacted_fixture("sess-orig", "/tmp/repo"));
    let original_bytes = fs::read(&source).unwrap();

    let result = fork_claude_session(
        &source,
        &projects_root,
        "a2",
        &[],
        Some("/tmp/wt/repo"),
    )
    .unwrap();

    // Source file must remain completely untouched.
    assert_eq!(fs::read(&source).unwrap(), original_bytes);

    let expected_path = projects_root
        .join("-tmp-wt-repo")
        .join(format!("{}.jsonl", result.new_session_id));
    assert_eq!(result.new_file_path, expected_path);
    assert_eq!(result.target_cwd, "/tmp/wt/repo");
    assert!(expected_path.exists());
    assert_ne!(result.new_session_id, "sess-orig");

    // No stray temp files left behind.
    let dir_entries: Vec<_> = fs::read_dir(expected_path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(dir_entries.len(), 1);

    let forked_records = read_jsonl(&expected_path);
    assert!(
        forked_records
            .iter()
            .all(|r| r.get("uuid").and_then(Value::as_str) != Some("u3")
                && r.get("uuid").and_then(Value::as_str) != Some("a3")),
        "Turn 3 must be absent from fork"
    );

    let last_prompt = forked_records
        .iter()
        .rev()
        .find(|r| r.get("type").and_then(Value::as_str) == Some("last-prompt"))
        .expect("fork must contain last-prompt");
    assert_eq!(last_prompt.get("leafUuid").and_then(Value::as_str), Some("a2"));

    for rec in &forked_records {
        if let Some(sid) = rec.get("sessionId").and_then(Value::as_str) {
            assert_eq!(sid, result.new_session_id);
        }
        if let Some(cwd) = rec.get("cwd").and_then(Value::as_str) {
            assert_eq!(cwd, "/tmp/wt/repo");
        }
    }
}

#[test]
fn fork_prunes_post_compaction_middle_turn_and_relinks_parent_uuid() {
    let dir = tempdir().unwrap();
    let projects_root = dir.path().join("projects");
    let source = dir.path().join("source.jsonl");
    write_jsonl(&source, &three_turn_compacted_fixture("sess-p", "/tmp/repo"));

    let result =
        fork_claude_session(&source, &projects_root, "a3", &["u2".to_string()], None).unwrap();

    let forked_records = read_jsonl(&result.new_file_path);
    let by_uuid: std::collections::HashMap<&str, &Value> = forked_records
        .iter()
        .filter_map(|r| r.get("uuid").and_then(Value::as_str).map(|u| (u, r)))
        .collect();

    assert!(!by_uuid.contains_key("u2"));
    assert!(!by_uuid.contains_key("a2"));
    assert!(by_uuid.contains_key("u3"));

    // Walk parentUuid from u3 and verify it chains cleanly back to Turn 1's leaf ("a1").
    let mut cur = by_uuid["u3"].get("parentUuid").and_then(Value::as_str);
    let mut visited = Vec::new();
    while let Some(u) = cur {
        visited.push(u);
        if u == "a1" {
            break;
        }
        cur = by_uuid
            .get(u)
            .and_then(|r| r.get("parentUuid").and_then(Value::as_str));
    }
    assert_eq!(
        visited.last().copied(),
        Some("a1"),
        "expected u3 parentUuid chain to reach a1, got {visited:?}"
    );

    let (_summary, turns) = parse_claude_session(&result.new_file_path).unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].id, "u1");
    assert!(turns[0].is_before_compaction);
    assert_eq!(turns[1].id, "u3");
    assert!(!turns[1].is_before_compaction);
}

#[test]
fn handles_partial_trailing_jsonl_line_gracefully() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("partial.jsonl");

    let complete_1 = serde_json::to_string(&user_text_record(
        "u1",
        None,
        "sess-partial",
        "/tmp/repo",
        "2026-12-22T01:00:00Z",
        "Hello",
    ))
    .unwrap();
    let complete_2 = serde_json::to_string(&assistant_record(
        "a1",
        "u1",
        "sess-partial",
        "/tmp/repo",
        "2026-12-22T01:00:05Z",
        json!([{ "type": "text", "text": "Hi there!" }]),
        None,
    ))
    .unwrap();
    let complete_part = format!("{complete_1}\n{complete_2}\n");
    let mut bytes = complete_part.as_bytes().to_vec();
    // Append mid-JSON partial write including split multi-byte UTF-8 sequence.
    bytes.extend_from_slice(b"{\"type\":\"user\",\"text\":\"\xF0\x9F");
    fs::write(&file, &bytes).unwrap();

    let (lines, consumed) = parse_complete_lines(&bytes);
    assert_eq!(lines.len(), 2);
    assert_eq!(consumed, complete_part.len());
    assert!(consumed < bytes.len());

    let (summary, turns) = parse_claude_session(&file).unwrap();
    assert_eq!(summary.id, "sess-partial");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].assistant_markdown, "Hi there!");
}

#[test]
fn extracts_h1_to_h3_headings_ignoring_code_fences_and_h4() {
    let md = "\
# Title
Regular text #not-a-heading
```md
# Inside Fence
## Also Inside Fence
```
## Section Two ##
### Sub Section
#### Ignored H4
~~~
### Inside Tilde Fence
~~~
";
    assert_eq!(
        extract_headings(md),
        vec!["Title", "Section Two", "Sub Section"]
    );
}

#[test]
fn encode_cwd_replaces_slashes_with_hyphens() {
    assert_eq!(encode_cwd("/Users/dev/my/repo"), "-Users-dev-my-repo");
}

#[test]
fn atomic_write_creates_target_without_leftover_temp_files() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("nested").join("out.jsonl");
    atomic_write(&target, b"{\"ok\":true}\n").unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"{\"ok\":true}\n");
    let entries: Vec<_> = fs::read_dir(target.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["out.jsonl"]);
}

#[test]
fn prefers_custom_and_ai_title_and_extracts_inline_user_images() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("claude-titled.jsonl");
    let records = vec![
        json!({
            "type": "user",
            "uuid": "u1",
            "parentUuid": null,
            "sessionId": "sess-titled",
            "cwd": "/Users/dev/SportsClub",
            "timestamp": "2026-12-22T01:00:00Z",
            "message": {
                "role": "user",
                "content": [
                    { "type": "text", "text": "Read .agent-handoff/latest.md and continue" },
                    {
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": "image/png",
                            "data": "iVBORw0KGgo="
                        }
                    }
                ]
            }
        }),
        assistant_record(
            "a1",
            "u1",
            "sess-titled",
            "/Users/dev/SportsClub",
            "2026-12-22T01:00:05Z",
            json!([{ "type": "text", "text": "Done reading." }]),
            None,
        ),
        json!({
            "type": "ai-title",
            "aiTitle": "PR #138 handoff progress",
            "sessionId": "sess-titled"
        }),
    ];
    write_jsonl(&file, &records);

    let fast = parse_claude_summary_fast(&file).unwrap();
    assert_eq!(fast.title, "PR #138 handoff progress");

    let (summary, turns) = parse_claude_session(&file).unwrap();
    assert_eq!(summary.title, "PR #138 handoff progress");
    assert_eq!(
        turns[0].user_images,
        vec!["data:image/png;base64,iVBORw0KGgo="]
    );

    // custom-title takes precedence over ai-title
    let mut with_custom = records;
    with_custom.push(json!({
        "type": "custom-title",
        "customTitle": "My Renamed Session",
        "sessionId": "sess-titled"
    }));
    write_jsonl(&file, &with_custom);
    assert_eq!(
        parse_claude_summary_fast(&file).unwrap().title,
        "My Renamed Session"
    );
    assert_eq!(
        parse_claude_session(&file).unwrap().0.title,
        "My Renamed Session"
    );
}

#[test]
fn folds_task_notifications_compact_summaries_and_cleans_slash_commands() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("claude-synthetic.jsonl");
    let records = vec![
        user_text_record(
            "u1",
            None,
            "sess-syn",
            "/Users/dev/repo",
            "2026-12-22T01:00:00Z",
            "Run background review tasks",
        ),
        assistant_record(
            "a1",
            "u1",
            "sess-syn",
            "/Users/dev/repo",
            "2026-12-22T01:00:02Z",
            json!([{ "type": "text", "text": "Dispatched background agent." }]),
            None,
        ),
        json!({
            "type": "user",
            "uuid": "tn1",
            "parentUuid": "a1",
            "sessionId": "sess-syn",
            "cwd": "/Users/dev/repo",
            "timestamp": "2026-12-22T01:01:00Z",
            "origin": { "kind": "task-notification", "producer": "session-task" },
            "message": {
                "role": "user",
                "content": "<task-notification>\n<task-id>a70faad</task-id>\n<status>failed</status>\n<summary>Agent \"Review R06-2 Task 9\" failed: HTTP 429</summary>\n</task-notification>"
            }
        }),
        assistant_record(
            "a2",
            "tn1",
            "sess-syn",
            "/Users/dev/repo",
            "2026-12-22T01:01:05Z",
            json!([{ "type": "text", "text": "The background reviewer hit rate limit." }]),
            None,
        ),
        json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "cb1",
            "parentUuid": "a2",
            "sessionId": "sess-syn",
            "cwd": "/Users/dev/repo",
            "timestamp": "2026-12-22T01:02:00Z"
        }),
        json!({
            "type": "user",
            "uuid": "cs1",
            "parentUuid": "cb1",
            "sessionId": "sess-syn",
            "cwd": "/Users/dev/repo",
            "timestamp": "2026-12-22T01:02:01Z",
            "isCompactSummary": true,
            "message": {
                "role": "user",
                "content": "This session is being continued from a previous conversation..."
            }
        }),
        user_text_record(
            "u2",
            Some("cs1"),
            "sess-syn",
            "/Users/dev/repo",
            "2026-12-22T01:03:00Z",
            "<command-name>/statusline</command-name>\n<command-message>statusline</command-message>\n<command-args></command-args>",
        ),
        json!({
            "type": "user",
            "uuid": "lc1",
            "parentUuid": "u2",
            "sessionId": "sess-syn",
            "cwd": "/Users/dev/repo",
            "timestamp": "2026-12-22T01:03:01Z",
            "message": {
                "role": "user",
                "content": "<local-command-stdout>Statusline updated.</local-command-stdout>"
            }
        }),
        assistant_record(
            "a3",
            "lc1",
            "sess-syn",
            "/Users/dev/repo",
            "2026-12-22T01:03:02Z",
            json!([{ "type": "text", "text": "Done." }]),
            None,
        ),
    ];
    write_jsonl(&file, &records);

    let fast = parse_claude_summary_fast(&file).unwrap();
    assert_eq!(fast.turn_count, 2);
    assert_eq!(fast.title, "Run background review tasks");

    let (summary, turns) = parse_claude_session(&file).unwrap();
    assert_eq!(summary.turn_count, 2);
    assert_eq!(turns.len(), 2);

    // Turn 1 absorbed the task-notification as a collapsed step and kept the follow-up answer
    assert_eq!(turns[0].user_text, "Run background review tasks");
    assert!(turns[0].is_before_compaction);
    assert_eq!(turns[0].tool_calls.len(), 1);
    assert_eq!(turns[0].tool_calls[0].name, "task-notification");
    assert!(turns[0].tool_calls[0].is_error);
    assert!(turns[0].tool_calls[0].input_summary.contains("Review R06-2 Task 9"));
    assert_eq!(
        turns[0].assistant_markdown,
        "The background reviewer hit rate limit."
    );

    // Turn 2 is the cleaned slash command (with local-command-stdout folded as a step)
    assert_eq!(turns[1].user_text, "/statusline");
    assert!(!turns[1].is_before_compaction);
    assert_eq!(turns[1].tool_calls.len(), 1);
    assert_eq!(turns[1].tool_calls[0].name, "local-command");
    assert_eq!(turns[1].tool_calls[0].input_summary, "Statusline updated.");
}
