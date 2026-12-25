use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde_json::Value;

use super::SUMMARY_MAX_CHARS;
use crate::adapters::{
    derive_title, extract_headings, file_mtime_rfc3339, parse_complete_lines,
    read_bounded_head_tail, strip_xml_block, truncate_chars, AdapterError, FileChangeTracker,
    Result,
};
use crate::models::{AssistantBlock, HarnessKind, SessionSummary, ToolCallSummary, Turn};

fn is_supported_image_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let ext = Path::new(trimmed)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg")
    )
}

/// Cleans Antigravity's `<USER_REQUEST>` / `<ADDITIONAL_METADATA>` / `<CONTEXT_SUMMARY>`
/// wrapper tags from user messages and extracts uploaded image paths.
pub(crate) fn clean_antigravity_user_text_and_images(raw: &str) -> (String, Vec<String>) {
    let mut images = Vec::new();
    let mut seen = HashSet::new();

    // Extract uploaded image paths listed inside <ADDITIONAL_METADATA>...</ADDITIONAL_METADATA>
    // (or anywhere `- /path/to/image.ext` appears under the uploaded images notice).
    let mut scan_start = 0;
    while let Some(rel) = raw[scan_start..].find("<ADDITIONAL_METADATA>") {
        let block_start = scan_start + rel + "<ADDITIONAL_METADATA>".len();
        let block_end = raw[block_start..]
            .find("</ADDITIONAL_METADATA>")
            .map(|e| block_start + e)
            .unwrap_or(raw.len());
        let block = &raw[block_start..block_end];
        for line in block.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("- ") {
                let candidate = rest.trim();
                if (candidate.starts_with('/') || candidate.starts_with("file://"))
                    && is_supported_image_path(candidate)
                    && seen.insert(candidate.to_string())
                {
                    images.push(candidate.to_string());
                }
            }
        }
        scan_start = block_end;
        if block_end == raw.len() {
            break;
        }
    }

    // Prefer the inner body of <USER_REQUEST>...</USER_REQUEST> when present, while preserving
    // meaningful prefix lines (e.g. "Comments on artifact URI: ... The user has approved this document.").
    let cleaned = if let Some(start) = raw.find("<USER_REQUEST>") {
        let raw_prefix = &raw[..start];
        let clean_prefix = strip_xml_block(
            &strip_xml_block(
                &strip_xml_block(raw_prefix, "<CONTEXT_SUMMARY>", "</CONTEXT_SUMMARY>"),
                "<ADDITIONAL_METADATA>",
                "</ADDITIONAL_METADATA>",
            ),
            "<USER_SETTINGS_CHANGE>",
            "</USER_SETTINGS_CHANGE>",
        );
        let clean_prefix = clean_prefix.trim();

        let inner_start = start + "<USER_REQUEST>".len();
        let inner = if let Some(rel_end) = raw[inner_start..].find("</USER_REQUEST>") {
            raw[inner_start..inner_start + rel_end].trim().to_string()
        } else {
            strip_xml_block(
                &raw[inner_start..],
                "<ADDITIONAL_METADATA>",
                "</ADDITIONAL_METADATA>",
            )
            .trim()
            .to_string()
        };

        match (clean_prefix.is_empty(), inner.is_empty()) {
            (false, false) => format!("{clean_prefix}\n\n{inner}"),
            (false, true) => clean_prefix.to_string(),
            (true, _) => inner,
        }
    } else {
        let without_meta =
            strip_xml_block(raw, "<ADDITIONAL_METADATA>", "</ADDITIONAL_METADATA>");
        let without_ctx =
            strip_xml_block(&without_meta, "<CONTEXT_SUMMARY>", "</CONTEXT_SUMMARY>");
        let without_settings = strip_xml_block(
            &without_ctx,
            "<USER_SETTINGS_CHANGE>",
            "</USER_SETTINGS_CHANGE>",
        );
        without_settings.trim().to_string()
    };

    (cleaned, images)
}


pub fn parse_antigravity_session(transcript_path: &Path) -> Result<(SessionSummary, Vec<Turn>)> {
    let bytes = fs::read(transcript_path)?;
    let (lines, _consumed) = parse_complete_lines(&bytes);
    let mut records = Vec::with_capacity(lines.len());
    for line in lines {
        records.push(serde_json::from_slice::<Value>(line)?);
    }

    let needs_hydration = records.iter().any(|rec| {
        is_field_truncated(rec, "content")
            || is_field_truncated(rec, "thinking")
            || is_field_truncated(rec, "tool_calls")
    });
    let full_index = if needs_hydration {
        load_full_transcript_index(&transcript_path.with_file_name("transcript_full.jsonl"))
    } else {
        FullTranscriptIndex::default()
    };

    let mut turns: Vec<WorkingTurn> = Vec::new();
    let mut cwd = String::new();
    let mut updated_at = String::new();

    for (line_idx, rec) in records.iter().enumerate() {
        if let Some(c) = rec
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            cwd = c.to_string();
        }
        let step_index = rec.get("step_index").and_then(Value::as_u64);
        let created_at = rec
            .get("created_at")
            .and_then(Value::as_str)
            .unwrap_or_default();

        match rec.get("type").and_then(Value::as_str) {
            Some("USER_INPUT") => {
                if !created_at.is_empty() {
                    updated_at = created_at.to_string();
                }
                let (content_opt, content_truncated) =
                    resolve_text_field(rec, line_idx, step_index, "content", &full_index);
                let raw_user_text = content_opt.unwrap_or_default();
                let (user_text, user_images) =
                    clean_antigravity_user_text_and_images(&raw_user_text);
                let id = step_index
                    .map(|si| format!("step-{si}"))
                    .unwrap_or_else(|| format!("turn-{}", turns.len() + 1));
                turns.push(WorkingTurn {
                    id: id.clone(),
                    index: turns.len() + 1,
                    user_text,
                    user_images,
                    assistant_blocks: Vec::new(),
                    thinking_parts: Vec::new(),
                    tool_calls: Vec::new(),
                    file_changes: FileChangeTracker::default(),
                    timestamp: created_at.to_string(),
                    last_context_tokens: None,
                    last_cache_read_tokens: None,
                    total_output_tokens: 0,
                    saw_output_tokens: false,
                    is_truncated: content_truncated,
                    native_anchor_id: id,
                });
            }
            Some("PLANNER_RESPONSE") => {
                if !created_at.is_empty() {
                    updated_at = created_at.to_string();
                }
                let Some(current) = turns.last_mut() else {
                    continue;
                };
                if let Some(si) = step_index {
                    current.native_anchor_id = format!("step-{si}");
                }
                if current.timestamp.is_empty() && !created_at.is_empty() {
                    current.timestamp = created_at.to_string();
                }

                let (thinking_opt, thinking_truncated) =
                    resolve_text_field(rec, line_idx, step_index, "thinking", &full_index);
                let (content_opt, content_truncated) =
                    resolve_text_field(rec, line_idx, step_index, "content", &full_index);
                current.is_truncated |= thinking_truncated || content_truncated;

                // Push order: Thinking -> Text -> ToolCall so single-step content+tool_calls
                // keeps content as final markdown, while multi-step intermediate prose preceding
                // later PLANNER_RESPONSE text is marked intermediate by into_turn().
                if let Some(thinking) = thinking_opt.filter(|s| !s.trim().is_empty()) {
                    current.thinking_parts.push(thinking.clone());
                    current
                        .assistant_blocks
                        .push(AssistantBlock::Thinking { text: thinking });
                }
                if let Some(content) = content_opt.filter(|s| !s.trim().is_empty()) {
                    current.assistant_blocks.push(AssistantBlock::Text {
                        text: content,
                        is_intermediate: false,
                    });
                }
                let hydrated_calls = if is_field_truncated(rec, "tool_calls") {
                    lookup_full_record(&full_index, line_idx, step_index)
                        .and_then(|full| full.get("tool_calls"))
                        .and_then(Value::as_array)
                } else {
                    None
                };
                if let Some(calls) = hydrated_calls.or_else(|| rec.get("tool_calls").and_then(Value::as_array)) {
                    let step_label = step_index
                        .map(|si| si.to_string())
                        .unwrap_or_else(|| line_idx.to_string());
                    for (call_idx, call) in calls.iter().enumerate() {
                        let tool_call = parse_tool_call(call, &step_label, call_idx);
                        let raw_args = call
                            .get("args")
                            .or_else(|| call.get("arguments"))
                            .or_else(|| call.get("input"));
                        current
                            .file_changes
                            .record_tool_call(&tool_call.name, raw_args, "");
                        current.tool_calls.push(tool_call.clone());
                        current
                            .assistant_blocks
                            .push(AssistantBlock::ToolCall { tool_call });
                    }
                }

                if let Some(input_tokens) = rec.get("input_tokens").and_then(Value::as_u64) {
                    current.last_context_tokens = Some(input_tokens);
                }
                if let Some(cache_read) = rec.get("cache_read_tokens").and_then(Value::as_u64) {
                    current.last_cache_read_tokens = Some(cache_read);
                }
                if let Some(output_tokens) = rec.get("output_tokens").and_then(Value::as_u64) {
                    current.total_output_tokens += output_tokens;
                    current.saw_output_tokens = true;
                }
            }
            _ => {}
        }
    }

    let built_turns: Vec<Turn> = turns.into_iter().map(WorkingTurn::into_turn).collect();
    let id = derive_session_id(transcript_path);
    let title = built_turns
        .first()
        .map(|t| derive_title(&t.user_text))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| id.clone());

    let (last_context_tokens, last_cache_read_tokens) = built_turns
        .iter()
        .rev()
        .find(|t| t.last_context_tokens.is_some())
        .map(|t| (t.last_context_tokens, t.last_cache_read_tokens))
        .unwrap_or((None, None));

    let summary = SessionSummary {
        id,
        harness: HarnessKind::Antigravity,
        title,
        cwd,
        file_path: transcript_path.to_string_lossy().into_owned(),
        updated_at,
        turn_count: built_turns.len(),
        last_context_tokens,
        last_cache_read_tokens,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    };

    Ok((summary, built_turns))
}

/// Fast bounded summary parser for Antigravity transcripts.
/// Reads at most 512 KB head + 64 KB tail of `transcript.jsonl` and NEVER loads
/// `transcript_full.jsonl` during session listing.
pub fn parse_antigravity_summary_fast(transcript_path: &Path) -> Result<SessionSummary> {
    let (head, tail, _is_windowed) = read_bounded_head_tail(transcript_path)?;
    let (head_lines, _) = parse_complete_lines(&head);
    let (tail_lines, _) = parse_complete_lines(&tail);

    let mut valid_records = 0usize;
    let mut cwd = String::new();
    let mut title: Option<String> = None;
    let mut updated_at: Option<String> = None;
    let mut turn_count = 0usize;
    let mut last_context_tokens: Option<u64> = None;
    let mut last_cache_read_tokens: Option<u64> = None;

    for line in head_lines.into_iter().chain(tail_lines.into_iter()) {
        let Ok(rec) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        valid_records += 1;

        if let Some(c) = rec
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            cwd = c.to_string();
        }
        let created_at = rec
            .get("created_at")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());

        match rec.get("type").and_then(Value::as_str) {
            Some("USER_INPUT") => {
                if let Some(ts) = created_at {
                    updated_at = Some(ts.to_string());
                }
                turn_count += 1;
                if title.is_none() {
                    if let Some(content) = rec.get("content").and_then(Value::as_str) {
                        let (cleaned, _images) = clean_antigravity_user_text_and_images(content);
                        let derived = derive_title(&cleaned);
                        if !derived.is_empty() {
                            title = Some(derived);
                        }
                    }
                }
            }
            Some("PLANNER_RESPONSE") => {
                if let Some(ts) = created_at {
                    updated_at = Some(ts.to_string());
                }
                if let Some(input) = rec.get("input_tokens").and_then(Value::as_u64) {
                    last_context_tokens = Some(input);
                    last_cache_read_tokens = rec.get("cache_read_tokens").and_then(Value::as_u64);
                }
            }
            _ => {}
        }
    }

    if valid_records == 0 {
        return Err(AdapterError::InvalidForkRequest(
            "no valid JSONL records in Antigravity transcript".to_string(),
        ));
    }

    let id = derive_session_id(transcript_path);
    let title = title.unwrap_or_else(|| id.clone());
    let updated_at = updated_at
        .or_else(|| file_mtime_rfc3339(transcript_path))
        .unwrap_or_default();

    Ok(SessionSummary {
        id,
        harness: HarnessKind::Antigravity,
        title,
        cwd,
        file_path: transcript_path.to_string_lossy().into_owned(),
        updated_at,
        turn_count,
        last_context_tokens,
        last_cache_read_tokens,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    })
}

#[derive(Default)]
struct FullTranscriptIndex {
    by_line: Vec<Option<Value>>,
    by_step_index: HashMap<u64, usize>,
}

fn load_full_transcript_index(path: &Path) -> FullTranscriptIndex {
    let Ok(bytes) = fs::read(path) else {
        return FullTranscriptIndex::default();
    };
    let (lines, _consumed) = parse_complete_lines(&bytes);
    let mut by_line = Vec::with_capacity(lines.len());
    let mut by_step_index = HashMap::new();

    for (idx, line) in lines.into_iter().enumerate() {
        let parsed = serde_json::from_slice::<Value>(line).ok();
        if let Some(ref val) = parsed {
            if let Some(si) = val.get("step_index").and_then(Value::as_u64) {
                by_step_index.insert(si, idx);
            }
        }
        by_line.push(parsed);
    }

    FullTranscriptIndex {
        by_line,
        by_step_index,
    }
}

fn lookup_full_record<'a>(
    index: &'a FullTranscriptIndex,
    line_idx: usize,
    step_index: Option<u64>,
) -> Option<&'a Value> {
    if let Some(Some(candidate)) = index.by_line.get(line_idx) {
        let candidate_step = candidate.get("step_index").and_then(Value::as_u64);
        let compatible = match (step_index, candidate_step) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        if compatible {
            return Some(candidate);
        }
    }
    if let Some(si) = step_index {
        if let Some(&mapped_idx) = index.by_step_index.get(&si) {
            return index.by_line.get(mapped_idx).and_then(Option::as_ref);
        }
    }
    None
}

fn is_field_truncated(rec: &Value, field: &str) -> bool {
    rec.get("truncated_fields")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(field)))
}

fn resolve_text_field(
    rec: &Value,
    line_idx: usize,
    step_index: Option<u64>,
    field: &str,
    full_index: &FullTranscriptIndex,
) -> (Option<String>, bool) {
    let fallback = rec.get(field).and_then(Value::as_str).map(str::to_string);
    if !is_field_truncated(rec, field) {
        return (fallback, false);
    }
    if let Some(full_text) = lookup_full_record(full_index, line_idx, step_index)
        .and_then(|full| full.get(field))
        .and_then(Value::as_str)
    {
        return (Some(full_text.to_string()), false);
    }
    (fallback, true)
}

fn parse_tool_call(call: &Value, step_label: &str, call_idx: usize) -> ToolCallSummary {
    let id = call
        .get("id")
        .or_else(|| call.get("call_id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("call-{step_label}-{call_idx}"));
    let name = call
        .get("name")
        .or_else(|| call.get("tool_name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let input_summary = summarize_tool_value(
        call.get("args")
            .or_else(|| call.get("arguments"))
            .or_else(|| call.get("input")),
    );
    let output_summary = call
        .get("output")
        .or_else(|| call.get("result"))
        .map(|val| summarize_tool_value(Some(val)));
    let is_error = call
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    ToolCallSummary {
        id,
        name,
        input_summary,
        output_summary,
        is_error,
    }
}

fn summarize_tool_value(value: Option<&Value>) -> String {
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

fn derive_session_id(transcript_path: &Path) -> String {
    let parent = transcript_path.parent();
    let grandparent = parent.and_then(Path::parent);
    let great_grandparent = grandparent.and_then(Path::parent);

    if parent.and_then(Path::file_name).and_then(|s| s.to_str()) == Some("logs")
        && grandparent
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            == Some(".system_generated")
    {
        if let Some(conv_id) = great_grandparent
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
        {
            return conv_id.to_string();
        }
    }

    parent
        .and_then(Path::file_name)
        .or_else(|| transcript_path.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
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
    last_context_tokens: Option<u64>,
    last_cache_read_tokens: Option<u64>,
    total_output_tokens: u64,
    saw_output_tokens: bool,
    is_truncated: bool,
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
            total_output_tokens: self.saw_output_tokens.then_some(self.total_output_tokens),
            is_before_compaction: false,
            is_truncated: self.is_truncated,
            native_anchor_id: self.native_anchor_id,
            thinking_count,
            tool_call_count,
            steps_lazy: false,
        }
    }
}
