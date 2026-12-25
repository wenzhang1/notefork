use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use rusqlite::{Connection, OpenFlags};

use crate::adapters::{decode_file_uri, derive_title, file_stamp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntigravityConversationMeta {
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub is_subagent: bool,
}

#[derive(Default)]
struct CachedAntigravityMeta {
    agy_home: PathBuf,
    db_stamp: Option<(u64, Option<SystemTime>)>,
    meta: HashMap<String, AntigravityConversationMeta>,
}

/// Reads Antigravity conversation titles, workspace paths, and subagent flags from
/// `~/.gemini/antigravity/conversation_summaries.db` (strictly read-only, cached by `(len, mtime)`).
pub fn load_antigravity_metadata(
    antigravity_brain_root: &Path,
) -> HashMap<String, AntigravityConversationMeta> {
    let Some(agy_home) = antigravity_brain_root.parent() else {
        return HashMap::new();
    };
    let db_path = agy_home.join("conversation_summaries.db");
    let db_stamp = file_stamp(&db_path);
    if db_stamp.is_none() {
        return HashMap::new();
    }

    static CACHE: OnceLock<Mutex<CachedAntigravityMeta>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(CachedAntigravityMeta::default()));
    {
        let guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.agy_home == agy_home && guard.db_stamp == db_stamp {
            return guard.meta.clone();
        }
    }

    let mut meta: HashMap<String, AntigravityConversationMeta> = HashMap::new();
    if let Ok(conn) = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        let _ = conn.busy_timeout(std::time::Duration::from_millis(50));
        if let Ok(mut stmt) = conn.prepare(
            "SELECT conversation_id, COALESCE(title, ''), COALESCE(preview, ''), COALESCE(workspace_uris, ''), COALESCE(parent_conversation_id, ''), COALESCE(nesting_depth, 0) FROM conversation_summaries",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            }) {
                for row in rows.flatten() {
                    let (conv_id, title_raw, preview_raw, uris_raw, parent_id, nesting_depth) = row;
                    let title = [title_raw.as_str(), preview_raw.as_str()]
                        .into_iter()
                        .map(derive_title)
                        .find(|s| !s.is_empty());
                    let cwd = serde_json::from_str::<Vec<String>>(&uris_raw)
                        .ok()
                        .and_then(|arr| arr.into_iter().find_map(|u| decode_file_uri(&u)));
                    let is_subagent = nesting_depth > 0 || !parent_id.trim().is_empty();
                    meta.insert(
                        conv_id,
                        AntigravityConversationMeta {
                            title,
                            cwd,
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
    guard.agy_home = agy_home.to_path_buf();
    guard.db_stamp = db_stamp;
    guard.meta = meta.clone();
    meta
}

/// Reads metadata for both the Antigravity desktop app and the `agy` CLI, whose data
/// directories (`~/.gemini/antigravity/` and `~/.gemini/antigravity-cli/`) each contain
/// their own `conversation_summaries.db`.
pub fn load_antigravity_metadata_for_brains(
    antigravity_brain_roots: &[&Path],
) -> HashMap<String, AntigravityConversationMeta> {
    let mut merged = HashMap::new();
    for brain_root in antigravity_brain_roots {
        merged.extend(load_antigravity_metadata(brain_root));
    }
    merged
}
