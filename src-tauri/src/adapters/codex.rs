use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use chrono::Utc;
use memchr::memmem;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::adapters::{
    atomic_write, extract_headings, file_mtime_rfc3339, parse_complete_lines,
    read_bounded_head_tail, truncate_chars, AdapterError, FileChangeTracker, ForkedSessionResult,
    Result,
};
use crate::models::{
    AssistantBlock, HarnessKind, SessionSummary, ToolCallSummary, Turn, TurnStepsPayload,
};

const SUMMARY_MAX_CHARS: usize = 240;
const TITLE_MAX_CHARS: usize = 80;
/// Codex files at or above 1 MiB defer parsing of heavy `reasoning` (encrypted blobs),
/// `custom_tool_call`, and `custom_tool_call_output` payloads until a turn's steps are expanded.
pub const LAZY_STEPS_THRESHOLD_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct CodexIndexedSession {
    pub summary: SessionSummary,
    pub turns: Vec<Turn>,
    /// Per-turn `(byte_start, byte_end)` offsets in the JSONL file (parallel with `turns`).
    pub turn_byte_ranges: Vec<(u64, u64)>,
    /// Byte offset immediately after the last complete `\n`-terminated line parsed.
    pub parsed_offset: u64,
    /// Whether heavy steps were deferred for lazy per-turn seek loading.
    pub steps_lazy: bool,
    pub(crate) cursor: CodexStreamCursor,
}

#[derive(Debug, Clone)]
pub(crate) struct CodexStreamCursor {
    session_id: Option<String>,
    parent_thread_id: Option<String>,
    latest_cwd: Option<String>,
    latest_timestamp: Option<String>,
    turns: Vec<StreamWorkingTurn>,
    used_turn_ids: HashSet<String>,
    pending_preamble_start: Option<u64>,
    pending_turn_id: Option<String>,
    turn_completed: bool,
    line_idx: usize,
}

impl Default for CodexStreamCursor {
    fn default() -> Self {
        Self {
            session_id: None,
            parent_thread_id: None,
            latest_cwd: None,
            latest_timestamp: None,
            turns: Vec::new(),
            used_turn_ids: HashSet::new(),
            pending_preamble_start: None,
            pending_turn_id: None,
            turn_completed: true,
            line_idx: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct StreamWorkingTurn {
    id: String,
    index: usize,
    user_text: String,
    user_images: Vec<String>,
    assistant_blocks: Vec<AssistantBlock>,
    thinking_parts: Vec<String>,
    tool_calls: Vec<ToolCallSummary>,
    tool_call_locs: HashMap<String, (usize, usize)>,
    file_changes: FileChangeTracker,
    thinking_count: usize,
    tool_call_count: usize,
    /// Index into `assistant_blocks` after the last tool call (tracks `is_intermediate` even when tool calls are skipped lazily).
    last_tool_block_pos: Option<usize>,
    timestamp: String,
    last_context_tokens: Option<u64>,
    last_cache_read_tokens: Option<u64>,
    total_output_tokens: u64,
    saw_usage: bool,
    is_before_compaction: bool,
    native_anchor_id: String,
    byte_start: u64,
    byte_end: u64,
}

impl StreamWorkingTurn {
    fn to_turn(&self, steps_lazy: bool) -> Turn {
        let mut assistant_blocks = self.assistant_blocks.clone();

        if let Some(tool_pos) = self.last_tool_block_pos {
            let has_text_after_tool = assistant_blocks
                .iter()
                .enumerate()
                .any(|(i, b)| i >= tool_pos && matches!(b, AssistantBlock::Text { .. }));
            if has_text_after_tool {
                for (i, block) in assistant_blocks.iter_mut().enumerate() {
                    if let AssistantBlock::Text {
                        is_intermediate, ..
                    } = block
                    {
                        *is_intermediate = i < tool_pos;
                    }
                }
            } else if let Some(last_text_idx) = assistant_blocks
                .iter()
                .rposition(|b| matches!(b, AssistantBlock::Text { .. }))
            {
                for (i, block) in assistant_blocks.iter_mut().enumerate() {
                    if let AssistantBlock::Text {
                        is_intermediate, ..
                    } = block
                    {
                        *is_intermediate = i != last_text_idx;
                    }
                }
            }
        }

        let assistant_markdown = assistant_blocks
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
        let thinking = if steps_lazy || self.thinking_parts.is_empty() {
            None
        } else {
            Some(self.thinking_parts.join("\n\n"))
        };
        let tool_calls = if steps_lazy {
            Vec::new()
        } else {
            self.tool_calls.clone()
        };

        Turn {
            id: self.id.clone(),
            index: self.index,
            user_text: self.user_text.clone(),
            user_images: self.user_images.clone(),
            assistant_blocks,
            assistant_markdown,
            headings,
            thinking,
            tool_calls,
            modified_files: self.file_changes.clone().into_vec(),
            timestamp: self.timestamp.clone(),
            last_context_tokens: self.last_context_tokens,
            last_cache_read_tokens: self.last_cache_read_tokens,
            total_output_tokens: self.saw_usage.then_some(self.total_output_tokens),
            is_before_compaction: self.is_before_compaction,
            is_truncated: false,
            native_anchor_id: self.native_anchor_id.clone(),
            thinking_count: self.thinking_count,
            tool_call_count: self.tool_call_count,
            steps_lazy: steps_lazy && (self.thinking_count > 0 || self.tool_call_count > 0),
        }
    }
}

/// Typed minimal envelope for fast display parsing (serde automatically skips unknown giant fields
/// such as `encrypted_content` without allocating them).
#[derive(Deserialize)]
struct FastEnvelope {
    #[serde(rename = "type")]
    rec_type: Option<String>,
    timestamp: Option<String>,
    uuid: Option<String>,
    id: Option<String>,
    cwd: Option<String>,
    usage: Option<FastUsage>,
    payload: Option<FastPayload>,
}

#[derive(Deserialize)]
struct FastPayload {
    #[serde(rename = "type")]
    payload_type: Option<String>,
    id: Option<String>,
    session_id: Option<String>,
    parent_thread_id: Option<String>,
    turn_id: Option<String>,
    cwd: Option<String>,
    role: Option<String>,
    content: Option<Value>,
    message: Option<String>,
    text: Option<String>,
    usage: Option<FastUsage>,
}

#[derive(Deserialize)]
struct FastUsage {
    input_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

pub(crate) fn is_codex_system_preamble(text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "# AGENTS.md instructions",
        "<INSTRUCTIONS>",
        "<environment_context>",
        "<permissions instructions>",
        "<user_instructions>",
        "<collaboration_mode>",
        "<turn_aborted>",
        "<subagent_notification>",
        "<codex_internal_context",
        "<AGENTS.md",
    ];
    PREFIXES.iter().any(|p| trimmed.starts_with(p))
}

fn is_codex_continuation_notice(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("<codex_internal_context")
        || trimmed.starts_with("<subagent_notification>")
        || trimmed.starts_with("<turn_aborted>")
}

fn format_codex_question_reply(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let open = "<send_user_message_question_reply>";
    let close = "</send_user_message_question_reply>";
    let start = trimmed.find(open)? + open.len();
    let end = trimmed[start..].find(close)?;
    let json_body = trimmed[start..start + end].trim();
    let items = serde_json::from_str::<Vec<Value>>(json_body).ok()?;
    let mut answers = Vec::new();
    for item in items {
        if let Some(ans) = item
            .get("answer")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            answers.push(ans.to_string());
        }
    }
    (!answers.is_empty()).then(|| answers.join("\n\n"))
}

fn format_subagent_title(nickname: Option<&str>, agent_path: Option<&str>) -> Option<String> {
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

fn extract_subagent_title_from_meta(payload: &Value) -> Option<String> {
    let spawn = payload
        .get("source")
        .and_then(|s| s.get("subagent"))
        .and_then(|s| s.get("thread_spawn"))?;
    let nick = spawn.get("agent_nickname").and_then(Value::as_str);
    let path = spawn.get("agent_path").and_then(Value::as_str);
    format_subagent_title(nick, path)
}

fn derive_codex_title(turns: &[Turn], subagent_title: Option<&str>, fallback_id: &str) -> String {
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

fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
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

/// Strips inline `<image ...>...</image>` XML wrappers from Codex user messages and extracts
/// their `path="..."` targets into a deduplicated image list.
pub(crate) fn strip_codex_image_tags(raw: &str) -> (String, Vec<String>) {
    let mut cleaned = String::with_capacity(raw.len());
    let mut images = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = raw[cursor..].find("<image") {
        let tag_start = cursor + rel_start;
        // Ensure `<image` is followed by whitespace, `>`, or `/` (not `<images`).
        let after_name = tag_start + "<image".len();
        let next_byte = raw.as_bytes().get(after_name).copied();
        if !matches!(next_byte, Some(b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')) {
            cleaned.push_str(&raw[cursor..after_name]);
            cursor = after_name;
            continue;
        }

        let Some(rel_open_end) = raw[after_name..].find('>') else {
            break;
        };
        let open_end = after_name + rel_open_end;
        let attrs = &raw[after_name..open_end];
        let is_self_closing = attrs.trim_end().ends_with('/');

        if let Some(path) = extract_xml_attr(attrs, "path") {
            let trimmed = path.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                images.push(trimmed.to_string());
            }
        }

        cleaned.push_str(&raw[cursor..tag_start]);

        if is_self_closing {
            cursor = open_end + 1;
        } else if let Some(rel_close) = raw[open_end + 1..].find("</image>") {
            cursor = open_end + 1 + rel_close + "</image>".len();
        } else {
            cursor = open_end + 1;
        }
    }

    cleaned.push_str(&raw[cursor..]);

    // Collapse runs of 3+ newlines left behind after stripping image blocks.
    let mut normalized = String::with_capacity(cleaned.len());
    let mut consecutive_newlines = 0usize;
    for ch in cleaned.trim().chars() {
        if ch == '\n' {
            consecutive_newlines += 1;
            if consecutive_newlines <= 2 {
                normalized.push(ch);
            }
        } else {
            consecutive_newlines = 0;
            normalized.push(ch);
        }
    }

    (normalized, images)
}

fn extract_xml_attr<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    let double_pat = format!("{key}=\"");
    if let Some(pos) = attrs.find(&double_pat) {
        let start = pos + double_pat.len();
        if let Some(end) = attrs[start..].find('"') {
            return Some(&attrs[start..start + end]);
        }
    }
    let single_pat = format!("{key}='");
    if let Some(pos) = attrs.find(&single_pat) {
        let start = pos + single_pat.len();
        if let Some(end) = attrs[start..].find('\'') {
            return Some(&attrs[start..start + end]);
        }
    }
    None
}

fn extract_codex_user_text_and_images(
    content: Option<&Value>,
    allowed_types: &[&str],
) -> Option<(String, Vec<String>)> {
    let content_val = content?;
    let mut images = Vec::new();
    let mut seen = HashSet::new();

    if let Value::Array(items) = content_val {
        for item in items {
            let item_type = item.get("type").and_then(Value::as_str);
            if matches!(item_type, Some("input_image" | "image" | "image_url")) {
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
                    if seen.insert(src.to_string()) {
                        images.push(src.to_string());
                    }
                }
            }
        }
    }

    let raw_text = extract_content_text(Some(content_val), allowed_types).unwrap_or_default();
    let (cleaned_text, tag_images) = strip_codex_image_tags(&raw_text);
    let cleaned_text = format_codex_question_reply(&cleaned_text).unwrap_or(cleaned_text);
    for img in tag_images {
        if seen.insert(img.clone()) {
            images.push(img);
        }
    }

    if cleaned_text.is_empty() && images.is_empty() {
        None
    } else {
        Some((cleaned_text, images))
    }
}

/// Streaming SIMD-prefiltered Codex parser supporting incremental tail appends and lazy steps.
pub fn parse_codex_indexed(path: &Path) -> Result<CodexIndexedSession> {
    parse_codex_indexed_incremental(path, None)
}

pub fn parse_codex_indexed_incremental(
    path: &Path,
    existing: Option<&CodexIndexedSession>,
) -> Result<CodexIndexedSession> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();

    let (mut cursor, mut offset, steps_lazy) = match existing {
        Some(prev) if file_len >= prev.parsed_offset => {
            file.seek(SeekFrom::Start(prev.parsed_offset))?;
            (prev.cursor.clone(), prev.parsed_offset, prev.steps_lazy)
        }
        _ => (
            CodexStreamCursor::default(),
            0u64,
            file_len >= LAZY_STEPS_THRESHOLD_BYTES,
        ),
    };

    let find_compacted = memmem::Finder::new(b"\"compacted\"");
    let find_context_compacted = memmem::Finder::new(b"\"context_compacted\"");
    let find_world_state = memmem::Finder::new(b"\"world_state\"");
    let find_thread_settings = memmem::Finder::new(b"\"thread_settings_applied\"");
    let find_event_msg = memmem::Finder::new(b"\"event_msg\"");
    let find_task_started = memmem::Finder::new(b"\"task_started\"");
    let find_task_complete = memmem::Finder::new(b"\"task_complete\"");
    let find_response_item = memmem::Finder::new(b"\"response_item\"");
    let find_custom_tool_output = memmem::Finder::new(b"\"custom_tool_call_output\"");
    let find_fn_call_output = memmem::Finder::new(b"\"function_call_output\"");
    let find_reasoning = memmem::Finder::new(b"\"reasoning\"");
    let find_custom_tool_call = memmem::Finder::new(b"\"custom_tool_call\"");
    let find_fn_call = memmem::Finder::new(b"\"function_call\"");

    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut raw_buf = Vec::with_capacity(8192);

    loop {
        raw_buf.clear();
        let bytes_read = reader.read_until(b'\n', &mut raw_buf)?;
        if bytes_read == 0 {
            break;
        }
        // Leave incomplete trailing line (no trailing `\n`) unconsumed so live writes don't corrupt state.
        if *raw_buf.last().unwrap_or(&0) != b'\n' {
            break;
        }

        let line_start = offset;
        offset += bytes_read as u64;
        let line_end = offset;

        let trimmed = raw_buf
            .strip_suffix(b"\n")
            .unwrap_or(&raw_buf)
            .strip_suffix(b"\r")
            .unwrap_or(&raw_buf[..raw_buf.len().saturating_sub(1)]);
        if trimmed.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }

        let idx = cursor.line_idx;
        cursor.line_idx += 1;

        // 1. Fast compaction check (skips ~40 MB compacted blob payloads with zero serde_json!)
        if (find_compacted.find(trimmed).is_some()
            && (memmem::find(trimmed, b"\"type\":\"compacted\"").is_some()
                || memmem::find(trimmed, b"\"type\": \"compacted\"").is_some()))
            || (find_event_msg.find(trimmed).is_some()
                && find_context_compacted.find(trimmed).is_some())
        {
            for turn in &mut cursor.turns {
                turn.is_before_compaction = true;
            }
            cursor.pending_preamble_start = None;
            cursor.pending_turn_id = None;
            cursor.turn_completed = true;
            continue;
        }

        // 2. Skip pure noise records (world_state, thread_settings_applied, event_msg other than task_started/task_complete)
        if find_world_state.find(trimmed).is_some()
            || find_thread_settings.find(trimmed).is_some()
        {
            continue;
        }
        if find_event_msg.find(trimmed).is_some()
            && find_task_started.find(trimmed).is_none()
            && find_task_complete.find(trimmed).is_none()
        {
            continue;
        }

        // 3. In lazy_steps mode (files >= 1 MiB), bypass serde_json for heavy tool outputs,
        //    encrypted reasoning blobs, and tool calls — recording exact counts & byte ranges.
        if steps_lazy && find_response_item.find(trimmed).is_some() {
            if find_custom_tool_output.find(trimmed).is_some()
                || find_fn_call_output.find(trimmed).is_some()
            {
                if cursor.pending_preamble_start.is_none() {
                    if let Some(current) = cursor.turns.last_mut() {
                        current.byte_end = line_end;
                        current.native_anchor_id = format!("line-{idx}");
                    }
                }
                continue;
            }
            if find_reasoning.find(trimmed).is_some()
                && memmem::find(trimmed, b"\"type\":\"reasoning\"").is_some()
            {
                if cursor.pending_preamble_start.is_none() {
                    if let Some(current) = cursor.turns.last_mut() {
                        current.thinking_count += 1;
                        current.byte_end = line_end;
                        current.native_anchor_id = format!("line-{idx}");
                    }
                }
                continue;
            }
            if (find_custom_tool_call.find(trimmed).is_some()
                && memmem::find(trimmed, b"\"type\":\"custom_tool_call\"").is_some())
                || (find_fn_call.find(trimmed).is_some()
                    && memmem::find(trimmed, b"\"type\":\"function_call\"").is_some())
            {
                if cursor.pending_preamble_start.is_none() {
                    let cwd_snapshot = cursor.latest_cwd.clone().unwrap_or_default();
                    if let Some(current) = cursor.turns.last_mut() {
                        current.tool_call_count += 1;
                        current.last_tool_block_pos = Some(current.assistant_blocks.len());
                        current.byte_end = line_end;
                        current.native_anchor_id = format!("line-{idx}");
                        if memmem::find(trimmed, b"apply_patch").is_some()
                            || memmem::find(trimmed, b"write_file").is_some()
                            || memmem::find(trimmed, b"edit_file").is_some()
                        {
                            if let Ok(rec) = serde_json::from_slice::<Value>(trimmed) {
                                if let Some(payload) = rec.get("payload") {
                                    let name = payload
                                        .get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default();
                                    let raw_args = payload
                                        .get("input")
                                        .or_else(|| payload.get("arguments"));
                                    current
                                        .file_changes
                                        .record_tool_call(name, raw_args, &cwd_snapshot);
                                }
                            }
                        }
                    }
                }
                continue;
            }
        }

        // For non-lazy files that still have tool calls/reasoning, fall back to full Value only on those lines
        if !steps_lazy
            && find_response_item.find(trimmed).is_some()
            && (find_reasoning.find(trimmed).is_some()
                || find_custom_tool_call.find(trimmed).is_some()
                || find_fn_call.find(trimmed).is_some()
                || find_custom_tool_output.find(trimmed).is_some()
                || find_fn_call_output.find(trimmed).is_some())
        {
            if let Ok(rec) = serde_json::from_slice::<Value>(trimmed) {
                apply_inline_step_value(&mut cursor, &rec, idx, line_end);
            }
            continue;
        }

        let Ok(env) = serde_json::from_slice::<FastEnvelope>(trimmed) else {
            continue;
        };

        if let Some(ts) = env.timestamp.as_deref().filter(|s| !s.is_empty()) {
            cursor.latest_timestamp = Some(ts.to_string());
        }
        if let Some(c) = env
            .payload
            .as_ref()
            .and_then(|p| p.cwd.as_deref())
            .filter(|s| !s.is_empty())
            .or_else(|| env.cwd.as_deref().filter(|s| !s.is_empty()))
        {
            cursor.latest_cwd = Some(c.to_string());
        }

        let anchor_id = fast_anchor_id(&env, idx);

        match env.rec_type.as_deref() {
            Some("session_meta") => {
                if let Some(payload) = env.payload.as_ref() {
                    if cursor.session_id.is_none() {
                        cursor.session_id = payload
                            .id
                            .as_deref()
                            .or(payload.session_id.as_deref())
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                    }
                    if cursor.parent_thread_id.is_none() {
                        cursor.parent_thread_id = payload
                            .parent_thread_id
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                    }
                }
            }
            Some("turn_context") => {
                let payload_turn_id = env
                    .payload
                    .as_ref()
                    .and_then(|p| p.turn_id.as_deref())
                    .filter(|s| !s.is_empty());
                let starts_new_turn = cursor.turn_completed
                    || cursor.turns.is_empty()
                    || cursor.pending_preamble_start.is_some()
                    || payload_turn_id.is_some_and(|tid| {
                        cursor.turns.last().is_some_and(|cur| cur.id != tid)
                    });
                if starts_new_turn {
                    cursor.pending_preamble_start.get_or_insert(line_start);
                    if let Some(tid) = payload_turn_id {
                        cursor.pending_turn_id = Some(tid.to_string());
                    }
                } else if let Some(current) = cursor.turns.last_mut() {
                    current.native_anchor_id = anchor_id;
                    current.byte_end = line_end;
                }
            }
            Some("response_item") => {
                let Some(payload) = env.payload.as_ref() else {
                    continue;
                };
                match payload.payload_type.as_deref() {
                    Some("message") => match payload.role.as_deref() {
                        Some("user") => {
                            if let Some((user_text, user_images)) =
                                extract_codex_user_text_and_images(
                                    payload.content.as_ref(),
                                    &["input_text", "text"],
                                )
                            {
                                if user_images.is_empty() && is_codex_system_preamble(&user_text) {
                                    if is_codex_continuation_notice(&user_text) {
                                        cursor.pending_preamble_start = None;
                                        cursor.pending_turn_id = None;
                                        if let Some(current) = cursor.turns.last_mut() {
                                            current.byte_end = line_end;
                                            current.native_anchor_id = anchor_id;
                                        }
                                    }
                                    continue;
                                }
                                let candidate_id = cursor
                                    .pending_turn_id
                                    .take()
                                    .or_else(|| {
                                        payload
                                            .turn_id
                                            .as_deref()
                                            .or(payload.id.as_deref())
                                            .filter(|s| !s.is_empty())
                                            .map(str::to_string)
                                    })
                                    .filter(|id| !cursor.used_turn_ids.contains(id))
                                    .unwrap_or_else(|| format!("turn-{}", cursor.turns.len() + 1));
                                cursor.used_turn_ids.insert(candidate_id.clone());

                                let turn_byte_start =
                                    cursor.pending_preamble_start.take().unwrap_or(line_start);
                                let timestamp = env.timestamp.unwrap_or_default();

                                cursor.turns.push(StreamWorkingTurn {
                                    id: candidate_id,
                                    index: cursor.turns.len() + 1,
                                    user_text,
                                    user_images,
                                    assistant_blocks: Vec::new(),
                                    thinking_parts: Vec::new(),
                                    tool_calls: Vec::new(),
                                    tool_call_locs: HashMap::new(),
                                    file_changes: FileChangeTracker::default(),
                                    thinking_count: 0,
                                    tool_call_count: 0,
                                    last_tool_block_pos: None,
                                    timestamp,
                                    last_context_tokens: None,
                                    last_cache_read_tokens: None,
                                    total_output_tokens: 0,
                                    saw_usage: false,
                                    is_before_compaction: false,
                                    native_anchor_id: anchor_id,
                                    byte_start: turn_byte_start,
                                    byte_end: line_end,
                                });
                                cursor.turn_completed = false;
                            }
                        }
                        Some("assistant") => {
                            if cursor.pending_preamble_start.is_none() {
                                if let Some(current) = cursor.turns.last_mut() {
                                    current.native_anchor_id = anchor_id;
                                    current.byte_end = line_end;
                                    if current.timestamp.is_empty() {
                                        if let Some(ts) = env.timestamp.as_deref() {
                                            current.timestamp = ts.to_string();
                                        }
                                    }
                                    if let Some(text) = extract_content_text(
                                        payload.content.as_ref(),
                                        &["output_text", "text"],
                                    ) {
                                        current.assistant_blocks.push(AssistantBlock::Text {
                                            text,
                                            is_intermediate: false,
                                        });
                                    }
                                }
                            }
                        }
                        _ => {}
                    },
                    Some("agent_message") => {
                        if cursor.pending_preamble_start.is_none() {
                            if let Some(current) = cursor.turns.last_mut() {
                                current.native_anchor_id = anchor_id;
                                current.byte_end = line_end;
                                if current.timestamp.is_empty() {
                                    if let Some(ts) = env.timestamp.as_deref() {
                                        current.timestamp = ts.to_string();
                                    }
                                }
                                let text = payload
                                    .message
                                    .as_deref()
                                    .or(payload.text.as_deref())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                                    .or_else(|| {
                                        extract_content_text(
                                            payload.content.as_ref(),
                                            &["output_text", "text"],
                                        )
                                    });
                                if let Some(t) = text {
                                    current.assistant_blocks.push(AssistantBlock::Text {
                                        text: t,
                                        is_intermediate: false,
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Some("token_usage_record") => {
                if cursor.pending_preamble_start.is_none() {
                    if let Some(current) = cursor.turns.last_mut() {
                        current.native_anchor_id = anchor_id;
                        current.byte_end = line_end;
                        if let Some(usage) = env
                            .payload
                            .as_ref()
                            .and_then(|p| p.usage.as_ref())
                            .or(env.usage.as_ref())
                        {
                            current.last_context_tokens = Some(usage.input_tokens.unwrap_or(0));
                            current.last_cache_read_tokens =
                                Some(usage.cached_input_tokens.unwrap_or(0));
                            current.total_output_tokens += usage.output_tokens.unwrap_or(0);
                            current.saw_usage = true;
                        }
                    }
                }
            }
            Some("event_msg") => {
                if let Some(payload) = env.payload.as_ref() {
                    match payload.payload_type.as_deref() {
                        Some("task_started") => {
                            cursor.pending_preamble_start.get_or_insert(line_start);
                            if let Some(tid) = payload.turn_id.as_deref().filter(|s| !s.is_empty())
                            {
                                cursor.pending_turn_id = Some(tid.to_string());
                            }
                        }
                        Some("task_complete") => {
                            if cursor.pending_preamble_start.is_none() {
                                if let Some(current) = cursor.turns.last_mut() {
                                    current.native_anchor_id = anchor_id;
                                    current.byte_end = line_end;
                                    cursor.turn_completed = true;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    let id = cursor
        .session_id
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    let cwd = cursor.latest_cwd.clone().unwrap_or_default();
    let updated_at = cursor
        .latest_timestamp
        .clone()
        .or_else(|| file_mtime_rfc3339(path))
        .unwrap_or_default();

    let turns: Vec<Turn> = cursor
        .turns
        .iter()
        .map(|wt| wt.to_turn(steps_lazy))
        .collect();
    let turn_byte_ranges: Vec<(u64, u64)> = cursor
        .turns
        .iter()
        .map(|wt| (wt.byte_start, wt.byte_end))
        .collect();

    let title = derive_codex_title(&turns, None, &id);

    let (last_context_tokens, last_cache_read_tokens) = turns
        .iter()
        .rev()
        .find(|t| t.last_context_tokens.is_some())
        .map(|t| (t.last_context_tokens, t.last_cache_read_tokens))
        .unwrap_or((None, None));

    let summary = SessionSummary {
        id,
        harness: HarnessKind::Codex,
        title,
        cwd,
        file_path: path.to_string_lossy().into_owned(),
        updated_at,
        turn_count: turns.len(),
        last_context_tokens,
        last_cache_read_tokens,
        branch_parent_id: cursor.parent_thread_id.clone(),
        branch_label: None,
        worktree_path: None,
    };

    Ok(CodexIndexedSession {
        summary,
        turns,
        turn_byte_ranges,
        parsed_offset: offset,
        steps_lazy,
        cursor,
    })
}

fn fast_anchor_id(env: &FastEnvelope, idx: usize) -> String {
    if let Some(s) = env
        .uuid
        .as_deref()
        .or(env.id.as_deref())
        .filter(|s| !s.is_empty())
    {
        return s.to_string();
    }
    if let Some(payload) = env.payload.as_ref() {
        if let Some(s) = payload
            .turn_id
            .as_deref()
            .or(payload.id.as_deref())
            .filter(|s| !s.is_empty())
        {
            return s.to_string();
        }
    }
    format!("line-{idx}")
}

fn apply_inline_step_value(
    cursor: &mut CodexStreamCursor,
    rec: &Value,
    idx: usize,
    line_end: u64,
) {
    if let Some(ts) = rec_timestamp(rec) {
        cursor.latest_timestamp = Some(ts.to_string());
    }
    if let Some(c) = record_cwd(rec) {
        cursor.latest_cwd = Some(c.to_string());
    }
    if cursor.pending_preamble_start.is_some() {
        return;
    }
    let cwd_snapshot = cursor.latest_cwd.clone().unwrap_or_default();
    let Some(current) = cursor.turns.last_mut() else {
        return;
    };
    let Some(payload) = rec.get("payload") else {
        return;
    };

    match payload.get("type").and_then(Value::as_str) {
        Some("reasoning") => {
            current.native_anchor_id = record_anchor_id(rec, idx);
            current.byte_end = line_end;
            if let Some(text) = extract_reasoning_text(payload) {
                current.thinking_count += 1;
                current.thinking_parts.push(text.clone());
                current
                    .assistant_blocks
                    .push(AssistantBlock::Thinking { text });
            }
        }
        Some("custom_tool_call") | Some("function_call") => {
            current.native_anchor_id = record_anchor_id(rec, idx);
            current.byte_end = line_end;
            let id = payload
                .get("call_id")
                .or_else(|| payload.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let raw_args = payload.get("input").or_else(|| payload.get("arguments"));
            let input_summary = summarize_value(raw_args);
            current
                .file_changes
                .record_tool_call(&name, raw_args, &cwd_snapshot);
            let tool_call = ToolCallSummary {
                id: id.clone(),
                name,
                input_summary,
                output_summary: None,
                is_error: false,
            };
            let tc_idx = current.tool_calls.len();
            let block_idx = current.assistant_blocks.len();
            current.tool_call_count += 1;
            current.last_tool_block_pos = Some(block_idx);
            current.tool_calls.push(tool_call.clone());
            current
                .assistant_blocks
                .push(AssistantBlock::ToolCall { tool_call });
            if !id.is_empty() {
                current.tool_call_locs.insert(id, (tc_idx, block_idx));
            }
        }
        Some("custom_tool_call_output") | Some("function_call_output") => {
            current.native_anchor_id = record_anchor_id(rec, idx);
            current.byte_end = line_end;
            let Some(call_id) = payload
                .get("call_id")
                .or_else(|| payload.get("id"))
                .and_then(Value::as_str)
            else {
                return;
            };
            let Some(&(tc_idx, block_idx)) = current.tool_call_locs.get(call_id) else {
                return;
            };
            let output = payload.get("output");
            let output_summary = output.map(summarize_output_value);
            let is_error = payload
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| output.is_some_and(output_has_nonzero_exit));
            if let Some(tc) = current.tool_calls.get_mut(tc_idx) {
                tc.output_summary = output_summary.clone();
                tc.is_error = is_error;
            }
            if let Some(AssistantBlock::ToolCall { tool_call }) =
                current.assistant_blocks.get_mut(block_idx)
            {
                tool_call.output_summary = output_summary;
                tool_call.is_error = is_error;
            }
        }
        _ => {}
    }
}

/// On-demand seek parser that extracts thinking summaries and tool calls for a SINGLE turn's
/// `[byte_start..byte_end]` range in a large Codex rollout without scanning the rest of the file.
pub fn parse_codex_turn_steps(
    path: &Path,
    turn_id: &str,
    byte_start: u64,
    byte_end: u64,
) -> Result<TurnStepsPayload> {
    if byte_end <= byte_start {
        return Ok(TurnStepsPayload {
            turn_id: turn_id.to_string(),
            thinkings: Vec::new(),
            tool_calls: Vec::new(),
        });
    }

    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(byte_start))?;
    let slice_len = (byte_end - byte_start) as usize;
    let mut chunk = vec![0u8; slice_len];
    file.read_exact(&mut chunk)?;

    let find_response_item = memmem::Finder::new(b"\"response_item\"");
    let find_reasoning = memmem::Finder::new(b"\"reasoning\"");
    let find_custom_tool = memmem::Finder::new(b"\"custom_tool_call\"");
    let find_fn_call = memmem::Finder::new(b"\"function_call\"");
    let find_custom_output = memmem::Finder::new(b"\"custom_tool_call_output\"");
    let find_fn_output = memmem::Finder::new(b"\"function_call_output\"");

    let mut thinkings: Vec<String> = Vec::new();
    let mut tool_calls: Vec<ToolCallSummary> = Vec::new();
    let mut call_idx_by_id: HashMap<String, usize> = HashMap::new();

    for raw_line in chunk.split(|&b| b == b'\n') {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if line.is_empty() || find_response_item.find(line).is_none() {
            continue;
        }
        let is_step = find_reasoning.find(line).is_some()
            || find_custom_tool.find(line).is_some()
            || find_fn_call.find(line).is_some()
            || find_custom_output.find(line).is_some()
            || find_fn_output.find(line).is_some();
        if !is_step {
            continue;
        }
        let Ok(rec) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if rec_type(&rec) != Some("response_item") {
            continue;
        }
        let Some(payload) = rec.get("payload") else {
            continue;
        };
        match payload.get("type").and_then(Value::as_str) {
            Some("reasoning") => {
                if let Some(text) = extract_reasoning_text(payload) {
                    thinkings.push(text);
                }
            }
            Some("custom_tool_call") | Some("function_call") => {
                let id = payload
                    .get("call_id")
                    .or_else(|| payload.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let name = payload
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let input_summary =
                    summarize_value(payload.get("input").or_else(|| payload.get("arguments")));
                let idx = tool_calls.len();
                tool_calls.push(ToolCallSummary {
                    id: id.clone(),
                    name,
                    input_summary,
                    output_summary: None,
                    is_error: false,
                });
                if !id.is_empty() {
                    call_idx_by_id.insert(id, idx);
                }
            }
            Some("custom_tool_call_output") | Some("function_call_output") => {
                let Some(call_id) = payload
                    .get("call_id")
                    .or_else(|| payload.get("id"))
                    .and_then(Value::as_str)
                else {
                    continue;
                };
                if let Some(&tc_idx) = call_idx_by_id.get(call_id) {
                    let output = payload.get("output");
                    if let Some(tc) = tool_calls.get_mut(tc_idx) {
                        tc.output_summary = output.map(summarize_output_value);
                        tc.is_error = payload
                            .get("is_error")
                            .and_then(Value::as_bool)
                            .unwrap_or_else(|| output.is_some_and(output_has_nonzero_exit));
                    }
                }
            }
            _ => {}
        }
    }

    Ok(TurnStepsPayload {
        turn_id: turn_id.to_string(),
        thinkings,
        tool_calls,
    })
}

pub fn parse_codex_session(path: &Path) -> Result<(SessionSummary, Vec<Turn>)> {
    let bytes = fs::read(path)?;
    let records = parse_records_for_display(&bytes)?;
    let analysis = analyze_records(&records);

    let id = analysis
        .session_id
        .filter(|s| !s.is_empty())
        .or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    let cwd = latest_cwd(&records, &(0..records.len()).collect::<Vec<_>>()).unwrap_or_default();
    let updated_at = latest_timestamp(&records).unwrap_or_default();
    let title = derive_codex_title(&analysis.turns, None, &id);

    let (last_context_tokens, last_cache_read_tokens) = analysis
        .turns
        .iter()
        .rev()
        .find(|t| t.last_context_tokens.is_some())
        .map(|t| (t.last_context_tokens, t.last_cache_read_tokens))
        .unwrap_or((None, None));

    let summary = SessionSummary {
        id,
        harness: HarnessKind::Codex,
        title,
        cwd,
        file_path: path.to_string_lossy().into_owned(),
        updated_at,
        turn_count: analysis.turns.len(),
        last_context_tokens,
        last_cache_read_tokens,
        branch_parent_id: analysis.parent_thread_id,
        branch_label: None,
        worktree_path: None,
    };

    Ok((summary, analysis.turns))
}

/// Fast bounded summary parser for session-list indexing and live watcher updates.
/// Reads at most 512 KB head + 64 KB tail without loading hundreds-of-MB rollouts.
pub fn parse_codex_summary_fast(path: &Path) -> Result<SessionSummary> {
    let (head, tail, _is_windowed) = read_bounded_head_tail(path)?;
    let (head_lines, _) = parse_complete_lines(&head);
    let (tail_lines, _) = parse_complete_lines(&tail);

    let mut valid_records = 0usize;
    let mut id: Option<String> = None;
    let mut parent_thread_id: Option<String> = None;
    let mut subagent_title: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut title: Option<String> = None;
    let mut fallback_preamble_title: Option<String> = None;
    let mut updated_at: Option<String> = None;
    let mut turn_count = 0usize;
    let mut last_context_tokens: Option<u64> = None;
    let mut last_cache_read_tokens: Option<u64> = None;

    for line in head_lines.into_iter().chain(tail_lines.into_iter()) {
        let Ok(rec) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        valid_records += 1;

        if let Some(ts) = rec_timestamp(&rec) {
            updated_at = Some(ts.to_string());
        }
        if let Some(c) = record_cwd(&rec) {
            cwd = Some(c.to_string());
        }

        match rec_type(&rec) {
            Some("session_meta") => {
                if let Some(payload) = rec.get("payload") {
                    if let Some(sid) = payload
                        .get("id")
                        .or_else(|| payload.get("session_id"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        id = Some(sid.to_string());
                    }
                    if let Some(parent) = payload
                        .get("parent_thread_id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        parent_thread_id = Some(parent.to_string());
                    }
                    if subagent_title.is_none() {
                        subagent_title = extract_subagent_title_from_meta(payload);
                    }
                }
            }
            Some("response_item") => {
                if let Some(payload) = rec.get("payload") {
                    if payload.get("type").and_then(Value::as_str) == Some("message")
                        && payload.get("role").and_then(Value::as_str) == Some("user")
                    {
                        if let Some((user_text, _images)) = extract_codex_user_text_and_images(
                            payload.get("content"),
                            &["input_text", "text", "output_text"],
                        ) {
                            if !is_codex_system_preamble(&user_text) {
                                turn_count += 1;
                                if title.is_none() && !user_text.is_empty() {
                                    let derived = derive_title(&user_text);
                                    if !derived.is_empty() {
                                        title = Some(derived);
                                    }
                                }
                            } else if title.is_none() && fallback_preamble_title.is_none() {
                                let derived = derive_title(&user_text);
                                if !derived.is_empty() {
                                    fallback_preamble_title = Some(derived);
                                }
                            }
                        }
                    }
                }
            }
            Some("token_usage_record") => {
                if let Some(usage) = rec.get("payload").and_then(|p| p.get("usage")) {
                    if let Some(input) = usage.get("input_tokens").and_then(Value::as_u64) {
                        last_context_tokens = Some(input);
                        last_cache_read_tokens =
                            usage.get("cached_input_tokens").and_then(Value::as_u64);
                    }
                }
            }
            _ => {}
        }
    }

    if valid_records == 0 {
        return Err(AdapterError::InvalidForkRequest(
            "no valid JSONL records in Codex session".to_string(),
        ));
    }

    let id = id
        .or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    let title = title
        .or(subagent_title)
        .or(fallback_preamble_title)
        .unwrap_or_else(|| id.clone());
    let updated_at = updated_at
        .or_else(|| file_mtime_rfc3339(path))
        .unwrap_or_default();

    Ok(SessionSummary {
        id,
        harness: HarnessKind::Codex,
        title,
        cwd: cwd.unwrap_or_default(),
        file_path: path.to_string_lossy().into_owned(),
        updated_at,
        turn_count,
        last_context_tokens,
        last_cache_read_tokens,
        branch_parent_id: parent_thread_id,
        branch_label: None,
        worktree_path: None,
    })
}

pub fn fork_codex_session(
    source_path: &Path,
    sessions_root: &Path,
    target_anchor_id: &str,
    excluded_turn_ids: &[String],
    new_cwd: Option<&str>,
) -> Result<ForkedSessionResult> {
    let bytes = fs::read(source_path)?;
    let records = parse_records(&bytes)?;

    let has_session_meta = records.iter().any(|r| rec_type(r) == Some("session_meta"));
    if !has_session_meta {
        return Err(AdapterError::InvalidForkRequest(
            "missing session_meta record in codex rollout".to_string(),
        ));
    }

    let anchor_idx = resolve_anchor_index(&records, target_anchor_id).ok_or_else(|| {
        AdapterError::AnchorNotFound {
            anchor_id: target_anchor_id.to_string(),
        }
    })?;

    let analysis = analyze_records(&records);
    let excluded_set: HashSet<&str> = excluded_turn_ids.iter().map(String::as_str).collect();

    for (turn_idx, turn) in analysis.turns.iter().enumerate() {
        let start_idx = analysis.turn_start_indices[turn_idx];
        if start_idx > anchor_idx {
            continue;
        }
        if excluded_set.contains(turn.id.as_str()) && turn.is_before_compaction {
            return Err(AdapterError::PreCompactionPruneBlocked {
                turn_id: turn.id.clone(),
            });
        }
    }

    if let Some(anchor_owner) = analysis
        .record_turn_id
        .get(anchor_idx)
        .and_then(Option::as_deref)
    {
        if excluded_set.contains(anchor_owner) {
            return Err(AdapterError::InvalidForkRequest(format!(
                "cannot exclude the target anchor's own turn: {anchor_owner}"
            )));
        }
    }

    let kept_indices: Vec<usize> = (0..=anchor_idx)
        .filter(|&idx| {
            analysis
                .record_turn_id
                .get(idx)
                .and_then(Option::as_deref)
                .is_none_or(|tid| !excluded_set.contains(tid))
        })
        .collect();

    let original_session_id = analysis
        .session_id
        .filter(|s| !s.is_empty())
        .or_else(|| {
            source_path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })
        .unwrap_or_default();

    let new_session_id = Uuid::new_v4().to_string();
    let target_cwd = match new_cwd {
        Some(cwd) => cwd.to_string(),
        None => latest_cwd(&records, &kept_indices).unwrap_or_default(),
    };
    let rewrite_cwd = new_cwd.is_some() && !target_cwd.is_empty();

    let now = Utc::now();
    let date_dir = sessions_root
        .join(now.format("%Y").to_string())
        .join(now.format("%m").to_string())
        .join(now.format("%d").to_string());
    let file_name = format!(
        "rollout-{}-{new_session_id}.jsonl",
        now.format("%Y-%m-%dT%H-%M-%S")
    );
    let new_file_path = date_dir.join(file_name);

    let mut output = String::new();
    for idx in kept_indices {
        let mut cloned = records[idx].clone();
        match rec_type(&cloned) {
            Some("session_meta") => {
                rewrite_session_meta(
                    &mut cloned,
                    &new_session_id,
                    &original_session_id,
                    rewrite_cwd.then_some(target_cwd.as_str()),
                );
            }
            Some("turn_context") if rewrite_cwd => {
                rewrite_record_cwd(&mut cloned, &target_cwd);
            }
            _ => {}
        }
        append_json_line(&mut output, &cloned)?;
    }

    atomic_write(&new_file_path, output.as_bytes())?;

    Ok(ForkedSessionResult {
        new_session_id,
        new_file_path,
        target_cwd,
    })
}

fn parse_records(bytes: &[u8]) -> Result<Vec<Value>> {
    let (lines, _consumed) = parse_complete_lines(bytes);
    let mut records = Vec::with_capacity(lines.len());
    for line in lines {
        records.push(serde_json::from_slice(line)?);
    }
    Ok(records)
}

/// Fast display-only parser that preserves 1-to-1 line indices with `parse_records`
/// while skipping heavy `serde_json` deserialization of ignored record payloads
/// (`item_completed`, `token_count`, `world_state`, `thread_settings_applied`,
/// and giant `compacted` summary blobs).
fn parse_records_for_display(bytes: &[u8]) -> Result<Vec<Value>> {
    let (lines, _consumed) = parse_complete_lines(bytes);
    let mut records = Vec::with_capacity(lines.len());
    for line in lines {
        if bytes_contains(line, b"\"type\":\"compacted\"")
            || bytes_contains(line, b"\"type\": \"compacted\"")
        {
            records.push(serde_json::json!({ "type": "compacted" }));
            continue;
        }
        if is_ignored_display_line(line) {
            records.push(Value::Null);
            continue;
        }
        records.push(serde_json::from_slice(line)?);
    }
    Ok(records)
}

fn is_ignored_display_line(line: &[u8]) -> bool {
    if bytes_contains(line, b"\"type\":\"world_state\"")
        || bytes_contains(line, b"\"type\": \"world_state\"")
        || bytes_contains(line, b"\"type\":\"thread_settings_applied\"")
        || bytes_contains(line, b"\"type\": \"thread_settings_applied\"")
    {
        return true;
    }
    if (bytes_contains(line, b"\"type\":\"event_msg\"")
        || bytes_contains(line, b"\"type\": \"event_msg\""))
        && !bytes_contains(line, b"task_complete")
        && !bytes_contains(line, b"task_started")
        && !bytes_contains(line, b"context_compacted")
        && !bytes_contains(line, b"compacted")
    {
        return true;
    }
    false
}

fn bytes_contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    memmem::find(haystack, needle).is_some()
}

fn rec_type(rec: &Value) -> Option<&str> {
    rec.get("type").and_then(Value::as_str)
}

fn rec_timestamp(rec: &Value) -> Option<&str> {
    rec.get("timestamp")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn record_cwd(rec: &Value) -> Option<&str> {
    rec.get("payload")
        .and_then(|p| p.get("cwd"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            rec.get("cwd")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
}

fn record_anchor_id(rec: &Value, idx: usize) -> String {
    if let Some(s) = rec
        .get("uuid")
        .or_else(|| rec.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return s.to_string();
    }
    if let Some(payload) = rec.get("payload") {
        if let Some(s) = payload
            .get("turn_id")
            .or_else(|| payload.get("id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return s.to_string();
        }
    }
    format!("line-{idx}")
}

fn record_matches_anchor(rec: &Value, idx: usize, anchor_id: &str) -> bool {
    if record_anchor_id(rec, idx) == anchor_id {
        return true;
    }
    if rec.get("uuid").and_then(Value::as_str) == Some(anchor_id)
        || rec.get("id").and_then(Value::as_str) == Some(anchor_id)
    {
        return true;
    }
    if let Some(payload) = rec.get("payload") {
        if payload.get("turn_id").and_then(Value::as_str) == Some(anchor_id)
            || payload.get("id").and_then(Value::as_str) == Some(anchor_id)
        {
            return true;
        }
    }
    false
}

fn resolve_anchor_index(records: &[Value], anchor_id: &str) -> Option<usize> {
    records
        .iter()
        .enumerate()
        .rev()
        .find(|(idx, rec)| record_matches_anchor(rec, *idx, anchor_id))
        .map(|(idx, _)| idx)
}

fn is_compaction_record(rec: &Value) -> bool {
    match rec_type(rec) {
        Some("compacted") => true,
        Some("event_msg") => matches!(
            rec.get("payload")
                .and_then(|p| p.get("type"))
                .and_then(Value::as_str),
            Some("context_compacted") | Some("compacted")
        ),
        _ => false,
    }
}

struct Analysis {
    session_id: Option<String>,
    parent_thread_id: Option<String>,
    turns: Vec<Turn>,
    turn_start_indices: Vec<usize>,
    record_turn_id: Vec<Option<String>>,
}

struct WorkingTurn {
    id: String,
    index: usize,
    user_text: String,
    user_images: Vec<String>,
    assistant_blocks: Vec<AssistantBlock>,
    thinking_parts: Vec<String>,
    tool_calls: Vec<ToolCallSummary>,
    tool_call_locs: HashMap<String, (usize, usize)>,
    file_changes: FileChangeTracker,
    timestamp: String,
    last_context_tokens: Option<u64>,
    last_cache_read_tokens: Option<u64>,
    total_output_tokens: u64,
    saw_usage: bool,
    is_before_compaction: bool,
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
            last_context_tokens: self.last_context_tokens,
            last_cache_read_tokens: self.last_cache_read_tokens,
            total_output_tokens: self.saw_usage.then_some(self.total_output_tokens),
            is_before_compaction: self.is_before_compaction,
            is_truncated: false,
            native_anchor_id: self.native_anchor_id,
            thinking_count,
            tool_call_count,
            steps_lazy: false,
        }
    }
}

fn analyze_records(records: &[Value]) -> Analysis {
    let mut session_id: Option<String> = None;
    let mut parent_thread_id: Option<String> = None;
    let mut turns: Vec<WorkingTurn> = Vec::new();
    let mut turn_start_indices: Vec<usize> = Vec::new();
    let mut used_turn_ids: HashSet<String> = HashSet::new();
    let mut record_turn_id: Vec<Option<String>> = vec![None; records.len()];
    let mut pending_preamble: Vec<usize> = Vec::new();
    let mut pending_turn_id: Option<String> = None;
    let mut turn_completed = true;

    for (idx, rec) in records.iter().enumerate() {
        if is_compaction_record(rec) {
            for turn in &mut turns {
                turn.is_before_compaction = true;
            }
            pending_preamble.clear();
            pending_turn_id = None;
            turn_completed = true;
            continue;
        }

        match rec_type(rec) {
            Some("session_meta") => {
                if let Some(payload) = rec.get("payload") {
                    if session_id.is_none() {
                        session_id = payload
                            .get("id")
                            .or_else(|| payload.get("session_id"))
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                    }
                    if parent_thread_id.is_none() {
                        parent_thread_id = payload
                            .get("parent_thread_id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                    }
                }
            }
            Some("turn_context") => {
                let payload_turn_id = rec
                    .get("payload")
                    .and_then(|p| p.get("turn_id"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                let starts_new_turn = turn_completed
                    || turns.is_empty()
                    || !pending_preamble.is_empty()
                    || payload_turn_id
                        .is_some_and(|tid| turns.last().is_some_and(|cur| cur.id != tid));
                if starts_new_turn {
                    pending_preamble.push(idx);
                    if let Some(tid) = payload_turn_id {
                        pending_turn_id = Some(tid.to_string());
                    }
                } else if let Some(current) = turns.last_mut() {
                    record_turn_id[idx] = Some(current.id.clone());
                    current.native_anchor_id = record_anchor_id(rec, idx);
                }
            }
            Some("response_item") => {
                let Some(payload) = rec.get("payload") else {
                    continue;
                };
                match payload.get("type").and_then(Value::as_str) {
                    Some("message") => {
                        let role = payload.get("role").and_then(Value::as_str);
                        if role == Some("user") {
                            if let Some((user_text, user_images)) =
                                extract_codex_user_text_and_images(
                                    payload.get("content"),
                                    &["input_text", "text"],
                                )
                            {
                                if user_images.is_empty() && is_codex_system_preamble(&user_text) {
                                    if is_codex_continuation_notice(&user_text) {
                                        if let Some(current) = turns.last_mut() {
                                            for p_idx in pending_preamble.drain(..) {
                                                record_turn_id[p_idx] = Some(current.id.clone());
                                            }
                                            pending_turn_id = None;
                                            attach_turn_record(current, &mut record_turn_id, rec, idx);
                                        }
                                    }
                                    continue;
                                }
                                let candidate_id = pending_turn_id
                                    .take()
                                    .or_else(|| {
                                        payload
                                            .get("turn_id")
                                            .or_else(|| payload.get("id"))
                                            .and_then(Value::as_str)
                                            .filter(|s| !s.is_empty())
                                            .map(str::to_string)
                                    })
                                    .filter(|id| !used_turn_ids.contains(id))
                                    .unwrap_or_else(|| format!("turn-{}", turns.len() + 1));
                                used_turn_ids.insert(candidate_id.clone());

                                for p_idx in pending_preamble.drain(..) {
                                    record_turn_id[p_idx] = Some(candidate_id.clone());
                                }
                                record_turn_id[idx] = Some(candidate_id.clone());

                                let timestamp =
                                    rec_timestamp(rec).unwrap_or_default().to_string();
                                turns.push(WorkingTurn {
                                    id: candidate_id,
                                    index: turns.len() + 1,
                                    user_text,
                                    user_images,
                                    assistant_blocks: Vec::new(),
                                    thinking_parts: Vec::new(),
                                    tool_calls: Vec::new(),
                                    tool_call_locs: HashMap::new(),
                                    file_changes: FileChangeTracker::default(),
                                    timestamp,
                                    last_context_tokens: None,
                                    last_cache_read_tokens: None,
                                    total_output_tokens: 0,
                                    saw_usage: false,
                                    is_before_compaction: false,
                                    native_anchor_id: record_anchor_id(rec, idx),
                                });
                                turn_start_indices.push(idx);
                                turn_completed = false;
                            }
                        } else if role == Some("assistant") {
                            if let Some(current) = turns.last_mut() {
                                if pending_preamble.is_empty() {
                                    attach_turn_record(current, &mut record_turn_id, rec, idx);
                                    if let Some(text) = extract_content_text(
                                        payload.get("content"),
                                        &["output_text", "text"],
                                    ) {
                                        current.assistant_blocks.push(AssistantBlock::Text {
                                            text,
                                            is_intermediate: false,
                                        });
                                    }
                                }
                            }
                        }
                    }
                    Some("agent_message") => {
                        if let Some(current) = turns.last_mut() {
                            if pending_preamble.is_empty() {
                                attach_turn_record(current, &mut record_turn_id, rec, idx);
                                if let Some(text) = extract_agent_message_text(payload) {
                                    current.assistant_blocks.push(AssistantBlock::Text {
                                        text,
                                        is_intermediate: false,
                                    });
                                }
                            }
                        }
                    }
                    Some("reasoning") => {
                        if let Some(current) = turns.last_mut() {
                            if pending_preamble.is_empty() {
                                attach_turn_record(current, &mut record_turn_id, rec, idx);
                                if let Some(text) = extract_reasoning_text(payload) {
                                    current.thinking_parts.push(text.clone());
                                    current
                                        .assistant_blocks
                                        .push(AssistantBlock::Thinking { text });
                                }
                            }
                        }
                    }
                    Some("custom_tool_call") | Some("function_call") => {
                        if let Some(current) = turns.last_mut() {
                            if pending_preamble.is_empty() {
                                attach_turn_record(current, &mut record_turn_id, rec, idx);
                                append_tool_call(current, payload);
                            }
                        }
                    }
                    Some("custom_tool_call_output") | Some("function_call_output") => {
                        if let Some(current) = turns.last_mut() {
                            if pending_preamble.is_empty() {
                                attach_turn_record(current, &mut record_turn_id, rec, idx);
                                append_tool_output(current, payload);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Some("token_usage_record") => {
                if let Some(current) = turns.last_mut() {
                    if pending_preamble.is_empty() {
                        attach_turn_record(current, &mut record_turn_id, rec, idx);
                        append_token_usage(current, rec);
                    }
                }
            }
            Some("event_msg") => {
                let event_type = rec
                    .get("payload")
                    .and_then(|p| p.get("type"))
                    .and_then(Value::as_str);
                match event_type {
                    Some("task_started") => {
                        pending_preamble.push(idx);
                        if let Some(tid) = rec
                            .get("payload")
                            .and_then(|p| p.get("turn_id"))
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            pending_turn_id = Some(tid.to_string());
                        }
                    }
                    Some("task_complete") => {
                        if let Some(current) = turns.last_mut() {
                            if pending_preamble.is_empty() {
                                attach_turn_record(current, &mut record_turn_id, rec, idx);
                                turn_completed = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    Analysis {
        session_id,
        parent_thread_id,
        turns: turns.into_iter().map(WorkingTurn::into_turn).collect(),
        turn_start_indices,
        record_turn_id,
    }
}

fn attach_turn_record(
    turn: &mut WorkingTurn,
    record_turn_id: &mut [Option<String>],
    rec: &Value,
    idx: usize,
) {
    record_turn_id[idx] = Some(turn.id.clone());
    turn.native_anchor_id = record_anchor_id(rec, idx);
    if turn.timestamp.is_empty() {
        if let Some(ts) = rec_timestamp(rec) {
            turn.timestamp = ts.to_string();
        }
    }
}

fn extract_content_text(content: Option<&Value>, allowed_types: &[&str]) -> Option<String> {
    match content? {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Array(items) => {
            let parts: Vec<&str> = items
                .iter()
                .filter(|item| {
                    item.get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|t| allowed_types.contains(&t))
                })
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            (!parts.is_empty()).then(|| parts.join("\n\n"))
        }
        _ => None,
    }
}

fn extract_agent_message_text(payload: &Value) -> Option<String> {
    for key in ["message", "text"] {
        if let Some(s) = payload
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    extract_content_text(payload.get("content"), &["output_text", "text"])
}

fn extract_reasoning_text(payload: &Value) -> Option<String> {
    if let Some(summary) = payload.get("summary").and_then(Value::as_array) {
        let parts: Vec<&str> = summary
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !parts.is_empty() {
            return Some(parts.join("\n\n"));
        }
    }
    extract_content_text(payload.get("content"), &["reasoning_text", "text"]).or_else(|| {
        payload
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })
}

fn append_tool_call(turn: &mut WorkingTurn, payload: &Value) {
    let id = payload
        .get("call_id")
        .or_else(|| payload.get("id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let name = payload
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let raw_args = payload.get("input").or_else(|| payload.get("arguments"));
    let input_summary = summarize_value(raw_args);
    turn.file_changes.record_tool_call(&name, raw_args, "");

    let tool_call = ToolCallSummary {
        id: id.clone(),
        name,
        input_summary,
        output_summary: None,
        is_error: false,
    };
    let tc_idx = turn.tool_calls.len();
    let block_idx = turn.assistant_blocks.len();
    turn.tool_calls.push(tool_call.clone());
    turn.assistant_blocks
        .push(AssistantBlock::ToolCall { tool_call });
    if !id.is_empty() {
        turn.tool_call_locs.insert(id, (tc_idx, block_idx));
    }
}

fn append_tool_output(turn: &mut WorkingTurn, payload: &Value) {
    let Some(call_id) = payload
        .get("call_id")
        .or_else(|| payload.get("id"))
        .and_then(Value::as_str)
    else {
        return;
    };
    let Some(&(tc_idx, block_idx)) = turn.tool_call_locs.get(call_id) else {
        return;
    };

    let output = payload.get("output");
    let output_summary = output.map(summarize_output_value);
    let is_error = payload
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| output.is_some_and(output_has_nonzero_exit));

    if let Some(tc) = turn.tool_calls.get_mut(tc_idx) {
        tc.output_summary = output_summary.clone();
        tc.is_error = is_error;
    }
    if let Some(AssistantBlock::ToolCall { tool_call }) = turn.assistant_blocks.get_mut(block_idx) {
        tool_call.output_summary = output_summary;
        tool_call.is_error = is_error;
    }
}

fn output_has_nonzero_exit(output: &Value) -> bool {
    output
        .get("metadata")
        .and_then(|m| m.get("exit_code"))
        .or_else(|| output.get("exit_code"))
        .and_then(Value::as_i64)
        .is_some_and(|code| code != 0)
}

fn append_token_usage(turn: &mut WorkingTurn, rec: &Value) {
    let Some(usage) = rec
        .get("payload")
        .and_then(|p| p.get("usage"))
        .or_else(|| rec.get("usage"))
    else {
        return;
    };
    let input = usage
        .get("input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cached = usage
        .get("cached_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output = usage
        .get("output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    // OpenAI/Codex input_tokens already includes cached_input_tokens.
    turn.last_context_tokens = Some(input);
    turn.last_cache_read_tokens = Some(cached);
    turn.total_output_tokens += output;
    turn.saw_usage = true;
}

fn summarize_value(value: Option<&Value>) -> String {
    let Some(val) = value else {
        return String::new();
    };
    if let Some(s) = val.as_str() {
        return truncate_chars(s, SUMMARY_MAX_CHARS);
    }
    if let Some(obj) = val.as_object() {
        for key in ["command", "file_path", "path", "pattern", "query", "url"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                return truncate_chars(s, SUMMARY_MAX_CHARS);
            }
        }
    }
    let raw = serde_json::to_string(val).unwrap_or_default();
    truncate_chars(&raw, SUMMARY_MAX_CHARS)
}

fn summarize_output_value(val: &Value) -> String {
    if let Some(s) = val.as_str() {
        return truncate_chars(s, SUMMARY_MAX_CHARS);
    }
    if let Some(inner) = val.get("output").and_then(Value::as_str) {
        return truncate_chars(inner, SUMMARY_MAX_CHARS);
    }
    if let Some(items) = val.as_array() {
        let parts: Vec<&str> = items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        if !parts.is_empty() {
            return truncate_chars(&parts.join("\n"), SUMMARY_MAX_CHARS);
        }
    }
    let raw = serde_json::to_string(val).unwrap_or_default();
    truncate_chars(&raw, SUMMARY_MAX_CHARS)
}

fn latest_cwd(records: &[Value], indices: &[usize]) -> Option<String> {
    for &idx in indices.iter().rev() {
        if let Some(cwd) = record_cwd(&records[idx]) {
            return Some(cwd.to_string());
        }
    }
    None
}

fn latest_timestamp(records: &[Value]) -> Option<String> {
    records
        .iter()
        .rev()
        .find_map(rec_timestamp)
        .map(str::to_string)
}

fn derive_title(user_text: &str) -> String {
    let first_line = user_text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    truncate_chars(first_line, TITLE_MAX_CHARS)
}

fn rewrite_session_meta(
    rec: &mut Value,
    new_session_id: &str,
    parent_session_id: &str,
    new_cwd: Option<&str>,
) {
    let Some(obj) = rec.as_object_mut() else {
        return;
    };
    if let Some(cwd) = new_cwd {
        if obj.contains_key("cwd") {
            obj.insert("cwd".to_string(), Value::String(cwd.to_string()));
        }
    }
    let payload = obj
        .entry("payload".to_string())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if let Some(payload_obj) = payload.as_object_mut() {
        payload_obj.insert("id".to_string(), Value::String(new_session_id.to_string()));
        payload_obj.insert(
            "session_id".to_string(),
            Value::String(new_session_id.to_string()),
        );
        if !parent_session_id.is_empty() {
            payload_obj.insert(
                "parent_thread_id".to_string(),
                Value::String(parent_session_id.to_string()),
            );
        }
        if let Some(cwd) = new_cwd {
            payload_obj.insert("cwd".to_string(), Value::String(cwd.to_string()));
            if payload_obj.contains_key("runtime_workspace_roots") {
                payload_obj.insert(
                    "runtime_workspace_roots".to_string(),
                    serde_json::json!([cwd]),
                );
            }
        }
    }
}

fn rewrite_record_cwd(rec: &mut Value, target_cwd: &str) {
    let Some(obj) = rec.as_object_mut() else {
        return;
    };
    if obj.contains_key("cwd") {
        obj.insert("cwd".to_string(), Value::String(target_cwd.to_string()));
    }
    if let Some(payload_obj) = obj.get_mut("payload").and_then(Value::as_object_mut) {
        payload_obj.insert("cwd".to_string(), Value::String(target_cwd.to_string()));
    }
}

fn append_json_line(out: &mut String, value: &Value) -> Result<()> {
    out.push_str(&serde_json::to_string(value)?);
    out.push('\n');
    Ok(())
}

#[cfg(test)]
mod tests {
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
}
