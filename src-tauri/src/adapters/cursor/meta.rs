use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use chrono::{DateTime, SecondsFormat};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::molten::{load_molten_archived_ids, molten_dir_from_user_dir};
use crate::adapters::{decode_file_uri, derive_title, file_stamp};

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

pub(super) fn ms_epoch_to_rfc3339(ms: i64) -> Option<String> {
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
