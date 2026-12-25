use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::stream::is_codex_system_preamble;
use super::TITLE_MAX_CHARS;
use crate::adapters::{derive_title, file_stamp, truncate_chars};
use crate::models::Turn;

pub(super) fn format_subagent_title(nickname: Option<&str>, agent_path: Option<&str>) -> Option<String> {
    let nick = nickname.map(str::trim).filter(|s| !s.is_empty());
    let short_path = agent_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|p| p.trim_start_matches("/root/").trim_start_matches('/'));
    match (nick, short_path) {
        (Some(n), Some(p)) if !p.is_empty() => Some(truncate_chars(&format!("[Subagent · {n}] {p}"), TITLE_MAX_CHARS)),
        (Some(n), _) => Some(truncate_chars(&format!("[Subagent · {n}]"), TITLE_MAX_CHARS)),
        (None, Some(p)) if !p.is_empty() => Some(truncate_chars(&format!("[Subagent] {p}"), TITLE_MAX_CHARS)),
        _ => None,
    }
}

pub(super) fn extract_subagent_title_from_meta(payload: &Value) -> Option<String> {
    let spawn = payload
        .get("source")
        .and_then(|s| s.get("subagent"))
        .and_then(|s| s.get("thread_spawn"))?;
    let nick = spawn.get("agent_nickname").and_then(Value::as_str);
    let path = spawn.get("agent_path").and_then(Value::as_str);
    format_subagent_title(nick, path)
}

pub(super) fn derive_codex_title(turns: &[Turn], subagent_title: Option<&str>, fallback_id: &str) -> String {
    if let Some(real_prompt) = turns
        .iter()
        .map(|t| t.user_text.as_str())
        .find(|txt| !is_codex_system_preamble(txt))
    {
        let derived = derive_title(real_prompt);
        if !derived.is_empty() {
            return derived;
        }
    }
    if let Some(sub) = subagent_title.filter(|s| !s.is_empty()) {
        return sub.to_string();
    }
    turns
        .first()
        .map(|t| derive_title(&t.user_text))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| fallback_id.to_string())
}

#[derive(Default)]
struct CachedCodexMeta {
    codex_home: std::path::PathBuf,
    sqlite_stamp: Option<(u64, Option<SystemTime>)>,
    index_stamp: Option<(u64, Option<SystemTime>)>,
    titles: HashMap<String, String>,
    subagent_ids: HashSet<String>,
}

fn load_codex_metadata_cached(
    codex_sessions_root: &Path,
) -> (HashMap<String, String>, HashSet<String>) {
    let Some(codex_home) = codex_sessions_root.parent() else {
        return (HashMap::new(), HashSet::new());
    };
    let sqlite_path = codex_home.join("state_5.sqlite");
    let index_path = codex_home.join("session_index.jsonl");
    let sqlite_stamp = file_stamp(&sqlite_path);
    let index_stamp = file_stamp(&index_path);
    if sqlite_stamp.is_none() && index_stamp.is_none() {
        return (HashMap::new(), HashSet::new());
    }

    static CACHE: OnceLock<Mutex<CachedCodexMeta>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(CachedCodexMeta::default()));
    {
        let guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.codex_home == codex_home
            && guard.sqlite_stamp == sqlite_stamp
            && guard.index_stamp == index_stamp
        {
            return (guard.titles.clone(), guard.subagent_ids.clone());
        }
    }

    let mut titles: HashMap<String, String> = HashMap::new();
    let mut subagent_ids: HashSet<String> = HashSet::new();

    if sqlite_path.is_file() {
        if let Ok(conn) = Connection::open_with_flags(
            &sqlite_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            let _ = conn.busy_timeout(std::time::Duration::from_millis(50));
            if let Ok(mut stmt) = conn.prepare(
                "SELECT id, COALESCE(name, ''), COALESCE(title, ''), COALESCE(first_user_message, ''), agent_nickname, agent_path, COALESCE(source, '') FROM threads",
            ) {
                if let Ok(rows) = stmt.query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, String>(6)?,
                    ))
                }) {
                    for row in rows.flatten() {
                        let (id, name, title, first_msg, nick, agent_path, source) = row;
                        let is_subagent = source.contains("\"subagent\"")
                            || nick
                                .as_deref()
                                .is_some_and(|s| !s.trim().is_empty());
                        if is_subagent {
                            subagent_ids.insert(id.clone());
                        }
                        let candidate = [name.as_str(), title.as_str(), first_msg.as_str()]
                            .into_iter()
                            .find(|s| !s.trim().is_empty() && !is_codex_system_preamble(s))
                            .map(derive_title)
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                format_subagent_title(nick.as_deref(), agent_path.as_deref())
                            });
                        if let Some(t) = candidate {
                            titles.insert(id, t);
                        }
                    }
                }
            }
        }
    }

    if let Ok(raw) = fs::read_to_string(&index_path) {
        for line in raw.lines() {
            let Ok(val) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let Some(id) = val.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                continue;
            };
            if let Some(name) = val
                .get("thread_name")
                .and_then(Value::as_str)
                .map(derive_title)
                .filter(|s| !s.is_empty())
            {
                titles.insert(id.to_string(), name);
            }
        }
    }

    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.codex_home = codex_home.to_path_buf();
    guard.sqlite_stamp = sqlite_stamp;
    guard.index_stamp = index_stamp;
    guard.titles = titles.clone();
    guard.subagent_ids = subagent_ids.clone();
    (titles, subagent_ids)
}

/// Reads human-readable Codex session titles from `~/.codex/state_5.sqlite` (read-only) and
/// `~/.codex/session_index.jsonl`, cached by file `(len, mtime)` so repeated calls cost ~0ms.
pub fn load_codex_metadata_titles(codex_sessions_root: &Path) -> HashMap<String, String> {
    load_codex_metadata_cached(codex_sessions_root).0
}

/// Returns known Codex subagent thread UUIDs from `~/.codex/state_5.sqlite` (cached, ~0ms).
pub fn load_codex_subagent_ids(codex_sessions_root: &Path) -> HashSet<String> {
    load_codex_metadata_cached(codex_sessions_root).1
}

/// Extracts the trailing 36-char UUID from a Codex rollout filename (`rollout-...-<uuid>.jsonl`).
pub fn extract_codex_uuid_from_path(path: &Path) -> Option<&str> {
    let stem = path.file_stem()?.to_str()?;
    if stem.len() < 36 {
        return None;
    }
    let tail = &stem[stem.len() - 36..];
    if tail.len() == 36
        && tail.as_bytes()[8] == b'-'
        && tail.as_bytes()[13] == b'-'
        && tail.as_bytes()[18] == b'-'
        && tail.as_bytes()[23] == b'-'
        && tail
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-')
    {
        Some(tail)
    } else {
        None
    }
}
