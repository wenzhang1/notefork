use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::meta::ms_epoch_to_rfc3339;
use crate::adapters::{derive_title, extract_headings, AdapterError, Result};
use crate::models::{AssistantBlock, HarnessKind, SessionSummary, Turn};

const MOLTEN_PATH_SEPARATOR: &str = "::molten::";

pub fn molten_dir_from_user_dir(cursor_user_dir: &Path) -> Option<PathBuf> {
    cursor_user_dir.parent().map(|p| p.join("molten"))
}

pub fn encode_molten_path(db_path: &Path, session_id: &str) -> PathBuf {
    PathBuf::from(format!(
        "{}{MOLTEN_PATH_SEPARATOR}{session_id}",
        db_path.to_string_lossy()
    ))
}

pub fn decode_molten_path(path: &Path) -> Option<(PathBuf, String)> {
    let raw = path.to_str()?;
    let (db_str, sid) = raw.split_once(MOLTEN_PATH_SEPARATOR)?;
    if db_str.is_empty() || sid.is_empty() {
        return None;
    }
    Some((PathBuf::from(db_str), sid.to_string()))
}

pub fn load_molten_archived_ids(cursor_user_dir: &Path) -> HashSet<String> {
    let Some(molten_dir) = molten_dir_from_user_dir(cursor_user_dir) else {
        return HashSet::new();
    };
    let sidebar_path = molten_dir.join("sidebar-state.json");
    let Ok(raw) = fs::read_to_string(&sidebar_path) else {
        return HashSet::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return HashSet::new();
    };
    val.get("archived")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Discovers Cursor / Grok Build Molten sessions stored in
/// `~/Library/Application Support/Cursor/molten/molten-search-index.sqlite`.
pub fn discover_molten_sessions(cursor_user_dir: &Path) -> Vec<(String, PathBuf, SystemTime)> {
    let Some(molten_dir) = molten_dir_from_user_dir(cursor_user_dir) else {
        return Vec::new();
    };
    let db_path = molten_dir.join("molten-search-index.sqlite");
    if !db_path.is_file() {
        return Vec::new();
    }
    let Ok(conn) = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Vec::new();
    };
    let _ = conn.busy_timeout(std::time::Duration::from_millis(25));
    let Ok(mut stmt) = conn.prepare(
        "SELECT session_id, updated_at
         FROM sessions
         WHERE side_chat = 0
         ORDER BY updated_at DESC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows.flatten() {
        let (session_id, updated_ms) = row;
        if session_id.trim().is_empty() {
            continue;
        }
        let mtime = if updated_ms > 0 {
            SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(updated_ms as u64)
        } else {
            fs::metadata(&db_path)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH)
        };
        out.push((
            session_id.clone(),
            encode_molten_path(&db_path, &session_id),
            mtime,
        ));
    }
    out
}

pub(super) fn parse_molten_session(db_path: &Path, session_id: &str) -> Result<(SessionSummary, Vec<Turn>)> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| AdapterError::Io(std::io::Error::other(e.to_string())))?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(50));

    let (row_id, title_raw, updated_ms, workspace): (i64, String, i64, String) = conn
        .query_row(
            "SELECT id, title, updated_at, workspace
             FROM sessions
             WHERE session_id = ?1",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(|e| AdapterError::Io(std::io::Error::other(e.to_string())))?;

    let mut stmt = conn
        .prepare(
            "SELECT m.turn, m.idx, b.c0
             FROM messages m
             JOIN bodies_content b ON b.id = m.id
             WHERE m.session = ?1
             ORDER BY m.turn ASC, m.idx ASC",
        )
        .map_err(|e| AdapterError::Io(std::io::Error::other(e.to_string())))?;

    let mut by_turn: std::collections::BTreeMap<i64, Vec<(i64, String)>> =
        std::collections::BTreeMap::new();
    let rows = stmt
        .query_map([row_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| AdapterError::Io(std::io::Error::other(e.to_string())))?;
    for row in rows.flatten() {
        let (turn_num, idx, text) = row;
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            by_turn.entry(turn_num).or_default().push((idx, trimmed.to_string()));
        }
    }

    let updated_at = ms_epoch_to_rfc3339(updated_ms).unwrap_or_default();
    let mut built_turns = Vec::with_capacity(by_turn.len());
    for (turn_num, entries) in by_turn {
        let mut iter = entries.into_iter();
        let Some((_first_idx, user_text)) = iter.next() else {
            continue;
        };
        let assistant_texts: Vec<String> = iter.map(|(_, txt)| txt).collect();
        let last_assistant_idx = assistant_texts.len().saturating_sub(1);
        let assistant_blocks: Vec<AssistantBlock> = assistant_texts
            .iter()
            .enumerate()
            .map(|(i, text)| AssistantBlock::Text {
                text: text.clone(),
                is_intermediate: i < last_assistant_idx,
            })
            .collect();
        let assistant_markdown = assistant_texts
            .last()
            .cloned()
            .unwrap_or_default();
        let headings = extract_headings(&assistant_markdown);
        let index = built_turns.len() + 1;
        built_turns.push(Turn {
            id: format!("molten-turn-{turn_num}"),
            index,
            user_text,
            user_images: Vec::new(),
            assistant_blocks,
            assistant_markdown,
            headings,
            thinking: None,
            tool_calls: Vec::new(),
            modified_files: Vec::new(),
            timestamp: updated_at.clone(),
            last_context_tokens: None,
            last_cache_read_tokens: None,
            total_output_tokens: None,
            is_before_compaction: false,
            is_truncated: false,
            native_anchor_id: format!("molten-turn-{turn_num}"),
            thinking_count: 0,
            tool_call_count: 0,
            steps_lazy: false,
        });
    }

    let title = if !title_raw.trim().is_empty() {
        title_raw.trim().to_string()
    } else {
        built_turns
            .first()
            .map(|t| derive_title(&t.user_text))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| session_id.to_string())
    };

    let summary = SessionSummary {
        id: session_id.to_string(),
        harness: HarnessKind::Cursor,
        title,
        cwd: workspace,
        file_path: encode_molten_path(db_path, session_id)
            .to_string_lossy()
            .into_owned(),
        updated_at,
        turn_count: built_turns.len(),
        last_context_tokens: None,
        last_cache_read_tokens: None,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    };

    Ok((summary, built_turns))
}

pub(super) fn parse_molten_summary_fast(db_path: &Path, session_id: &str) -> Result<SessionSummary> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| AdapterError::Io(std::io::Error::other(e.to_string())))?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(25));

    let (row_id, title_raw, updated_ms, workspace): (i64, String, i64, String) = conn
        .query_row(
            "SELECT id, title, updated_at, workspace
             FROM sessions
             WHERE session_id = ?1",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(|e| AdapterError::Io(std::io::Error::other(e.to_string())))?;

    let turn_count: usize = conn
        .query_row(
            "SELECT COUNT(DISTINCT turn) FROM messages WHERE session = ?1",
            [row_id],
            |row| row.get::<_, i64>(0),
        )
        .ok()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0);

    let title = if !title_raw.trim().is_empty() {
        title_raw.trim().to_string()
    } else {
        session_id.to_string()
    };

    Ok(SessionSummary {
        id: session_id.to_string(),
        harness: HarnessKind::Cursor,
        title,
        cwd: workspace,
        file_path: encode_molten_path(db_path, session_id)
            .to_string_lossy()
            .into_owned(),
        updated_at: ms_epoch_to_rfc3339(updated_ms).unwrap_or_default(),
        turn_count,
        last_context_tokens: None,
        last_cache_read_tokens: None,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    })
}

