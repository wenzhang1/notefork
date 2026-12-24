use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::adapters::{
    extract_headings, file_mtime_rfc3339, parse_complete_lines, read_bounded_head_tail,
    truncate_chars, AdapterError, FileChangeTracker, Result,
};
use crate::models::{AssistantBlock, HarnessKind, SessionSummary, ToolCallSummary, Turn};

const SUMMARY_MAX_CHARS: usize = 240;
const TITLE_MAX_CHARS: usize = 80;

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffPayload {
    pub markdown: String,
    pub char_count: usize,
    pub exceeds_budget: bool,
    pub included_turns: usize,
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

pub fn build_antigravity_handoff(
    turns: &[Turn],
    selected_turn_ids: &[String],
    max_chars_warning: usize,
) -> HandoffPayload {
    let selected: HashSet<&str> = selected_turn_ids.iter().map(String::as_str).collect();
    let included: Vec<&Turn> = turns
        .iter()
        .filter(|t| selected.contains(t.id.as_str()))
        .collect();

    if included.is_empty() {
        return HandoffPayload {
            markdown: String::new(),
            char_count: 0,
            exceeds_budget: false,
            included_turns: 0,
        };
    }

    let mut sections = Vec::with_capacity(included.len() + 1);
    sections.push("# Context Handoff\n\nContinuing from the selected turns below:".to_string());

    for turn in &included {
        let mut section = format!("## Turn #{}\n\n### User\n{}", turn.index, turn.user_text);
        if !turn.assistant_markdown.trim().is_empty() {
            section.push_str("\n\n### Assistant\n");
            section.push_str(&turn.assistant_markdown);
        }
        sections.push(section);
    }

    let markdown = sections.join("\n\n");
    let char_count = markdown.chars().count();
    let exceeds_budget = char_count > max_chars_warning;

    HandoffPayload {
        markdown,
        char_count,
        exceeds_budget,
        included_turns: included.len(),
    }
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

fn derive_title(user_text: &str) -> String {
    let first_line = user_text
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::{json, Value};
    use tempfile::tempdir;

    use super::*;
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

    fn truncated_transcript_records() -> Vec<Value> {
        vec![
            json!({
                "step_index": 0,
                "type": "SYSTEM_MESSAGE",
                "created_at": "2026-12-22T01:00:00Z",
                "content": "system prompt"
            }),
            json!({
                "step_index": 1,
                "type": "USER_INPUT",
                "created_at": "2026-12-22T01:00:01Z",
                "content": "Summarize the caching layer design."
            }),
            json!({
                "step_index": 2,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-22T01:00:05Z",
                "model": "gemini-3-pro",
                "thinking": "Let me read the cache module first.",
                "tool_calls": [
                    {
                        "id": "tc-1",
                        "name": "read_file",
                        "args": { "path": "src/cache.rs" },
                        "output": "pub struct Cache;"
                    }
                ],
                "content": "# Cache Overview\n\nTruncated...[truncated]",
                "truncated_fields": ["content"],
                "input_tokens": 14500,
                "cache_read_tokens": 11000,
                "output_tokens": 620
            }),
            json!({
                "step_index": 3,
                "type": "GENERIC",
                "created_at": "2026-12-22T01:00:06Z",
                "content": "generic event"
            }),
        ]
    }

    #[test]
    fn hydrates_truncated_content_from_transcript_full() {
        let dir = tempdir().unwrap();
        let logs_dir = dir.path().join("conv-abc/.system_generated/logs");
        let transcript = logs_dir.join("transcript.jsonl");
        let transcript_full = logs_dir.join("transcript_full.jsonl");

        let compact = truncated_transcript_records();
        write_jsonl(&transcript, &compact);

        let full_markdown = "# Cache Overview\n\n## Eviction Policy\n\nUses LRU with TTL bounds and zero external dependencies.";
        let mut full = compact.clone();
        full[2]["content"] = Value::String(full_markdown.to_string());
        full[2]["truncated_fields"] = json!([]);
        write_jsonl(&transcript_full, &full);

        let (summary, turns) = parse_antigravity_session(&transcript).unwrap();

        assert_eq!(summary.id, "conv-abc");
        assert_eq!(summary.harness, HarnessKind::Antigravity);
        assert_eq!(summary.title, "Summarize the caching layer design.");
        assert_eq!(summary.turn_count, 1);
        assert_eq!(summary.last_context_tokens, Some(14500));
        assert_eq!(summary.last_cache_read_tokens, Some(11000));
        assert_eq!(summary.updated_at, "2026-12-22T01:00:05Z");

        assert_eq!(turns.len(), 1);
        let t = &turns[0];
        assert_eq!(t.index, 1);
        assert_eq!(t.user_text, "Summarize the caching layer design.");
        assert_eq!(t.assistant_markdown, full_markdown);
        assert_eq!(t.headings, vec!["Cache Overview", "Eviction Policy"]);
        assert_eq!(
            t.thinking.as_deref(),
            Some("Let me read the cache module first.")
        );
        assert!(!t.is_truncated);
        assert_eq!(t.tool_calls.len(), 1);
        assert_eq!(t.tool_calls[0].id, "tc-1");
        assert_eq!(t.tool_calls[0].name, "read_file");
        assert_eq!(t.tool_calls[0].input_summary, "src/cache.rs");
        assert_eq!(
            t.tool_calls[0].output_summary.as_deref(),
            Some("pub struct Cache;")
        );
        assert!(t
            .assistant_blocks
            .iter()
            .any(|b| matches!(b, AssistantBlock::ToolCall { .. })));
        assert_eq!(t.last_context_tokens, Some(14500));
        assert_eq!(t.last_cache_read_tokens, Some(11000));
        assert_eq!(t.total_output_tokens, Some(620));
    }

    #[test]
    fn falls_back_gracefully_when_transcript_full_missing_or_short() {
        // Case 1: transcript_full.jsonl is completely missing.
        let dir_missing = tempdir().unwrap();
        let transcript_missing = dir_missing
            .path()
            .join("conv-missing/.system_generated/logs/transcript.jsonl");
        let compact = truncated_transcript_records();
        write_jsonl(&transcript_missing, &compact);

        let (_summary, turns) = parse_antigravity_session(&transcript_missing).unwrap();
        assert_eq!(turns.len(), 1);
        assert_eq!(
            turns[0].assistant_markdown,
            "# Cache Overview\n\nTruncated...[truncated]"
        );
        assert!(turns[0].is_truncated);

        // Case 2: transcript_full.jsonl exists but is shorter than transcript.jsonl.
        let dir_short = tempdir().unwrap();
        let logs_dir = dir_short.path().join("conv-short/.system_generated/logs");
        let transcript_short = logs_dir.join("transcript.jsonl");
        let transcript_full_short = logs_dir.join("transcript_full.jsonl");
        write_jsonl(&transcript_short, &compact);
        write_jsonl(&transcript_full_short, &compact[..2]);

        let (_summary, turns_short) = parse_antigravity_session(&transcript_short).unwrap();
        assert_eq!(turns_short.len(), 1);
        assert_eq!(
            turns_short[0].assistant_markdown,
            "# Cache Overview\n\nTruncated...[truncated]"
        );
        assert!(turns_short[0].is_truncated);
    }

    #[test]
    fn builds_deterministic_prose_only_handoff_with_budget_warning() {
        let dir = tempdir().unwrap();
        let transcript = dir
            .path()
            .join("conv-handoff/.system_generated/logs/transcript.jsonl");
        let records = vec![
            json!({
                "step_index": 1,
                "type": "USER_INPUT",
                "created_at": "2026-12-22T01:00:01Z",
                "content": "First question about auth"
            }),
            json!({
                "step_index": 2,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-22T01:00:02Z",
                "thinking": "Internal secret reasoning",
                "tool_calls": [
                    {
                        "id": "tc-secret",
                        "name": "run_command",
                        "args": { "command": "secret-tool-json-payload" },
                        "output": "raw-tool-output-blob"
                    }
                ],
                "content": "First assistant answer."
            }),
            json!({
                "step_index": 3,
                "type": "USER_INPUT",
                "created_at": "2026-12-22T01:01:01Z",
                "content": "Unselected turn prompt"
            }),
            json!({
                "step_index": 4,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-22T01:01:02Z",
                "content": "Unselected turn reply."
            }),
            json!({
                "step_index": 5,
                "type": "USER_INPUT",
                "created_at": "2026-12-22T01:02:01Z",
                "content": "Third question about rollout"
            }),
            json!({
                "step_index": 6,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-22T01:02:02Z",
                "content": "Third assistant answer."
            }),
        ];
        write_jsonl(&transcript, &records);

        let (_summary, turns) = parse_antigravity_session(&transcript).unwrap();
        let selected = vec![turns[0].id.clone(), turns[2].id.clone()];

        let payload_ok = build_antigravity_handoff(&turns, &selected, 10_000);
        let payload_repeat = build_antigravity_handoff(&turns, &selected, 10_000);

        assert_eq!(payload_ok, payload_repeat);
        assert_eq!(payload_ok.included_turns, 2);
        assert_eq!(payload_ok.char_count, payload_ok.markdown.chars().count());
        assert!(!payload_ok.exceeds_budget);

        assert!(payload_ok.markdown.contains("First question about auth"));
        assert!(payload_ok.markdown.contains("First assistant answer."));
        assert!(payload_ok.markdown.contains("Third question about rollout"));
        assert!(payload_ok.markdown.contains("Third assistant answer."));
        assert!(!payload_ok.markdown.contains("Unselected turn prompt"));
        assert!(!payload_ok.markdown.contains("Unselected turn reply."));
        assert!(!payload_ok.markdown.contains("secret-tool-json-payload"));
        assert!(!payload_ok.markdown.contains("raw-tool-output-blob"));
        assert!(!payload_ok.markdown.contains("Internal secret reasoning"));

        let payload_over = build_antigravity_handoff(&turns, &selected, payload_ok.char_count - 1);
        assert!(payload_over.exceeds_budget);
        assert_eq!(payload_over.char_count, payload_ok.char_count);

        let payload_exact = build_antigravity_handoff(&turns, &selected, payload_ok.char_count);
        assert!(!payload_exact.exceeds_budget);
    }

    #[test]
    fn hydrates_by_step_index_and_ignores_partial_trailing_line() {
        let dir = tempdir().unwrap();
        let logs_dir = dir.path().join("conv-step/.system_generated/logs");
        let transcript = logs_dir.join("transcript.jsonl");
        let transcript_full = logs_dir.join("transcript_full.jsonl");

        let mut compact = json!({
            "step_index": 5,
            "type": "USER_INPUT",
            "created_at": "2026-12-22T01:00:01Z",
            "content": "Ask"
        })
        .to_string();
        compact.push('\n');
        compact.push_str(
            &json!({
                "step_index": 6,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-22T01:00:02Z",
                "content": "short...",
                "truncated_fields": ["content"]
            })
            .to_string(),
        );
        compact.push('\n');
        compact.push_str("{\"step_index\":7,\"type\":\"USER_INPUT\",\"content\":\"half");
        fs::create_dir_all(&logs_dir).unwrap();
        fs::write(&transcript, compact).unwrap();

        // Full file starts with step_index 6 directly on line 0 (shifted line offset).
        write_jsonl(
            &transcript_full,
            &[json!({
                "step_index": 6,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-22T01:00:02Z",
                "content": "Full hydrated answer by step_index."
            })],
        );

        let (_summary, turns) = parse_antigravity_session(&transcript).unwrap();
        assert_eq!(turns.len(), 1);
        assert_eq!(
            turns[0].assistant_markdown,
            "Full hydrated answer by step_index."
        );
        assert!(!turns[0].is_truncated);
    }

    #[test]
    fn cleans_user_request_metadata_tags_and_extracts_uploaded_images() {
        let dir = tempdir().unwrap();
        let transcript = dir
            .path()
            .join("conv-clean/.system_generated/logs/transcript.jsonl");
        let raw_content = "\
<USER_REQUEST>
ok，我觉得现在效果还不错，还有几个问题：
1. 图片可以展示吗？
</USER_REQUEST>
<ADDITIONAL_METADATA>
The current local time is: 2026-12-22T17:16:18-08:00.

The user has uploaded 2 image(s):
- /Users/dev/.gemini/antigravity/brain/conv-clean/.user_uploaded/media_1.jpg
- /Users/dev/.gemini/antigravity/brain/conv-clean/.user_uploaded/media_2.png
You can embed these images in an artifact if you need the USER to review them.
</ADDITIONAL_METADATA>";

        write_jsonl(
            &transcript,
            &[
                json!({
                    "step_index": 1,
                    "type": "USER_INPUT",
                    "created_at": "2026-12-22T01:00:01Z",
                    "content": raw_content
                }),
                json!({
                    "step_index": 2,
                    "type": "PLANNER_RESPONSE",
                    "created_at": "2026-12-22T01:00:02Z",
                    "content": "Sure, I can render them."
                }),
            ],
        );

        let (summary, turns) = parse_antigravity_session(&transcript).unwrap();
        assert_eq!(summary.title, "ok，我觉得现在效果还不错，还有几个问题：");
        assert_eq!(turns.len(), 1);
        assert_eq!(
            turns[0].user_text,
            "ok，我觉得现在效果还不错，还有几个问题：\n1. 图片可以展示吗？"
        );
        assert_eq!(
            turns[0].user_images,
            vec![
                "/Users/dev/.gemini/antigravity/brain/conv-clean/.user_uploaded/media_1.jpg",
                "/Users/dev/.gemini/antigravity/brain/conv-clean/.user_uploaded/media_2.png",
            ]
        );

        let fast = parse_antigravity_summary_fast(&transcript).unwrap();
        assert_eq!(fast.title, "ok，我觉得现在效果还不错，还有几个问题：");
    }

    #[test]
    fn loads_antigravity_conversation_summaries_db_metadata_and_subagent_flag() {
        let dir = tempdir().unwrap();
        let agy_home = dir.path().join(".gemini/antigravity");
        let brain = agy_home.join("brain");
        fs::create_dir_all(&brain).unwrap();

        let conn = Connection::open(agy_home.join("conversation_summaries.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                preview TEXT NOT NULL DEFAULT '',
                workspace_uris TEXT NOT NULL DEFAULT '',
                parent_conversation_id TEXT NOT NULL DEFAULT '',
                nesting_depth INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO conversation_summaries VALUES (
                'conv-main',
                'AI Coding Tools Feature Discussion',
                'AI Coding Tools Feature Discussion',
                '[\"file:///Users/dev/workspace/Sports%20Club\"]',
                '',
                0
            );
            INSERT INTO conversation_summaries VALUES (
                'conv-sub',
                '',
                '',
                '[]',
                'conv-main',
                1
            );",
        )
        .unwrap();

        let meta = load_antigravity_metadata(&brain);
        let main_meta = meta.get("conv-main").unwrap();
        assert_eq!(
            main_meta.title.as_deref(),
            Some("AI Coding Tools Feature Discussion")
        );
        assert_eq!(
            main_meta.cwd.as_deref(),
            Some("/Users/dev/workspace/Sports Club")
        );
        assert!(!main_meta.is_subagent);

        let sub_meta = meta.get("conv-sub").unwrap();
        assert!(sub_meta.is_subagent);
    }

    #[test]
    fn preserves_artifact_approval_prefix_when_user_request_tag_is_empty() {
        let raw = "Comments on artifact URI: file:///Users/dev/design-spec.md\n\nThe user has approved this document.\n\n\n<USER_REQUEST>\n\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-12-22.\n</ADDITIONAL_METADATA>";
        let (cleaned, images) = clean_antigravity_user_text_and_images(raw);
        assert!(images.is_empty());
        assert_eq!(
            cleaned,
            "Comments on artifact URI: file:///Users/dev/design-spec.md\n\nThe user has approved this document."
        );
    }

    #[test]
    fn hydrates_truncated_tool_calls_from_transcript_full_for_modified_files_diff() {
        let dir = tempdir().unwrap();
        let logs = dir.path().join(".system_generated").join("logs");
        fs::create_dir_all(&logs).unwrap();
        let compact = logs.join("transcript.jsonl");
        let full = logs.join("transcript_full.jsonl");

        write_jsonl(
            &compact,
            &[
                json!({
                    "type": "USER_INPUT",
                    "step_index": 1,
                    "created_at": "2026-12-23T10:00:00Z",
                    "content": "Update FileViewer"
                }),
                json!({
                    "type": "PLANNER_RESPONSE",
                    "step_index": 2,
                    "created_at": "2026-12-23T10:00:05Z",
                    "content": "Updated FileViewer.",
                    "truncated_fields": ["tool_calls"],
                    "tool_calls": [{
                        "name": "edit_file",
                        "args": {
                            "Path": "\"/repo/src/FileViewer.tsx\"",
                            "Edits": "[{\"Target\":\"old\", ... [truncated]"
                        }
                    }]
                }),
            ],
        );

        write_jsonl(
            &full,
            &[
                json!({
                    "type": "USER_INPUT",
                    "step_index": 1,
                    "created_at": "2026-12-23T10:00:00Z",
                    "content": "Update FileViewer"
                }),
                json!({
                    "type": "PLANNER_RESPONSE",
                    "step_index": 2,
                    "created_at": "2026-12-23T10:00:05Z",
                    "content": "Updated FileViewer.",
                    "tool_calls": [{
                        "name": "edit_file",
                        "args": {
                            "Path": "\"/repo/src/FileViewer.tsx\"",
                            "Edits": "[{\"Target\":\"const a = 1;\\nconst b = 2;\",\"Replacement\":\"const a = 1;\\nconst b = 20;\\nconst c = 30;\"}]"
                        }
                    }]
                }),
            ],
        );

        let (_summary, turns) = parse_antigravity_session(&compact).unwrap();
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].modified_files.len(), 1);
        let mf = &turns[0].modified_files[0];
        assert_eq!(mf.path, "/repo/src/FileViewer.tsx");
        assert_eq!(mf.added_lines, 2);
        assert_eq!(mf.removed_lines, 1);
        let diff = mf.diff_preview.as_deref().expect("hydrated diff_preview");
        assert!(diff.contains("-const b = 2;"));
        assert!(diff.contains("+const b = 20;"));
        assert!(diff.contains("+const c = 30;"));
    }
}
