use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde_json::Value;

use super::molten::{decode_molten_path, parse_molten_session, parse_molten_summary_fast};
use super::SUMMARY_MAX_CHARS;
use crate::adapters::{
    derive_title, extract_headings, extract_xml_tag_body, file_mtime_rfc3339, parse_complete_lines,
    read_bounded_head_tail, strip_xml_block, truncate_chars, AdapterError, FileChangeTracker,
    Result,
};
use crate::models::{AssistantBlock, HarnessKind, SessionSummary, ToolCallSummary, Turn};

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

fn is_cursor_synthetic_system_preamble(raw: &str) -> bool {
    if raw.contains("<user_query>") {
        return false;
    }
    raw.contains("<available_subagent_types>")
        || raw.contains("<available_subagent_models>")
        || raw.contains("<dynamic_tool_catalog>")
        || raw.contains("<dynamic_tool_namespaces>")
}

fn extract_raw_user_text_and_images(rec: &Value) -> Option<(String, Vec<String>)> {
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

    Some((text_parts.join("\n\n"), images))
}

fn extract_user_content_and_images(rec: &Value) -> Option<(CleanedCursorUserInput, Vec<String>)> {
    let (joined, images) = extract_raw_user_text_and_images(rec)?;
    if images.is_empty() && is_cursor_synthetic_system_preamble(&joined) {
        return None;
    }
    let cleaned = clean_cursor_user_text(&joined);
    if cleaned.text.is_empty() && images.is_empty() {
        return None;
    }
    Some((cleaned, images))
}

fn is_cursor_synthetic_user_record(rec: &Value) -> bool {
    if rec.get("role").and_then(Value::as_str) != Some("user") {
        return false;
    }
    let Some((joined, images)) = extract_raw_user_text_and_images(rec) else {
        return false;
    };
    images.is_empty() && is_cursor_synthetic_system_preamble(&joined)
}

fn is_timestamp_less_replayed_user(rec: &Value, seen_user_texts: &HashSet<String>) -> bool {
    if rec.get("role").and_then(Value::as_str) != Some("user") {
        return false;
    }
    let Some((cleaned, images)) = extract_user_content_and_images(rec) else {
        return false;
    };
    cleaned.timestamp.is_empty()
        && cleaned.address.is_none()
        && images.is_empty()
        && seen_user_texts.contains(cleaned.text.trim())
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

pub(super) struct WorkingTurn {
    pub(super) id: String,
    pub(super) index: usize,
    pub(super) user_text: String,
    pub(super) user_images: Vec<String>,
    pub(super) assistant_blocks: Vec<AssistantBlock>,
    pub(super) thinking_parts: Vec<String>,
    pub(super) tool_calls: Vec<ToolCallSummary>,
    pub(super) file_changes: FileChangeTracker,
    pub(super) timestamp: String,
    pub(super) is_before_compaction: bool,
    pub(super) native_anchor_id: String,
}

impl WorkingTurn {
    pub(super) fn into_turn(mut self) -> Turn {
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
            is_before_compaction: self.is_before_compaction,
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
    let records: Vec<(usize, Value)> = lines
        .into_iter()
        .enumerate()
        .filter_map(|(line_idx, line)| {
            serde_json::from_slice::<Value>(line)
                .ok()
                .map(|rec| (line_idx, rec))
        })
        .collect();

    let mut turns: Vec<WorkingTurn> = Vec::new();
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut seen_user_texts: HashSet<String> = HashSet::new();
    let mut in_compaction_replay = false;

    for (rec_pos, (line_idx, rec)) in records.iter().enumerate() {
        match rec.get("role").and_then(Value::as_str) {
            Some("user") => {
                if is_cursor_synthetic_user_record(rec) {
                    for turn in &mut turns {
                        turn.is_before_compaction = true;
                    }
                    in_compaction_replay = true;
                    continue;
                }
                let Some((cleaned, user_images)) = extract_user_content_and_images(rec) else {
                    continue;
                };
                let normalized_text = cleaned.text.trim();
                let is_replay_candidate = cleaned.timestamp.is_empty()
                    && cleaned.address.is_none()
                    && user_images.is_empty()
                    && !normalized_text.is_empty()
                    && seen_user_texts.contains(normalized_text);
                if in_compaction_replay && is_replay_candidate {
                    continue;
                }
                if !in_compaction_replay
                    && is_replay_candidate
                    && records
                        .get(rec_pos + 1)
                        .is_some_and(|(_, next_rec)| {
                            is_timestamp_less_replayed_user(next_rec, &seen_user_texts)
                        })
                {
                    for turn in &mut turns {
                        turn.is_before_compaction = true;
                    }
                    in_compaction_replay = true;
                    continue;
                }

                in_compaction_replay = false;
                if !normalized_text.is_empty() {
                    seen_user_texts.insert(normalized_text.to_string());
                }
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
                    is_before_compaction: false,
                    native_anchor_id: format!("line-{line_idx}"),
                });
            }
            Some("assistant") => {
                in_compaction_replay = false;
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

    let records: Vec<Value> = head_lines
        .into_iter()
        .chain(tail_lines.into_iter())
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .collect();

    let valid_records = records.len();
    let mut title: Option<String> = None;
    let mut turn_count = 0usize;
    let mut seen_user_texts: HashSet<String> = HashSet::new();
    let mut in_compaction_replay = false;

    for (rec_pos, rec) in records.iter().enumerate() {
        match rec.get("role").and_then(Value::as_str) {
            Some("user") => {
                if is_cursor_synthetic_user_record(rec) {
                    in_compaction_replay = true;
                    continue;
                }
                if let Some((cleaned, images)) = extract_user_content_and_images(rec) {
                    let normalized = cleaned.text.trim();
                    let is_replay_candidate = cleaned.timestamp.is_empty()
                        && cleaned.address.is_none()
                        && images.is_empty()
                        && !normalized.is_empty()
                        && seen_user_texts.contains(normalized);
                    if in_compaction_replay && is_replay_candidate {
                        continue;
                    }
                    if !in_compaction_replay
                        && is_replay_candidate
                        && records.get(rec_pos + 1).is_some_and(|next_rec| {
                            is_timestamp_less_replayed_user(next_rec, &seen_user_texts)
                        })
                    {
                        in_compaction_replay = true;
                        continue;
                    }
                    in_compaction_replay = false;
                    if !normalized.is_empty() {
                        seen_user_texts.insert(normalized.to_string());
                    }
                    turn_count += 1;
                    if title.is_none() && !cleaned.text.is_empty() {
                        let derived = derive_title(&cleaned.text);
                        if !derived.is_empty() {
                            title = Some(derived);
                        }
                    }
                }
            }
            Some("assistant") => {
                in_compaction_replay = false;
            }
            _ => {}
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
