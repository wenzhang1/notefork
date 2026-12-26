use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use memchr::memmem;
use serde_json::Value;

use super::meta::derive_codex_title;
use super::stream::{
    extract_codex_user_text_and_images, is_codex_continuation_notice, is_codex_system_preamble,
};
use super::SUMMARY_MAX_CHARS;
use crate::adapters::{
    extract_headings, parse_complete_lines, truncate_chars, FileChangeTracker, Result,
};
use crate::models::{AssistantBlock, HarnessKind, SessionSummary, ToolCallSummary, Turn};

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

pub(super) fn parse_records(bytes: &[u8]) -> Result<Vec<Value>> {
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

pub(super) fn bytes_contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    memmem::find(haystack, needle).is_some()
}

pub(super) fn rec_type(rec: &Value) -> Option<&str> {
    rec.get("type").and_then(Value::as_str)
}

pub(super) fn rec_timestamp(rec: &Value) -> Option<&str> {
    rec.get("timestamp")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

pub(super) fn record_cwd(rec: &Value) -> Option<&str> {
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

pub(super) fn record_anchor_id(rec: &Value, idx: usize) -> String {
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

pub(super) fn resolve_anchor_index(records: &[Value], anchor_id: &str) -> Option<usize> {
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

pub(super) struct Analysis {
    pub(super) session_id: Option<String>,
    pub(super) parent_thread_id: Option<String>,
    pub(super) turns: Vec<Turn>,
    pub(super) turn_start_indices: Vec<usize>,
    pub(super) record_turn_id: Vec<Option<String>>,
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

pub(super) fn analyze_records(records: &[Value]) -> Analysis {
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
            // Compaction can occur mid-turn before `task_complete`; preserve `turn_completed`
            // so the post-compaction `turn_context` with the same `turn_id` stays attached to
            // the active turn instead of dropping all remaining output in that turn.
            pending_preamble.clear();
            pending_turn_id = None;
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

pub(super) fn extract_content_text(content: Option<&Value>, allowed_types: &[&str]) -> Option<String> {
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

pub(super) fn extract_agent_message_text(payload: &Value) -> Option<String> {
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

pub(super) fn extract_reasoning_text(payload: &Value) -> Option<String> {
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

pub(super) fn output_has_nonzero_exit(output: &Value) -> bool {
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

pub(super) fn summarize_value(value: Option<&Value>) -> String {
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

pub(super) fn summarize_output_value(val: &Value) -> String {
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

pub(super) fn latest_cwd(records: &[Value], indices: &[usize]) -> Option<String> {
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

