use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use chrono::{DateTime, SecondsFormat};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::adapters::antigravity::HandoffPayload;
use crate::adapters::{
    extract_headings, file_mtime_rfc3339, parse_complete_lines, read_bounded_head_tail,
    truncate_chars, AdapterError, FileChangeTracker, Result,
};
use crate::models::{AssistantBlock, HarnessKind, SessionSummary, ToolCallSummary, Turn};

const SUMMARY_MAX_CHARS: usize = 240;
const TITLE_MAX_CHARS: usize = 80;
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

fn parse_molten_session(db_path: &Path, session_id: &str) -> Result<(SessionSummary, Vec<Turn>)> {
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

fn parse_molten_summary_fast(db_path: &Path, session_id: &str) -> Result<SessionSummary> {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorComposerMeta {
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub updated_at: Option<String>,
    pub is_subagent: bool,
}

#[derive(Default)]
struct CachedCursorMeta {
    user_dir: PathBuf,
    db_stamp: Option<(u64, Option<SystemTime>)>,
    wal_stamp: Option<(u64, Option<SystemTime>)>,
    meta: HashMap<String, CursorComposerMeta>,
}

fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn decode_file_uri(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    if without_scheme.is_empty() {
        return None;
    }
    Some(without_scheme.replace("%20", " "))
}

fn ms_epoch_to_rfc3339(ms: i64) -> Option<String> {
    if ms <= 0 {
        return None;
    }
    let dt = DateTime::from_timestamp_millis(ms)?;
    Some(dt.to_rfc3339_opts(SecondsFormat::Secs, true))
}

fn read_workspace_folder(cursor_user_dir: &Path, workspace_id: &str) -> Option<String> {
    let wid = workspace_id.trim();
    if wid.is_empty() || wid == "empty-window" {
        return None;
    }
    let ws_json = cursor_user_dir
        .join("workspaceStorage")
        .join(wid)
        .join("workspace.json");
    let raw = fs::read_to_string(&ws_json).ok()?;
    let val = serde_json::from_str::<Value>(&raw).ok()?;
    val.get("folder")
        .or_else(|| val.get("workspace"))
        .and_then(Value::as_str)
        .and_then(decode_file_uri)
}

fn read_workspace_active_composer(
    db_path: &Path,
    archived: &HashSet<String>,
) -> Option<String> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(25));
    let raw: String = conn
        .query_row(
            "SELECT value FROM ItemTable WHERE key = 'composer.composerData'",
            [],
            |row| row.get(0),
        )
        .ok()?;
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    for key in ["lastFocusedComposerIds", "selectedComposerIds"] {
        if let Some(arr) = parsed.get(key).and_then(Value::as_array) {
            for item in arr {
                if let Some(id) = item
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !archived.contains(*s))
                {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

fn read_molten_recent_active_session(
    cursor_user_dir: &Path,
    archived: &HashSet<String>,
) -> Option<String> {
    let app_support = cursor_user_dir.parent()?;
    let leveldb_dir = app_support
        .join("Partitions")
        .join("molten")
        .join("Local Storage")
        .join("leveldb");
    let entries = fs::read_dir(&leveldb_dir).ok()?;
    let mut files: Vec<(bool, SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        if ext != "log" && ext != "ldb" {
            continue;
        }
        let mtime = fs::metadata(&path)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        files.push((ext == "log", mtime, path));
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    const MARKER: &[u8] = b"molten-glass.recent-agents";
    for (_is_log, _mtime, path) in files {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let mut search_end = bytes.len();
        while let Some(pos) = bytes[..search_end]
            .windows(MARKER.len())
            .rposition(|w| w == MARKER)
        {
            let tail = &bytes[pos + MARKER.len()..search_end];
            if let Some(rel_open) = tail.iter().position(|&b| b == b'{') {
                let json_slice = &tail[rel_open..];
                if let Some(rel_close) = json_slice.iter().position(|&b| b == b'}') {
                    if let Ok(json_str) = std::str::from_utf8(&json_slice[..=rel_close]) {
                        if let Ok(val) = serde_json::from_str::<Value>(json_str) {
                            if let Some(arr) = val.get("order").and_then(Value::as_array) {
                                for item in arr {
                                    if let Some(id) = item
                                        .as_str()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty() && !archived.contains(*s))
                                    {
                                        return Some(id.to_string());
                                    }
                                }
                            }
                            if let Some(id) = val
                                .get("keptId")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty() && !archived.contains(*s))
                            {
                                return Some(id.to_string());
                            }
                        }
                    }
                }
            }
            search_end = pos;
        }
    }
    None
}

/// Detect the currently focused Cursor / Grok Build composer session ID.
///
/// Priority:
/// 1. `Partitions/molten/Local Storage/leveldb/*.log` (`molten-glass.recent-agents` -> `order[0]`)
///    which Grok Build updates live on every sidebar session switch.
/// 2. `molten/read-cursors.json` (most recently viewed non-archived Grok Build session)
/// 3. `molten/sidebar-state.json` `rankedAtMs` (most recently active non-archived session)
/// 4. Classic Cursor `workspaceStorage/*/state.vscdb` `composer.composerData.lastFocusedComposerIds`
///    (excluding any archived sessions).
pub fn detect_active_cursor_composer(
    cursor_user_dir: &Path,
    window_title_hint: Option<&str>,
) -> Option<String> {
    let archived = load_molten_archived_ids(cursor_user_dir);

    if let Some(active_id) = read_molten_recent_active_session(cursor_user_dir, &archived) {
        return Some(active_id);
    }

    if let Some(molten_dir) = molten_dir_from_user_dir(cursor_user_dir) {
        if let Ok(raw) = fs::read_to_string(molten_dir.join("read-cursors.json")) {
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                if let Some((best_id, _)) = map
                    .iter()
                    .filter(|(k, _)| !k.trim().is_empty() && !archived.contains(k.as_str()))
                    .filter_map(|(k, v)| v.as_i64().map(|ts| (k.clone(), ts)))
                    .max_by_key(|(_, ts)| *ts)
                {
                    return Some(best_id);
                }
            }
        }

        if let Ok(raw) = fs::read_to_string(molten_dir.join("sidebar-state.json")) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(ranked) = val.get("rankedAtMs").and_then(Value::as_object) {
                    if let Some((best_id, _)) = ranked
                        .iter()
                        .filter(|(k, _)| !k.trim().is_empty() && !archived.contains(k.as_str()))
                        .filter_map(|(k, v)| {
                            v.get("atMs").and_then(Value::as_i64).map(|ts| (k.clone(), ts))
                        })
                        .max_by_key(|(_, ts)| *ts)
                    {
                        return Some(best_id);
                    }
                }
            }
        }
    }

    let ws_root = cursor_user_dir.join("workspaceStorage");
    let entries = fs::read_dir(&ws_root).ok()?;
    let title_lower = window_title_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    struct WsCandidate {
        db_path: PathBuf,
        title_matched: bool,
        is_empty_window: bool,
        mtime: SystemTime,
    }

    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let db_path = dir.join("state.vscdb");
        if !db_path.is_file() {
            continue;
        }
        let wid = entry.file_name().to_string_lossy().into_owned();
        let is_empty_window = wid == "empty-window";
        let db_mtime = fs::metadata(&db_path)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let wal_mtime = fs::metadata(dir.join("state.vscdb-wal"))
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let mtime = db_mtime.max(wal_mtime);

        let title_matched = if let Some(ref title_lc) = title_lower {
            read_workspace_folder(cursor_user_dir, &wid)
                .and_then(|folder| {
                    Path::new(&folder)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase())
                })
                .is_some_and(|base| !base.is_empty() && title_lc.contains(&base))
        } else {
            false
        };

        candidates.push(WsCandidate {
            db_path,
            title_matched,
            is_empty_window,
            mtime,
        });
    }

    candidates.sort_by(|a, b| {
        b.title_matched
            .cmp(&a.title_matched)
            .then_with(|| a.is_empty_window.cmp(&b.is_empty_window))
            .then_with(|| b.mtime.cmp(&a.mtime))
    });

    for cand in candidates {
        if let Some(composer_id) = read_workspace_active_composer(&cand.db_path, &archived) {
            return Some(composer_id);
        }
    }
    None
}

/// Reads Cursor / Grok Build composer titles, workspace paths, timestamps, and subagent flags
/// from `~/Library/Application Support/Cursor/User/globalStorage/state.vscdb` (strictly read-only,
/// cached by `(state.vscdb, state.vscdb-wal)` stamps so repeated lookups cost ~0ms).
pub fn load_cursor_metadata(cursor_user_dir: &Path) -> HashMap<String, CursorComposerMeta> {
    let db_path = cursor_user_dir.join("globalStorage").join("state.vscdb");
    let wal_path = cursor_user_dir
        .join("globalStorage")
        .join("state.vscdb-wal");
    let db_stamp = file_stamp(&db_path);
    let wal_stamp = file_stamp(&wal_path);
    if db_stamp.is_none() {
        return HashMap::new();
    }

    static CACHE: OnceLock<Mutex<CachedCursorMeta>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(CachedCursorMeta::default()));
    {
        let guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.user_dir == cursor_user_dir
            && guard.db_stamp == db_stamp
            && guard.wal_stamp == wal_stamp
        {
            return guard.meta.clone();
        }
    }

    let mut meta: HashMap<String, CursorComposerMeta> = HashMap::new();
    let mut workspace_cache: HashMap<String, Option<String>> = HashMap::new();

    if let Ok(conn) = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        let _ = conn.busy_timeout(std::time::Duration::from_millis(50));
        if let Ok(mut stmt) = conn.prepare(
            "SELECT composerId, COALESCE(workspaceId, ''), COALESCE(lastUpdatedAt, createdAt, 0), COALESCE(isSubagent, 0), COALESCE(value, '') FROM composerHeaders",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (composer_id, workspace_id, updated_ms, is_subagent_raw, value_raw) = row;
                    let value_json = serde_json::from_str::<Value>(&value_raw).ok();
                    let title = value_json
                        .as_ref()
                        .and_then(|v| v.get("name").and_then(Value::as_str))
                        .map(derive_title)
                        .filter(|s| !s.is_empty());
                    let cwd = workspace_cache
                        .entry(workspace_id.clone())
                        .or_insert_with(|| read_workspace_folder(cursor_user_dir, &workspace_id))
                        .clone();
                    let updated_at = ms_epoch_to_rfc3339(updated_ms);
                    let is_subagent = is_subagent_raw != 0;

                    meta.insert(
                        composer_id,
                        CursorComposerMeta {
                            title,
                            cwd,
                            updated_at,
                            is_subagent,
                        },
                    );
                }
            }
        }
    }

    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.user_dir = cursor_user_dir.to_path_buf();
    guard.db_stamp = db_stamp;
    guard.wal_stamp = wal_stamp;
    guard.meta = meta.clone();
    meta
}

/// Performs an O(1) indexed lookup in `cursorDiskKV` for a single composer's `contextTokensUsed`.
pub fn load_cursor_context_tokens(cursor_user_dir: &Path, composer_id: &str) -> Option<u64> {
    if composer_id.is_empty() {
        return None;
    }
    let db_path = cursor_user_dir.join("globalStorage").join("state.vscdb");
    if !db_path.is_file() {
        return None;
    }
    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(50));
    let key = format!("composerData:{composer_id}");
    let raw: String = conn
        .query_row(
            "SELECT value FROM cursorDiskKV WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .ok()?;
    let val = serde_json::from_str::<Value>(&raw).ok()?;
    val.get("contextTokensUsed")
        .and_then(Value::as_u64)
        .or_else(|| {
            val.get("promptTokenBreakdown")
                .and_then(|b| b.get("totalUsedTokens"))
                .and_then(Value::as_u64)
        })
        .filter(|&n| n > 0)
}

fn strip_xml_block(input: &str, open_tag: &str, close_tag: &str) -> String {
    let mut out = input.to_string();
    while let Some(start) = out.find(open_tag) {
        if let Some(rel_end) = out[start + open_tag.len()..].find(close_tag) {
            let end = start + open_tag.len() + rel_end + close_tag.len();
            out.replace_range(start..end, "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out
}

fn extract_xml_tag_body<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)?;
    let inner = text[start..start + end].trim();
    (!inner.is_empty()).then_some(inner)
}

pub(crate) struct CleanedCursorUserInput {
    pub text: String,
    pub timestamp: String,
    pub address: Option<String>,
}

/// Cleans Cursor's `<timestamp>`, `<message_address>`, and `<user_query>` XML wrapper tags.
pub(crate) fn clean_cursor_user_text(raw: &str) -> CleanedCursorUserInput {
    let timestamp = extract_xml_tag_body(raw, "timestamp")
        .unwrap_or_default()
        .to_string();
    let address = extract_xml_tag_body(raw, "message_address").map(str::to_string);

    let text = if let Some(query) = extract_xml_tag_body(raw, "user_query") {
        query.to_string()
    } else {
        let mut s = raw.to_string();
        for (open, close) in [
            ("<timestamp>", "</timestamp>"),
            ("<message_address>", "</message_address>"),
            ("<attached_files>", "</attached_files>"),
            (
                "<open_and_recently_viewed_files>",
                "</open_and_recently_viewed_files>",
            ),
            ("<system_reminder>", "</system_reminder>"),
        ] {
            s = strip_xml_block(&s, open, close);
        }
        s.trim().to_string()
    };

    CleanedCursorUserInput {
        text,
        timestamp,
        address,
    }
}

fn extract_user_content_and_images(rec: &Value) -> Option<(CleanedCursorUserInput, Vec<String>)> {
    let content = rec.get("message")?.get("content")?;
    let mut text_parts = Vec::new();
    let mut images = Vec::new();
    let mut seen_images = HashSet::new();

    match content {
        Value::String(s) => {
            if !s.trim().is_empty() {
                text_parts.push(s.as_str());
            }
        }
        Value::Array(items) => {
            for item in items {
                match item.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = item.get("text").and_then(Value::as_str) {
                            if !t.trim().is_empty() {
                                text_parts.push(t);
                            }
                        }
                    }
                    Some("image") => {
                        if let Some(source) = item.get("source") {
                            if source.get("type").and_then(Value::as_str) == Some("base64") {
                                if let (Some(mime), Some(data)) = (
                                    source.get("media_type").and_then(Value::as_str),
                                    source.get("data").and_then(Value::as_str),
                                ) {
                                    if !mime.is_empty() && !data.is_empty() {
                                        let url = format!("data:{mime};base64,{data}");
                                        if seen_images.insert(url.clone()) {
                                            images.push(url);
                                        }
                                    }
                                }
                            }
                        } else if let Some(path) = item.get("path").and_then(Value::as_str) {
                            let trimmed = path.trim();
                            if !trimmed.is_empty() && seen_images.insert(trimmed.to_string()) {
                                images.push(trimmed.to_string());
                            }
                        }
                    }
                    Some("image_url" | "input_image") => {
                        let candidate = item
                            .get("image_url")
                            .and_then(|v| {
                                v.as_str()
                                    .or_else(|| v.get("url").and_then(Value::as_str))
                            })
                            .or_else(|| item.get("path").and_then(Value::as_str))
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        if let Some(src) = candidate {
                            if seen_images.insert(src.to_string()) {
                                images.push(src.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => return None,
    }

    let joined = text_parts.join("\n\n");
    let cleaned = clean_cursor_user_text(&joined);
    if cleaned.text.is_empty() && images.is_empty() {
        return None;
    }
    Some((cleaned, images))
}

fn summarize_tool_input(input: Option<&Value>) -> String {
    let Some(val) = input else {
        return String::new();
    };
    if let Some(s) = val.as_str() {
        return truncate_chars(s, SUMMARY_MAX_CHARS);
    }
    if let Some(obj) = val.as_object() {
        for key in [
            "command",
            "path",
            "file_path",
            "target_file",
            "pattern",
            "query",
            "url",
            "description",
        ] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                return truncate_chars(s, SUMMARY_MAX_CHARS);
            }
        }
    }
    let raw = serde_json::to_string(val).unwrap_or_default();
    truncate_chars(&raw, SUMMARY_MAX_CHARS)
}

fn derive_session_id(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            path.parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
        })
        .unwrap_or_default()
        .to_string()
}

fn derive_title(text: &str) -> String {
    let first_line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    truncate_chars(first_line, TITLE_MAX_CHARS)
}

struct WorkingTurn {
    id: String,
    index: usize,
    user_text: String,
    user_images: Vec<String>,
    assistant_blocks: Vec<AssistantBlock>,
    thinking_parts: Vec<String>,
    tool_calls: Vec<ToolCallSummary>,
    file_changes: FileChangeTracker,
    timestamp: String,
    native_anchor_id: String,
}

impl WorkingTurn {
    fn into_turn(mut self) -> Turn {
        let last_tool_idx = self
            .assistant_blocks
            .iter()
            .rposition(|b| matches!(b, AssistantBlock::ToolCall { .. }));

        if let Some(tool_pos) = last_tool_idx {
            let has_text_after_tool = self
                .assistant_blocks
                .iter()
                .enumerate()
                .any(|(i, b)| i > tool_pos && matches!(b, AssistantBlock::Text { .. }));
            if has_text_after_tool {
                for (i, block) in self.assistant_blocks.iter_mut().enumerate() {
                    if let AssistantBlock::Text {
                        is_intermediate, ..
                    } = block
                    {
                        *is_intermediate = i < tool_pos;
                    }
                }
            } else if let Some(last_text_idx) = self
                .assistant_blocks
                .iter()
                .rposition(|b| matches!(b, AssistantBlock::Text { .. }))
            {
                for (i, block) in self.assistant_blocks.iter_mut().enumerate() {
                    if let AssistantBlock::Text {
                        is_intermediate, ..
                    } = block
                    {
                        *is_intermediate = i != last_text_idx;
                    }
                }
            }
        }

        let assistant_markdown = self
            .assistant_blocks
            .iter()
            .filter_map(|b| match b {
                AssistantBlock::Text {
                    text,
                    is_intermediate: false,
                } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n\n");

        let headings = extract_headings(&assistant_markdown);
        let thinking_count = self.thinking_parts.len();
        let tool_call_count = self.tool_calls.len();
        let thinking = if self.thinking_parts.is_empty() {
            None
        } else {
            Some(self.thinking_parts.join("\n\n"))
        };

        Turn {
            id: self.id,
            index: self.index,
            user_text: self.user_text,
            user_images: self.user_images,
            assistant_blocks: self.assistant_blocks,
            assistant_markdown,
            headings,
            thinking,
            tool_calls: self.tool_calls,
            modified_files: self.file_changes.into_vec(),
            timestamp: self.timestamp,
            last_context_tokens: None,
            last_cache_read_tokens: None,
            total_output_tokens: None,
            is_before_compaction: false,
            is_truncated: false,
            native_anchor_id: self.native_anchor_id,
            thinking_count,
            tool_call_count,
            steps_lazy: false,
        }
    }
}

pub fn parse_cursor_session(path: &Path) -> Result<(SessionSummary, Vec<Turn>)> {
    if let Some((db_path, session_id)) = decode_molten_path(path) {
        return parse_molten_session(&db_path, &session_id);
    }
    let bytes = fs::read(path)?;
    let (lines, _consumed) = parse_complete_lines(&bytes);

    let mut turns: Vec<WorkingTurn> = Vec::new();
    let mut used_ids: HashSet<String> = HashSet::new();

    for (line_idx, line) in lines.into_iter().enumerate() {
        let Ok(rec) = serde_json::from_slice::<Value>(line) else {
            continue;
        };

        match rec.get("role").and_then(Value::as_str) {
            Some("user") => {
                let Some((cleaned, user_images)) = extract_user_content_and_images(&rec) else {
                    continue;
                };
                let index = turns.len() + 1;
                let id = cleaned
                    .address
                    .filter(|a| !used_ids.contains(a))
                    .unwrap_or_else(|| format!("turn-{index}"));
                used_ids.insert(id.clone());
                turns.push(WorkingTurn {
                    id: id.clone(),
                    index,
                    user_text: cleaned.text,
                    user_images,
                    assistant_blocks: Vec::new(),
                    thinking_parts: Vec::new(),
                    tool_calls: Vec::new(),
                    file_changes: FileChangeTracker::default(),
                    timestamp: cleaned.timestamp,
                    native_anchor_id: format!("line-{line_idx}"),
                });
            }
            Some("assistant") => {
                let Some(current) = turns.last_mut() else {
                    continue;
                };
                current.native_anchor_id = format!("line-{line_idx}");
                let Some(content) = rec.get("message").and_then(|m| m.get("content")) else {
                    continue;
                };
                match content {
                    Value::String(text) => {
                        if !text.trim().is_empty() {
                            current.assistant_blocks.push(AssistantBlock::Text {
                                text: text.clone(),
                                is_intermediate: false,
                            });
                        }
                    }
                    Value::Array(items) => {
                        for (item_idx, item) in items.iter().enumerate() {
                            match item.get("type").and_then(Value::as_str) {
                                Some("thinking") => {
                                    if let Some(t) = item
                                        .get("thinking")
                                        .or_else(|| item.get("text"))
                                        .and_then(Value::as_str)
                                    {
                                        if !t.trim().is_empty() {
                                            current.thinking_parts.push(t.to_string());
                                            current.assistant_blocks.push(
                                                AssistantBlock::Thinking {
                                                    text: t.to_string(),
                                                },
                                            );
                                        }
                                    }
                                }
                                Some("text") => {
                                    if let Some(t) = item.get("text").and_then(Value::as_str) {
                                        if !t.trim().is_empty() {
                                            current.assistant_blocks.push(AssistantBlock::Text {
                                                text: t.to_string(),
                                                is_intermediate: false,
                                            });
                                        }
                                    }
                                }
                                Some("tool_use") => {
                                    let id = item
                                        .get("id")
                                        .and_then(Value::as_str)
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_string)
                                        .unwrap_or_else(|| {
                                            format!("call-{line_idx}-{item_idx}")
                                        });
                                    let name = item
                                        .get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or("tool")
                                        .to_string();
                                    let input_summary =
                                        summarize_tool_input(item.get("input"));
                                    current.file_changes.record_tool_call(
                                        &name,
                                        item.get("input"),
                                        "",
                                    );
                                    let tool_call = ToolCallSummary {
                                        id,
                                        name,
                                        input_summary,
                                        output_summary: None,
                                        is_error: false,
                                    };
                                    current.tool_calls.push(tool_call.clone());
                                    current
                                        .assistant_blocks
                                        .push(AssistantBlock::ToolCall { tool_call });
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    let built_turns: Vec<Turn> = turns.into_iter().map(WorkingTurn::into_turn).collect();
    let id = derive_session_id(path);
    let title = built_turns
        .first()
        .map(|t| derive_title(&t.user_text))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.clone());
    let updated_at = file_mtime_rfc3339(path).unwrap_or_default();

    let summary = SessionSummary {
        id,
        harness: HarnessKind::Cursor,
        title,
        cwd: String::new(),
        file_path: path.to_string_lossy().into_owned(),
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

/// Fast bounded summary parser for Cursor / Grok Build `agent-transcripts/<id>/<id>.jsonl`
/// and Molten `molten-search-index.sqlite` sessions.
pub fn parse_cursor_summary_fast(path: &Path) -> Result<SessionSummary> {
    if let Some((db_path, session_id)) = decode_molten_path(path) {
        return parse_molten_summary_fast(&db_path, &session_id);
    }
    let (head, tail, _is_windowed) = read_bounded_head_tail(path)?;
    let (head_lines, _) = parse_complete_lines(&head);
    let (tail_lines, _) = parse_complete_lines(&tail);

    let mut valid_records = 0usize;
    let mut title: Option<String> = None;
    let mut turn_count = 0usize;

    for line in head_lines.into_iter().chain(tail_lines.into_iter()) {
        let Ok(rec) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        valid_records += 1;

        if rec.get("role").and_then(Value::as_str) == Some("user") {
            if let Some((cleaned, _images)) = extract_user_content_and_images(&rec) {
                turn_count += 1;
                if title.is_none() && !cleaned.text.is_empty() {
                    let derived = derive_title(&cleaned.text);
                    if !derived.is_empty() {
                        title = Some(derived);
                    }
                }
            }
        }
    }

    if valid_records == 0 {
        return Err(AdapterError::InvalidForkRequest(
            "no valid JSONL records in Cursor transcript".to_string(),
        ));
    }

    let id = derive_session_id(path);
    let title = title.unwrap_or_else(|| id.clone());
    let updated_at = file_mtime_rfc3339(path).unwrap_or_default();

    Ok(SessionSummary {
        id,
        harness: HarnessKind::Cursor,
        title,
        cwd: String::new(),
        file_path: path.to_string_lossy().into_owned(),
        updated_at,
        turn_count,
        last_context_tokens: None,
        last_cache_read_tokens: None,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    })
}

pub fn build_cursor_handoff(
    turns: &[Turn],
    selected_turn_ids: &[String],
    max_chars_warning: usize,
) -> HandoffPayload {
    crate::adapters::antigravity::build_antigravity_handoff(
        turns,
        selected_turn_ids,
        max_chars_warning,
    )
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{json, Value};
    use tempfile::tempdir;

    use super::*;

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
}
