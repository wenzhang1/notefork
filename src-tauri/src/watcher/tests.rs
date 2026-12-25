use super::discovery::{extract_antigravity_session_id, NormalizedRoots};
use super::*;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tempfile::tempdir;

use crate::models::HarnessKind;

fn write_jsonl(path: &Path, records: &[Value]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut out = String::new();
    for rec in records {
        out.push_str(&serde_json::to_string(rec).unwrap());
        out.push('\n');
    }
    fs::write(path, out).unwrap();
}

#[test]
fn incremental_tailer_handles_partial_utf8_and_partial_json_line() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("stream.jsonl");

    let line1 = br#"{"id":1,"text":"hello"}"#;
    let mut initial = Vec::new();
    initial.extend_from_slice(line1);
    initial.push(b'\n');
    // Partial JSON line ending mid-UTF-8 4-byte emoji sequence (U+1F600 = F0 9F 98 80).
    initial.extend_from_slice(br#"{"id":2,"text":"emoji "#);
    initial.extend_from_slice(&[0xF0, 0x9F]);
    fs::write(&file, &initial).unwrap();

    let mut tailer = IncrementalTailer::new();
    let first = tailer.read_new_complete_lines(&file).unwrap();
    assert_eq!(first, vec![line1.to_vec()]);

    // Repeated read before line completes must return nothing without advancing offset.
    let idle = tailer.read_new_complete_lines(&file).unwrap();
    assert!(idle.is_empty());

    // Complete line 2 and append line 3.
    let mut f = OpenOptions::new().append(true).open(&file).unwrap();
    f.write_all(&[0x98, 0x80]).unwrap();
    f.write_all(br#" done"}"#).unwrap();
    f.write_all(b"\n").unwrap();
    let line3 = br#"{"id":3,"text":"ok"}"#;
    f.write_all(line3).unwrap();
    f.write_all(b"\n").unwrap();
    f.flush().unwrap();

    let second = tailer.read_new_complete_lines(&file).unwrap();
    let expected_line2 = "{\"id\":2,\"text\":\"emoji \u{1F600} done\"}"
        .as_bytes()
        .to_vec();
    assert_eq!(second, vec![expected_line2, line3.to_vec()]);

    // Verify valid UTF-8 and valid JSON on all returned lines.
    for raw in second {
        let s = std::str::from_utf8(&raw).unwrap();
        let _: Value = serde_json::from_str(s).unwrap();
    }
}

#[test]
fn incremental_tailer_resets_offset_on_file_truncation() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("rotated.jsonl");
    fs::write(&file, b"{\"seq\":1}\n{\"seq\":2}\n").unwrap();

    let mut tailer = IncrementalTailer::new();
    let first = tailer.read_new_complete_lines(&file).unwrap();
    assert_eq!(first.len(), 2);

    // Truncate/rotate file to shorter content.
    fs::write(&file, b"{\"seq\":99}\n").unwrap();
    let after_truncate = tailer.read_new_complete_lines(&file).unwrap();
    assert_eq!(after_truncate, vec![br#"{"seq":99}"#.to_vec()]);
}

#[test]
fn scan_all_discovers_and_sorts_sessions_across_all_three_roots() {
    let dir = tempdir().unwrap();
    let roots = WatchRoots {
        claude_projects: dir.path().join("claude_projects"),
        codex_sessions: dir.path().join("codex_sessions"),
        antigravity_brain: dir.path().join("antigravity_brain"),
        ..WatchRoots::default()
    };

    // Oldest: Claude (2026-12-22T01:00:00Z)
    write_jsonl(
        &roots.claude_projects.join("-tmp-repo").join("sess-claude.jsonl"),
        &[
            json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": null,
                "sessionId": "sess-claude",
                "cwd": "/tmp/repo",
                "timestamp": "2026-12-22T00:59:50Z",
                "message": { "role": "user", "content": "Claude question" }
            }),
            json!({
                "type": "assistant",
                "uuid": "a1",
                "parentUuid": "u1",
                "sessionId": "sess-claude",
                "cwd": "/tmp/repo",
                "timestamp": "2026-12-22T01:00:00Z",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": "Claude answer" }] }
            }),
            json!({
                "type": "last-prompt",
                "leafUuid": "a1"
            }),
        ],
    );

    // Middle: Antigravity (2026-12-22T02:00:00Z) + sibling transcript_full.jsonl
    let ag_logs = roots
        .antigravity_brain
        .join("conv-ag")
        .join(".system_generated")
        .join("logs");
    write_jsonl(
        &ag_logs.join("transcript.jsonl"),
        &[
            json!({
                "type": "USER_INPUT",
                "step_index": 0,
                "created_at": "2026-12-22T01:59:00Z",
                "cwd": "/tmp/ag",
                "content": "Ag prompt"
            }),
            json!({
                "type": "PLANNER_RESPONSE",
                "step_index": 1,
                "created_at": "2026-12-22T02:00:00Z",
                "content": "Ag response"
            }),
        ],
    );
    write_jsonl(
        &ag_logs.join("transcript_full.jsonl"),
        &[json!({
            "type": "USER_INPUT",
            "step_index": 0,
            "created_at": "2026-12-22T01:59:00Z",
            "content": "Ag prompt"
        })],
    );

    // Newest: Codex (2026-12-22T03:00:00Z)
    write_jsonl(
        &roots
            .codex_sessions
            .join("2026/12/22/rollout-2026-12-22T03-00-00-sess-codex.jsonl"),
        &[
            json!({
                "timestamp": "2026-12-22T02:59:00Z",
                "type": "session_meta",
                "payload": {
                    "id": "sess-codex",
                    "session_id": "sess-codex",
                    "cwd": "/tmp/codex"
                }
            }),
            json!({
                "timestamp": "2026-12-22T02:59:30Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "id": "cu1",
                    "content": [{ "type": "input_text", "text": "Codex prompt" }]
                }
            }),
            json!({
                "timestamp": "2026-12-22T03:00:00Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "assistant",
                    "id": "ca1",
                    "content": [{ "type": "output_text", "text": "Codex reply" }]
                }
            }),
        ],
    );

    let summaries = SessionIndexer::scan_all(&roots);
    assert_eq!(summaries.len(), 3);
    assert_eq!(summaries[0].harness, HarnessKind::Codex);
    assert_eq!(summaries[0].id, "sess-codex");
    assert_eq!(summaries[1].harness, HarnessKind::Antigravity);
    assert_eq!(summaries[1].id, "conv-ag");
    assert_eq!(summaries[2].harness, HarnessKind::Claude);
    assert_eq!(summaries[2].id, "sess-claude");
}

#[test]
fn scan_all_discovers_antigravity_cli_sessions_and_watcher_classifies_them() {
    let dir = tempdir().unwrap();
    let app_brain = dir.path().join(".gemini/antigravity/brain");
    let cli_brain = dir.path().join(".gemini/antigravity-cli/brain");
    let roots = WatchRoots {
        antigravity_brain: app_brain.clone(),
        antigravity_cli_brain: cli_brain.clone(),
        ..WatchRoots::default()
    };

    let cli_logs = cli_brain
        .join("cli-conv-1")
        .join(".system_generated")
        .join("logs");
    write_jsonl(
        &cli_logs.join("transcript.jsonl"),
        &[
            json!({
                "type": "USER_INPUT",
                "step_index": 0,
                "created_at": "2026-12-24T06:55:00Z",
                "content": "CLI prompt"
            }),
            json!({
                "type": "PLANNER_RESPONSE",
                "step_index": 1,
                "created_at": "2026-12-24T06:56:00Z",
                "content": "CLI answer"
            }),
        ],
    );
    let app_logs = app_brain
        .join("app-conv-1")
        .join(".system_generated")
        .join("logs");
    write_jsonl(
        &app_logs.join("transcript.jsonl"),
        &[json!({
            "type": "USER_INPUT",
            "step_index": 0,
            "created_at": "2026-12-23T01:00:00Z",
            "content": "App prompt"
        })],
    );

    let summaries = SessionIndexer::scan_all(&roots);
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].harness, HarnessKind::Antigravity);
    assert_eq!(summaries[0].id, "cli-conv-1");
    assert_eq!(summaries[1].id, "app-conv-1");

    let catalog = SessionIndexer::discover_catalog(&roots, Some(HarnessKind::Antigravity));
    assert_eq!(catalog.len(), 2);
    assert!(catalog.iter().any(|entry| entry.path.starts_with(&cli_brain)));

    let normalized = NormalizedRoots::from_watch_roots(&roots);
    let transcript = cli_logs.join("transcript.jsonl");
    let (harness, normalized_path) = normalized.classify(&transcript).unwrap();
    assert_eq!(harness, HarnessKind::Antigravity);
    assert_eq!(
        extract_antigravity_session_id(&normalized_path).as_deref(),
        Some("cli-conv-1")
    );
}

#[test]
fn scan_all_tolerates_missing_roots_and_corrupt_files() {
    let dir = tempdir().unwrap();
    let roots = WatchRoots {
        claude_projects: dir.path().join("claude_projects"),
        codex_sessions: dir.path().join("missing_codex"),
        antigravity_brain: dir.path().join("missing_ag"),
        ..WatchRoots::default()
    };

    // Valid Claude session
    write_jsonl(
        &roots.claude_projects.join("-tmp-ok").join("valid.jsonl"),
        &[json!({
            "type": "user",
            "uuid": "u1",
            "parentUuid": null,
            "sessionId": "valid",
            "cwd": "/tmp/ok",
            "timestamp": "2026-12-22T01:00:00Z",
            "message": { "role": "user", "content": "Hello" }
        })],
    );
    // Corrupt JSONL file
    fs::write(
        roots.claude_projects.join("-tmp-ok").join("corrupt.jsonl"),
        b"{not valid json}\n",
    )
    .unwrap();
    // Subagent transcript that should be ignored
    write_jsonl(
        &roots
            .claude_projects
            .join("-tmp-ok")
            .join("valid")
            .join("subagents")
            .join("agent-1.jsonl"),
        &[json!({
            "type": "user",
            "uuid": "su1",
            "parentUuid": null,
            "sessionId": "sub",
            "cwd": "/tmp/ok",
            "timestamp": "2026-12-22T02:00:00Z",
            "message": { "role": "user", "content": "Subagent" }
        })],
    );

    let summaries = SessionIndexer::scan_all(&roots);
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].id, "valid");
}

#[test]
fn watcher_emits_new_antigravity_session_event_on_file_creation() {
    let dir = tempdir().unwrap();
    let roots = WatchRoots {
        claude_projects: dir.path().join("claude_projects"),
        codex_sessions: dir.path().join("nonexistent_codex"),
        antigravity_brain: dir.path().join("antigravity_brain"),
        ..WatchRoots::default()
    };
    fs::create_dir_all(&roots.claude_projects).unwrap();
    // Pre-existing Antigravity session should not emit NewAntigravitySession.
    let existing_transcript = roots
        .antigravity_brain
        .join("existing-id")
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    write_jsonl(
        &existing_transcript,
        &[json!({
            "type": "USER_INPUT",
            "step_index": 0,
            "created_at": "2026-12-22T01:00:00Z",
            "content": "Existing"
        })],
    );

    let (tx, rx) = mpsc::channel();
    let _watcher = SessionWatcher::start(roots.clone(), move |ev| {
        let _ = tx.send(ev);
    })
    .unwrap();

    let new_transcript = roots
        .antigravity_brain
        .join("new-conv-123")
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    write_jsonl(
        &new_transcript,
        &[json!({
            "type": "USER_INPUT",
            "step_index": 0,
            "created_at": "2026-12-22T02:00:00Z",
            "content": "Brand new session"
        })],
    );

    let deadline = Instant::now() + Duration::from_secs(1);
    let mut found = None;
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(WatcherEvent::NewAntigravitySession { session_id, path }) => {
                assert_ne!(session_id, "existing-id");
                if session_id == "new-conv-123" {
                    found = Some((session_id, path));
                    break;
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }

    let (session_id, path) = found.expect("expected NewAntigravitySession within 1s");
    assert_eq!(session_id, "new-conv-123");
    assert_eq!(path, new_transcript);
}

#[test]
fn watcher_debounces_burst_writes_and_emits_session_updated() {
    let dir = tempdir().unwrap();
    let roots = WatchRoots {
        claude_projects: dir.path().join("claude_projects"),
        codex_sessions: dir.path().join("codex_sessions"),
        antigravity_brain: dir.path().join("antigravity_brain"),
        ..WatchRoots::default()
    };
    let session_file = roots.claude_projects.join("-tmp-repo").join("sess-burst.jsonl");
    write_jsonl(
        &session_file,
        &[json!({
            "type": "user",
            "uuid": "u1",
            "parentUuid": null,
            "sessionId": "sess-burst",
            "cwd": "/tmp/repo",
            "timestamp": "2026-12-22T01:00:00Z",
            "message": { "role": "user", "content": "Start" }
        })],
    );

    let (tx, rx) = mpsc::channel();
    let _watcher = SessionWatcher::start(roots, move |ev| {
        let _ = tx.send(ev);
    })
    .unwrap();

    // Small settle time so initial watch setup doesn't race.
    thread::sleep(Duration::from_millis(50));

    // Rapid burst of 5 writes within ~25ms.
    {
        let mut f = OpenOptions::new().append(true).open(&session_file).unwrap();
        for i in 0..5 {
            let line = serde_json::to_string(&json!({
                "type": "assistant",
                "uuid": format!("a{i}"),
                "parentUuid": "u1",
                "sessionId": "sess-burst",
                "cwd": "/tmp/repo",
                "timestamp": "2026-12-22T01:00:05Z",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": format!("chunk {i}") }] }
            }))
            .unwrap();
            writeln!(f, "{line}").unwrap();
            f.flush().unwrap();
            thread::sleep(Duration::from_millis(5));
        }
    }

    // Wait past debounce window to collect all emitted events.
    thread::sleep(Duration::from_millis(450));
    let mut updates = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let WatcherEvent::SessionUpdated {
            harness,
            session_id,
            path,
        } = ev
        {
            if session_id == "sess-burst" {
                updates.push((harness, session_id, path));
            }
        }
    }

    assert!(
        !updates.is_empty() && updates.len() <= 2,
        "expected debounced update(s), got {}: {updates:?}",
        updates.len()
    );
    assert_eq!(updates[0].0, HarnessKind::Claude);
    assert_eq!(updates[0].1, "sess-burst");
    assert_eq!(updates[0].2, session_file);
}

#[test]
fn scan_all_uses_bounded_fast_summary_for_large_files() {
    let dir = tempdir().unwrap();
    let roots = WatchRoots {
        claude_projects: dir.path().join("claude"),
        codex_sessions: dir.path().join("codex"),
        antigravity_brain: dir.path().join("agy"),
        ..WatchRoots::default()
    };

    // 2 MB+ Codex file with corrupt middle section (which full parse would fail on,
    // proving the fast bounded scanner never reads the middle!).
    let codex_file = roots
        .codex_sessions
        .join("2026")
        .join("12")
        .join("22")
        .join("rollout-2026-12-22T01-00-00-codex-big.jsonl");
    fs::create_dir_all(codex_file.parent().unwrap()).unwrap();
    {
        let mut f = File::create(&codex_file).unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "timestamp": "2026-12-22T01:00:00Z",
                "type": "session_meta",
                "payload": {
                    "id": "codex-big",
                    "session_id": "codex-big",
                    "parent_thread_id": "codex-parent",
                    "cwd": "/tmp/big-repo"
                }
            })
        )
        .unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "timestamp": "2026-12-22T01:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "Refactor huge repo" }]
                }
            })
        )
        .unwrap();
        // 1.5 MB of non-JSON middle padding outside head/tail windows
        let pad = vec![b'X'; 1_500_000];
        f.write_all(&pad).unwrap();
        f.write_all(b"\n").unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "timestamp": "2026-12-22T05:55:00Z",
                "type": "token_usage_record",
                "payload": {
                    "usage": {
                        "input_tokens": 64000,
                        "cached_input_tokens": 58000,
                        "output_tokens": 1200
                    }
                }
            })
        )
        .unwrap();
    }

    // Antigravity transcript with truncated content; sibling transcript_full.jsonl is a directory
    // (unreadable as file) — fast summary must NEVER open transcript_full.jsonl!
    let agy_logs = roots
        .antigravity_brain
        .join("agy-fast")
        .join(".system_generated")
        .join("logs");
    fs::create_dir_all(&agy_logs).unwrap();
    write_jsonl(
        &agy_logs.join("transcript.jsonl"),
        &[json!({
            "step_index": 0,
            "type": "USER_INPUT",
            "created_at": "2026-12-22T04:00:00Z",
            "content": "Quick Antigravity question",
            "truncated_fields": ["content"]
        })],
    );
    fs::create_dir_all(agy_logs.join("transcript_full.jsonl")).unwrap();

    let summaries = SessionIndexer::scan_all(&roots);
    assert_eq!(summaries.len(), 2);
    let codex = summaries.iter().find(|s| s.id == "codex-big").unwrap();
    assert_eq!(codex.title, "Refactor huge repo");
    assert_eq!(codex.cwd, "/tmp/big-repo");
    assert_eq!(codex.branch_parent_id.as_deref(), Some("codex-parent"));
    assert_eq!(codex.updated_at, "2026-12-22T05:55:00Z");
    assert_eq!(codex.last_context_tokens, Some(64000));
    assert_eq!(codex.last_cache_read_tokens, Some(58000));

    let agy = summaries.iter().find(|s| s.id == "agy-fast").unwrap();
    assert_eq!(agy.title, "Quick Antigravity question");
}

#[test]
fn scan_all_with_limit_caps_per_harness_keeping_newest_by_mtime() {
    let dir = tempdir().unwrap();
    let roots = WatchRoots {
        claude_projects: dir.path().join("claude"),
        codex_sessions: dir.path().join("codex"),
        antigravity_brain: dir.path().join("agy"),
        ..WatchRoots::default()
    };

    for i in 1..=4 {
        let p = roots
            .claude_projects
            .join("-tmp-r")
            .join(format!("c-{i}.jsonl"));
        write_jsonl(
            &p,
            &[json!({
                "type": "user",
                "uuid": format!("u-{i}"),
                "parentUuid": null,
                "sessionId": format!("c-{i}"),
                "cwd": "/tmp/r",
                "timestamp": format!("2026-12-22T0{i}:00:00Z"),
                "message": { "role": "user", "content": format!("Prompt {i}") }
            })],
        );
        // Ensure strictly increasing filesystem mtime
        thread::sleep(Duration::from_millis(20));
    }

    let limited = SessionIndexer::scan_all_with_limit(&roots, 2);
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0].id, "c-4");
    assert_eq!(limited[1].id, "c-3");
}

#[test]
fn scan_page_paginates_lazily_by_ten_and_caches_parsed_summaries() {
    let dir = tempdir().unwrap();
    let roots = WatchRoots {
        claude_projects: dir.path().join("claude"),
        codex_sessions: dir.path().join("codex"),
        antigravity_brain: dir.path().join("agy"),
        ..WatchRoots::default()
    };

    for i in 1..=15 {
        let p = roots
            .codex_sessions
            .join("2026")
            .join("12")
            .join("22")
            .join(format!("rollout-2026-12-22T00-00-{i:02}-cx-{i:02}.jsonl"));
        write_jsonl(
            &p,
            &[
                json!({
                    "timestamp": format!("2026-12-22T00:{i:02}:00Z"),
                    "type": "session_meta",
                    "payload": { "id": format!("cx-{i:02}"), "session_id": format!("cx-{i:02}"), "cwd": "/tmp/codex" }
                }),
                json!({
                    "timestamp": format!("2026-12-22T00:{i:02}:01Z"),
                    "type": "response_item",
                    "payload": {
                        "type": "message",
                        "role": "user",
                        "content": [{ "type": "input_text", "text": format!("Codex task {i:02}") }]
                    }
                }),
            ],
        );
        thread::sleep(Duration::from_millis(12));
    }

    let mut cache = HashMap::new();
    let page1 = SessionIndexer::scan_page(&roots, Some(HarnessKind::Codex), 0, 10, None, &mut cache);
    assert_eq!(page1.sessions.len(), 10);
    assert_eq!(page1.total, 15);
    assert!(page1.has_more);
    assert_eq!(page1.sessions[0].id, "cx-15");
    assert_eq!(page1.sessions[9].id, "cx-06");
    // Strictly lazy: only the 10 requested files were parsed into cache!
    assert_eq!(cache.len(), 10);

    let page2 = SessionIndexer::scan_page(&roots, Some(HarnessKind::Codex), 10, 10, None, &mut cache);
    assert_eq!(page2.sessions.len(), 5);
    assert_eq!(page2.total, 15);
    assert!(!page2.has_more);
    assert_eq!(page2.sessions[0].id, "cx-05");
    assert_eq!(page2.sessions[4].id, "cx-01");
    assert_eq!(cache.len(), 15);
}

#[test]
fn filters_out_subagent_sessions_across_claude_codex_and_antigravity() {
    let dir = tempdir().unwrap();
    let claude_root = dir.path().join(".claude/projects");
    let codex_home = dir.path().join(".codex");
    let codex_sessions = codex_home.join("sessions");
    let agy_home = dir.path().join(".gemini/antigravity");
    let agy_brain = agy_home.join("brain");

    // Claude: 1 main session + 1 agent-*.jsonl subagent + 1 subagents/*.jsonl
    write_jsonl(
        &claude_root.join("-tmp-repo/main-claude.jsonl"),
        &[json!({
            "type": "user",
            "uuid": "u1",
            "sessionId": "main-claude",
            "cwd": "/tmp/repo",
            "timestamp": "2026-12-22T01:00:00Z",
            "message": { "role": "user", "content": "Real Claude chat" }
        })],
    );
    write_jsonl(
        &claude_root.join("-tmp-repo/agent-sub123.jsonl"),
        &[json!({
            "type": "user",
            "uuid": "u2",
            "sessionId": "agent-sub123",
            "cwd": "/tmp/repo",
            "timestamp": "2026-12-22T01:01:00Z",
            "message": { "role": "user", "content": "Claude subagent" }
        })],
    );

    // Codex: 1 main thread + 1 subagent thread in state_5.sqlite
    let main_codex_id = "01a278eb-95d3-7ee2-af0a-805ac2ad95b1";
    let sub_codex_id = "01a27e0a-1590-7b32-a37f-141eec12b84e";
    fs::create_dir_all(&codex_home).unwrap();
    {
        let conn = rusqlite::Connection::open(codex_home.join("state_5.sqlite")).unwrap();
        conn.execute_batch(
            "CREATE TABLE threads (id TEXT PRIMARY KEY, name TEXT, title TEXT, first_user_message TEXT, agent_nickname TEXT, agent_path TEXT, source TEXT);
             INSERT INTO threads VALUES ('01a278eb-95d3-7ee2-af0a-805ac2ad95b1', '', '检查分支', '检查分支', NULL, NULL, 'vscode');
             INSERT INTO threads VALUES ('01a27e0a-1590-7b32-a37f-141eec12b84e', '', '', '', 'Pasteur', '/root/review', '{\"subagent\":{\"thread_spawn\":{}}}');",
        )
        .unwrap();
    }
    write_jsonl(
        &codex_sessions.join(format!("2026/12/22/rollout-2026-12-22T00-00-00-{main_codex_id}.jsonl")),
        &[
            json!({"timestamp": "2026-12-22T01:00:00Z", "type": "session_meta", "payload": {"id": main_codex_id, "cwd": "/tmp/repo"}}),
            json!({"timestamp": "2026-12-22T01:00:01Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "检查分支"}]}}),
        ],
    );
    write_jsonl(
        &codex_sessions.join(format!("2026/12/22/rollout-2026-12-22T00-01-00-{sub_codex_id}.jsonl")),
        &[
            json!({"timestamp": "2026-12-22T01:01:00Z", "type": "session_meta", "payload": {"id": sub_codex_id, "session_id": main_codex_id, "cwd": "/tmp/repo"}}),
            json!({"timestamp": "2026-12-22T01:01:01Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "# AGENTS.md instructions"}]}}),
        ],
    );

    // Antigravity: 1 root conversation + 1 subagent in conversation_summaries.db
    fs::create_dir_all(&agy_home).unwrap();
    {
        let conn = rusqlite::Connection::open(agy_home.join("conversation_summaries.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, workspace_uris TEXT, parent_conversation_id TEXT, nesting_depth INTEGER);
             INSERT INTO conversation_summaries VALUES ('agy-root', 'AGY Feature Chat', 'AGY Feature Chat', '[\"file:///tmp/repo\"]', '', 0);
             INSERT INTO conversation_summaries VALUES ('agy-sub', '', '', '[]', 'agy-root', 1);",
        )
        .unwrap();
    }
    write_jsonl(
        &agy_brain.join("agy-root/.system_generated/logs/transcript.jsonl"),
        &[json!({"step_index": 1, "type": "USER_INPUT", "created_at": "2026-12-22T01:00:00Z", "content": "<USER_REQUEST>\nHello\n</USER_REQUEST>"})],
    );
    write_jsonl(
        &agy_brain.join("agy-sub/.system_generated/logs/transcript.jsonl"),
        &[json!({"step_index": 0, "type": "SYSTEM_MESSAGE", "created_at": "2026-12-22T01:01:00Z", "content": "Subagent run"})],
    );

    let roots = WatchRoots {
        claude_projects: claude_root,
        codex_sessions,
        antigravity_brain: agy_brain,
        ..WatchRoots::default()
    };
    let mut cache = HashMap::new();
    let page = SessionIndexer::scan_page(&roots, None, 0, 20, None, &mut cache);
    let ids: HashSet<&str> = page.sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids.len(), 3);
    assert!(ids.contains("main-claude"));
    assert!(ids.contains(main_codex_id));
    assert!(ids.contains("agy-root"));
    assert!(!ids.contains("agent-sub123"));
    assert!(!ids.contains(sub_codex_id));
    assert!(!ids.contains("agy-sub"));
}

#[test]
fn discovers_cursor_agent_transcripts_and_skips_subagents() {
    let dir = tempdir().unwrap();
    let cursor_projects = dir.path().join(".cursor/projects");
    let cursor_user_dir = dir.path().join("Cursor/User");
    fs::create_dir_all(cursor_user_dir.join("globalStorage")).unwrap();

    {
        let conn =
            rusqlite::Connection::open(cursor_user_dir.join("globalStorage/state.vscdb"))
                .unwrap();
        conn.execute_batch(
            "CREATE TABLE composerHeaders (composerId TEXT PRIMARY KEY, workspaceId TEXT, createdAt INTEGER, lastUpdatedAt INTEGER, isArchived INTEGER, isSubagent INTEGER, value TEXT);
             INSERT INTO composerHeaders VALUES ('cur-main', 'ws-1', 1797995304508, 1797995405324, 0, 0, '{\"name\":\"Cursor Main Chat\"}');
             INSERT INTO composerHeaders VALUES ('cur-sub', 'ws-1', 1797995304508, 1797995405324, 0, 1, '{\"name\":\"Cursor Subagent\"}');",
        )
        .unwrap();
    }

    write_jsonl(
        &cursor_projects
            .join("Users-dev-repo/agent-transcripts/cur-main/cur-main.jsonl"),
        &[json!({
            "role": "user",
            "message": { "content": [{ "type": "text", "text": "<user_query>\nCheck git SHA\n</user_query>" }] }
        })],
    );
    write_jsonl(
        &cursor_projects
            .join("Users-dev-repo/agent-transcripts/cur-sub/cur-sub.jsonl"),
        &[json!({
            "role": "user",
            "message": { "content": [{ "type": "text", "text": "<user_query>\nSubagent\n</user_query>" }] }
        })],
    );
    write_jsonl(
        &cursor_projects
            .join("Users-dev-repo/agent-transcripts/subagents/nested-sub.jsonl"),
        &[json!({
            "role": "user",
            "message": { "content": [{ "type": "text", "text": "<user_query>\nNested\n</user_query>" }] }
        })],
    );

    let roots = WatchRoots {
        cursor_projects,
        cursor_user_dir,
        ..WatchRoots::default()
    };
    let mut cache = HashMap::new();
    let page = SessionIndexer::scan_page(&roots, Some(HarnessKind::Cursor), 0, 10, None, &mut cache);
    assert_eq!(page.sessions.len(), 1);
    assert_eq!(page.sessions[0].id, "cur-main");
    assert_eq!(page.sessions[0].harness, HarnessKind::Cursor);
}

#[test]
fn scan_page_excluding_hides_dismissed_codex_branch() {
    let dir = tempdir().unwrap();
    let codex_sessions = dir.path().join(".codex/sessions/2026/12/23");
    let parent_id = "019d0000-1111-7000-8000-000000000001";
    let child_id = "019d0000-1111-7000-8000-000000000002";

    write_jsonl(
        &codex_sessions.join(format!("rollout-2026-12-23T01-00-00-{parent_id}.jsonl")),
        &[
            json!({
                "timestamp": "2026-12-23T01:00:00Z",
                "type": "session_meta",
                "payload": { "id": parent_id, "cwd": "/Users/dev/repo" }
            }),
            json!({
                "timestamp": "2026-12-23T01:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "Parent Codex prompt" }]
                }
            }),
        ],
    );
    write_jsonl(
        &codex_sessions.join(format!("rollout-2026-12-23T02-00-00-{child_id}.jsonl")),
        &[
            json!({
                "timestamp": "2026-12-23T02:00:00Z",
                "type": "session_meta",
                "payload": { "id": child_id, "cwd": "/Users/dev/repo" }
            }),
            json!({
                "timestamp": "2026-12-23T02:00:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "Forked Codex branch" }]
                }
            }),
        ],
    );

    let roots = WatchRoots {
        codex_sessions: dir.path().join(".codex/sessions"),
        ..WatchRoots::default()
    };
    let mut cache = HashMap::new();
    let mut excluded = HashSet::new();
    excluded.insert(child_id.to_string());

    let page = SessionIndexer::scan_page_excluding(
        &roots,
        Some(HarnessKind::Codex),
        0,
        10,
        None,
        &excluded,
        &mut cache,
    );
    assert_eq!(page.total, 1);
    assert_eq!(page.sessions.len(), 1);
    assert_eq!(page.sessions[0].id, parent_id);
    assert!(!page.has_more);

    // Search path must also exclude dismissed branch IDs
    let search_page = SessionIndexer::scan_page_excluding(
        &roots,
        Some(HarnessKind::Codex),
        0,
        10,
        Some("Codex"),
        &excluded,
        &mut cache,
    );
    assert_eq!(search_page.total, 1);
    assert_eq!(search_page.sessions.len(), 1);
    assert_eq!(search_page.sessions[0].id, parent_id);
}

#[test]
fn deduplicates_cursor_transcripts_with_same_session_id_keeping_newest() {
    let dir = tempdir().unwrap();
    let cursor_projects = dir.path().join(".cursor/projects");
    let older_path = cursor_projects
        .join("proj-a/agent-transcripts/same-session.jsonl");
    let newer_path = cursor_projects
        .join("proj-b/agent-transcripts/same-session/same-session.jsonl");

    write_jsonl(
        &older_path,
        &[json!({
            "role": "user",
            "message": { "content": [{ "type": "text", "text": "<user_query>Older copy</user_query>" }] }
        })],
    );
    thread::sleep(Duration::from_millis(25));
    write_jsonl(
        &newer_path,
        &[json!({
            "role": "user",
            "message": { "content": [{ "type": "text", "text": "<user_query>Newer copy</user_query>" }] }
        })],
    );

    let roots = WatchRoots {
        cursor_projects,
        ..WatchRoots::default()
    };

    let catalog = SessionIndexer::discover_catalog(&roots, Some(HarnessKind::Cursor));
    assert_eq!(catalog.len(), 1);
    assert_eq!(catalog[0].path, newer_path);

    let scanned = SessionIndexer::scan_all(&roots);
    assert_eq!(scanned.len(), 1);
    assert_eq!(scanned[0].id, "same-session");
    assert_eq!(scanned[0].title, "Newer copy");
}
