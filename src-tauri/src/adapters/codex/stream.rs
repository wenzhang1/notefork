use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use memchr::memmem;
use serde::Deserialize;
use serde_json::Value;

use super::dom::{
    extract_content_text, extract_reasoning_text, output_has_nonzero_exit, rec_timestamp, rec_type,
    record_anchor_id, record_cwd, summarize_output_value, summarize_value,
};
use super::meta::{derive_codex_title, extract_subagent_title_from_meta};
use super::{CodexIndexedSession, LAZY_STEPS_THRESHOLD_BYTES};
use crate::adapters::{
    derive_title, extract_headings, file_mtime_rfc3339, parse_complete_lines,
    read_bounded_head_tail, AdapterError, FileChangeTracker, Result,
};
use crate::models::{
    AssistantBlock, HarnessKind, SessionSummary, ToolCallSummary, Turn, TurnStepsPayload,
};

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

pub(super) fn is_codex_continuation_notice(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("<codex_internal_context")
        || trimmed.starts_with("<subagent_notification>")
        || trimmed.starts_with("<turn_aborted>")
}

pub(super) fn format_codex_question_reply(raw: &str) -> Option<String> {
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

pub(super) fn extract_codex_user_text_and_images(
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
            // Compaction can occur mid-turn before `task_complete`, immediately followed by a
            // `turn_context` carrying the same `turn_id` and the rest of the turn's tool calls
            // and replies. Preserve `turn_completed` so mid-turn compaction keeps the active
            // turn open instead of starting a dangling preamble that drops post-compaction items.
            cursor.pending_preamble_start = None;
            cursor.pending_turn_id = None;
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

    let find_compacted_compact = memmem::Finder::new(b"\"type\":\"compacted\"");
    let find_compacted_spaced = memmem::Finder::new(b"\"type\": \"compacted\"");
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
        if line.is_empty() {
            continue;
        }
        let prefix = &line[..line.len().min(256)];
        if find_compacted_compact.find(prefix).is_some()
            || find_compacted_spaced.find(prefix).is_some()
            || find_response_item.find(line).is_none()
        {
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
