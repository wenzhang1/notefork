use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::{json, Value};
use tempfile::tempdir;

use super::*;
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
fn parses_cursor_agent_transcript_xml_queries_tools_and_intermediate_text() {
    let dir = tempdir().unwrap();
    let transcript = dir.path().join(
        "Users-dev-notefork/agent-transcripts/9da4e533-051c-4537-9792-12ad9f7e0dc1/9da4e533-051c-4537-9792-12ad9f7e0dc1.jsonl",
    );

    write_jsonl(
        &transcript,
        &[
            json!({
                "role": "user",
                "message": {
                    "content": [{
                        "type": "text",
                        "text": "<timestamp>Tuesday, Dec 22, 2026, 7:09 PM (UTC-8)</timestamp>\n<message_address>t0u</message_address>\n<user_query>\n能看一下这个分支上现在最后一次提交的commit sha吗？\n</user_query>"
                    }]
                }
            }),
            json!({
                "role": "assistant",
                "message": {
                    "content": [
                        { "type": "text", "text": "我来看一下当前分支最后一次提交的 SHA。" },
                        { "type": "tool_use", "name": "Shell", "input": { "command": "git log -1" } }
                    ]
                }
            }),
            json!({
                "role": "assistant",
                "message": {
                    "content": [
                        { "type": "text", "text": "## Latest Commit\n\n`fd4abbb`" }
                    ]
                }
            }),
            json!({ "type": "turn_ended", "status": "success" }),
        ],
    );

    let fast = parse_cursor_summary_fast(&transcript).unwrap();
    assert_eq!(fast.id, "9da4e533-051c-4537-9792-12ad9f7e0dc1");
    assert_eq!(fast.harness, HarnessKind::Cursor);
    assert_eq!(fast.title, "能看一下这个分支上现在最后一次提交的commit sha吗？");
    assert_eq!(fast.turn_count, 1);

    let (summary, turns) = parse_cursor_session(&transcript).unwrap();
    assert_eq!(summary.id, "9da4e533-051c-4537-9792-12ad9f7e0dc1");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].id, "t0u");
    assert_eq!(
        turns[0].user_text,
        "能看一下这个分支上现在最后一次提交的commit sha吗？"
    );
    assert_eq!(turns[0].timestamp, "Tuesday, Dec 22, 2026, 7:09 PM (UTC-8)");
    assert_eq!(turns[0].tool_calls.len(), 1);
    assert_eq!(turns[0].tool_calls[0].name, "Shell");
    assert_eq!(turns[0].tool_calls[0].input_summary, "git log -1");
    assert_eq!(turns[0].assistant_markdown, "## Latest Commit\n\n`fd4abbb`");
    assert_eq!(turns[0].headings, vec!["Latest Commit"]);
}

#[test]
fn loads_cursor_sqlite_metadata_workspace_cwd_and_context_tokens() {
    let dir = tempdir().unwrap();
    let user_dir = dir.path().join("Cursor/User");
    let global_dir = user_dir.join("globalStorage");
    let ws_dir = user_dir.join("workspaceStorage/ws-hash-1");
    fs::create_dir_all(&global_dir).unwrap();
    fs::create_dir_all(&ws_dir).unwrap();

    fs::write(
        ws_dir.join("workspace.json"),
        r#"{"folder":"file:///Users/dev/workspace/note%20fork"}"#,
    )
    .unwrap();

    let conn = Connection::open(global_dir.join("state.vscdb")).unwrap();
    conn.execute_batch(
        "CREATE TABLE composerHeaders (
            composerId TEXT PRIMARY KEY,
            workspaceId TEXT,
            createdAt INTEGER,
            lastUpdatedAt INTEGER,
            isArchived INTEGER,
            isSubagent INTEGER,
            value TEXT
        );
        CREATE TABLE cursorDiskKV (key TEXT PRIMARY KEY, value TEXT);
        INSERT INTO composerHeaders VALUES (
            'comp-main',
            'ws-hash-1',
            1797995304508,
            1797995405324,
            0,
            0,
            '{\"name\":\"Latest commit SHA\",\"unifiedMode\":\"agent\"}'
        );
        INSERT INTO composerHeaders VALUES (
            'comp-sub',
            'ws-hash-1',
            1797995304508,
            1797995405324,
            0,
            1,
            '{\"name\":\"Subagent run\"}'
        );
        INSERT INTO cursorDiskKV VALUES (
            'composerData:comp-main',
            '{\"contextTokensUsed\":23288}'
        );",
    )
    .unwrap();

    let meta = load_cursor_metadata(&user_dir);
    let main = meta.get("comp-main").unwrap();
    assert_eq!(main.title.as_deref(), Some("Latest commit SHA"));
    assert_eq!(main.cwd.as_deref(), Some("/Users/dev/workspace/note fork"));
    assert!(!main.is_subagent);
    assert!(main.updated_at.is_some());

    let sub = meta.get("comp-sub").unwrap();
    assert!(sub.is_subagent);

    assert_eq!(load_cursor_context_tokens(&user_dir, "comp-main"), Some(23288));
    assert_eq!(load_cursor_context_tokens(&user_dir, "missing"), None);

    // detect_active_cursor_composer reads workspaceStorage/*/state.vscdb lastFocusedComposerIds
    let ws_db = user_dir
        .join("workspaceStorage")
        .join("ws-hash-1")
        .join("state.vscdb");
    let ws_conn = Connection::open(&ws_db).unwrap();
    ws_conn
        .execute_batch(
            "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);
             INSERT INTO ItemTable VALUES (
               'composer.composerData',
               '{\"selectedComposerIds\":[\"comp-old\"],\"lastFocusedComposerIds\":[\"comp-main\",\"comp-old\"]}'
             );",
        )
        .unwrap();
    assert_eq!(
        detect_active_cursor_composer(&user_dir, Some("note fork - Cursor")).as_deref(),
        Some("comp-main")
    );

    // Molten discovery, parsing, archived filtering, and read-cursors priority
    let molten_dir = user_dir.parent().unwrap().join("molten");
    fs::create_dir_all(&molten_dir).unwrap();
    fs::write(
        molten_dir.join("sidebar-state.json"),
        r#"{"archived":["comp-archived"],"rankedAtMs":{"comp-archived":{"atMs":9000},"comp-new":{"atMs":8000}}}"#,
    )
    .unwrap();
    fs::write(
        molten_dir.join("read-cursors.json"),
        r#"{"comp-archived":9999999999999,"comp-new":1798015960374,"comp-main":1797997320581}"#,
    )
    .unwrap();
    assert_eq!(
        detect_active_cursor_composer(&user_dir, None).as_deref(),
        Some("comp-new"),
        "must ignore archived session and pick newest non-archived read-cursor"
    );

    // Molten Local Storage leveldb `molten-glass.recent-agents` overrides read-cursors on live tab switch
    let leveldb_dir = user_dir
        .parent()
        .unwrap()
        .join("Partitions")
        .join("molten")
        .join("Local Storage")
        .join("leveldb");
    fs::create_dir_all(&leveldb_dir).unwrap();
    let mut fake_log = Vec::new();
    fake_log.extend_from_slice(
        b"\x00molten-glass.recent-agents\x01{\"order\":[\"comp-new\",\"comp-main\"]}\x00",
    );
    fake_log.extend_from_slice(
        b"\x00molten-glass.recent-agents\x01{\"order\":[\"comp-archived\",\"comp-main\",\"comp-new\"],\"keptId\":\"comp-main\"}\x00",
    );
    fs::write(leveldb_dir.join("000006.log"), &fake_log).unwrap();
    assert_eq!(
        detect_active_cursor_composer(&user_dir, None).as_deref(),
        Some("comp-main"),
        "must pick newest non-archived entry from latest molten-glass.recent-agents record"
    );

    let molten_db = molten_dir.join("molten-search-index.sqlite");
    let mconn = Connection::open(&molten_db).unwrap();
    mconn
        .execute_batch(
            "CREATE TABLE sessions (
                id INTEGER PRIMARY KEY,
                session_id TEXT NOT NULL UNIQUE,
                host TEXT NOT NULL,
                root TEXT NOT NULL,
                title TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                workspace TEXT NOT NULL,
                project INTEGER NOT NULL,
                pr_url TEXT NOT NULL,
                side_chat INTEGER NOT NULL,
                branches TEXT NOT NULL
            );
            CREATE TABLE messages (
                id INTEGER PRIMARY KEY,
                session INTEGER NOT NULL,
                turn INTEGER NOT NULL,
                idx INTEGER NOT NULL
            );
            CREATE TABLE bodies_content (
                id INTEGER PRIMARY KEY,
                c0 TEXT
            );
            INSERT INTO sessions VALUES (1, 'comp-new', 'local', 'r1', 'Git branch status', 1798015962424, '/Users/dev/notefork', 0, '', 0, 'main');
            INSERT INTO messages VALUES (1, 1, 0, 0), (2, 1, 0, 2), (3, 1, 0, 7);
            INSERT INTO bodies_content VALUES
                (1, 'Can you check the current git branch?'),
                (2, 'Checking git status first.'),
                (3, 'You are on `fix/ux-polish-v0.2`.');",
        )
        .unwrap();

    let discovered = discover_molten_sessions(&user_dir);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].0, "comp-new");

    let fast_summary = parse_cursor_summary_fast(&discovered[0].1).unwrap();
    assert_eq!(fast_summary.id, "comp-new");
    assert_eq!(fast_summary.title, "Git branch status");
    assert_eq!(fast_summary.cwd, "/Users/dev/notefork");
    assert_eq!(fast_summary.turn_count, 1);

    let (detail_summary, turns) = parse_cursor_session(&discovered[0].1).unwrap();
    assert_eq!(detail_summary.title, "Git branch status");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].user_text, "Can you check the current git branch?");
    assert_eq!(turns[0].assistant_markdown, "You are on `fix/ux-polish-v0.2`.");
    assert_eq!(turns[0].assistant_blocks.len(), 2);
}

#[test]
fn skips_cursor_compaction_preamble_and_replayed_user_queries_while_merging_inflight_reply() {
    let dir = tempdir().unwrap();
    let transcript = dir.path().join("compacted-session.jsonl");

    write_jsonl(
        &transcript,
        &[
            json!({
                "role": "user",
                "message": {
                    "content": [{
                        "type": "text",
                        "text": "<timestamp>Monday, Dec 14, 2026, 4:00 PM (UTC+8)</timestamp>\n<user_query>\nFirst question\n</user_query>"
                    }]
                }
            }),
            json!({
                "role": "assistant",
                "message": { "content": [{ "type": "text", "text": "First answer" }] }
            }),
            json!({
                "role": "user",
                "message": {
                    "content": [{
                        "type": "text",
                        "text": "<timestamp>Monday, Dec 14, 2026, 4:26 PM (UTC+8)</timestamp>\n<user_query>\nRouter firmware 386\n</user_query>"
                    }]
                }
            }),
            json!({
                "role": "assistant",
                "message": {
                    "content": [{
                        "type": "tool_use",
                        "id": "call-pre-compact",
                        "name": "WebSearch",
                        "input": { "query": "RT-AC68U WireGuard" }
                    }]
                }
            }),
            // Synthetic Cursor compaction context-rebuild header (no <user_query>, no <timestamp>)
            json!({
                "role": "user",
                "message": {
                    "content": [{
                        "type": "text",
                        "text": "<available_subagent_types> Available subagent_types </available_subagent_types>\n<dynamic_tool_catalog> Tools </dynamic_tool_catalog>"
                    }]
                }
            }),
            // Replayed historical user_query lines (no <timestamp>, consecutive)
            json!({
                "role": "user",
                "message": {
                    "content": [{
                        "type": "text",
                        "text": "<user_query>\nFirst question\n</user_query>"
                    }]
                }
            }),
            json!({
                "role": "user",
                "message": {
                    "content": [{
                        "type": "text",
                        "text": "<user_query>\nRouter firmware 386\n</user_query>"
                    }]
                }
            }),
            // Final assistant answer to Turn 2 after compaction
            json!({
                "role": "assistant",
                "message": {
                    "content": [{
                        "type": "text",
                        "text": "RT-AC68U does not support WireGuard."
                    }]
                }
            }),
            // Legitimate new Turn 3 whose text happens to repeat Turn 1 (has <timestamp>)
            json!({
                "role": "user",
                "message": {
                    "content": [{
                        "type": "text",
                        "text": "<timestamp>Monday, Dec 14, 2026, 4:29 PM (UTC+8)</timestamp>\n<user_query>\nFirst question\n</user_query>"
                    }]
                }
            }),
            json!({
                "role": "assistant",
                "message": { "content": [{ "type": "text", "text": "Fresh answer" }] }
            }),
            json!({ "type": "turn_ended", "status": "completed" }),
        ],
    );

    let (summary, turns) = parse_cursor_session(&transcript).unwrap();
    assert_eq!(turns.len(), 3);
    assert_eq!(summary.turn_count, 3);

    assert_eq!(turns[0].user_text, "First question");
    assert_eq!(turns[0].assistant_markdown, "First answer");
    assert!(turns[0].is_before_compaction);

    assert_eq!(turns[1].user_text, "Router firmware 386");
    assert_eq!(turns[1].tool_calls.len(), 1);
    assert_eq!(turns[1].tool_calls[0].name, "WebSearch");
    assert_eq!(
        turns[1].assistant_markdown,
        "RT-AC68U does not support WireGuard."
    );
    assert!(turns[1].is_before_compaction);

    assert_eq!(turns[2].user_text, "First question");
    assert_eq!(turns[2].assistant_markdown, "Fresh answer");
    assert!(!turns[2].is_before_compaction);

    let fast = parse_cursor_summary_fast(&transcript).unwrap();
    assert_eq!(fast.turn_count, 3);
}

#[test]
fn skips_headerless_cursor_replay_block_without_dropping_real_turns() {
    let dir = tempdir().unwrap();
    let transcript = dir.path().join("headerless-replay.jsonl");

    write_jsonl(
        &transcript,
        &[
            json!({
                "role": "user",
                "message": { "content": [{ "type": "text", "text": "<timestamp>T1</timestamp>\n<user_query>Alpha</user_query>" }] }
            }),
            json!({
                "role": "assistant",
                "message": { "content": [{ "type": "text", "text": "Alpha reply" }] }
            }),
            json!({
                "role": "user",
                "message": { "content": [{ "type": "text", "text": "<timestamp>T2</timestamp>\n<user_query>Beta</user_query>" }] }
            }),
            // Replay block without synthetic preamble header: 2+ consecutive timestamp-less duplicates
            json!({
                "role": "user",
                "message": { "content": [{ "type": "text", "text": "<user_query>Alpha</user_query>" }] }
            }),
            json!({
                "role": "user",
                "message": { "content": [{ "type": "text", "text": "<user_query>Beta</user_query>" }] }
            }),
            json!({
                "role": "assistant",
                "message": { "content": [{ "type": "text", "text": "Beta reply" }] }
            }),
            json!({
                "role": "user",
                "message": { "content": [{ "type": "text", "text": "<timestamp>T3</timestamp>\n<user_query>Gamma</user_query>" }] }
            }),
            json!({
                "role": "assistant",
                "message": { "content": [{ "type": "text", "text": "Gamma reply" }] }
            }),
        ],
    );

    let (_summary, turns) = parse_cursor_session(&transcript).unwrap();
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0].user_text, "Alpha");
    assert_eq!(turns[1].user_text, "Beta");
    assert_eq!(turns[1].assistant_markdown, "Beta reply");
    assert_eq!(turns[2].user_text, "Gamma");
    assert_eq!(turns[2].assistant_markdown, "Gamma reply");
}

#[test]
#[ignore]
fn smoke_real_local_cursor_session() {
    let home = std::env::var("HOME").unwrap();
    let path = PathBuf::from(&home).join(
        ".cursor/projects/Users-wenzhang-workspace-notefork/agent-transcripts/9da4e533-051c-4537-9792-12ad9f7e0dc1/9da4e533-051c-4537-9792-12ad9f7e0dc1.jsonl",
    );
    if !path.is_file() {
        return;
    }
    let user_dir = PathBuf::from(&home).join("Library/Application Support/Cursor/User");
    let (summary, turns) = parse_cursor_session(&path).unwrap();
    let meta = load_cursor_metadata(&user_dir);
    let entry = meta.get(&summary.id).unwrap();
    let ctx = load_cursor_context_tokens(&user_dir, &summary.id);
    println!(
        "REAL CURSOR: id={} title={:?} cwd={:?} turns={} ctx={:?}",
        summary.id, entry.title, entry.cwd, turns.len(), ctx
    );
    assert_eq!(turns.len(), 2);
    assert_eq!(entry.title.as_deref(), Some("Latest commit SHA"));
    assert_eq!(entry.cwd.as_deref(), Some("/Users/wenzhang/workspace/notefork"));
    assert!(ctx.unwrap_or(0) > 0);
}
