use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde_json::{json, Value};
use uuid::Uuid;

use crate::adapters::{
    atomic_write, extract_headings, file_mtime_rfc3339, parse_complete_lines,
    read_bounded_head_tail, truncate_chars, AdapterError, FileChangeTracker, ForkedSessionResult,
    Result,
};
use crate::models::{AssistantBlock, HarnessKind, SessionSummary, ToolCallSummary, Turn};

const SUMMARY_MAX_CHARS: usize = 240;
const TITLE_MAX_CHARS: usize = 80;

pub fn encode_cwd(cwd: &str) -> String {
    cwd.replace('/', "-")
}

pub fn parse_claude_session(path: &Path) -> Result<(SessionSummary, Vec<Turn>)> {
    let bytes = fs::read(path)?;
    let records = parse_records(&bytes)?;
    let uuid_to_idx = build_uuid_index(&records);

    let leaf_uuid = resolve_active_leaf_uuid(&records, &uuid_to_idx);
    let active_indices = leaf_uuid
        .map(|leaf| walk_active_chain(&records, &uuid_to_idx, leaf))
        .unwrap_or_default();

    let turns = build_turns(&records, &active_indices);

    let id = latest_field_str(&records, &active_indices, "sessionId")
        .or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    let cwd = latest_field_str(&records, &active_indices, "cwd").unwrap_or_default();
    let updated_at = latest_field_str(&records, &active_indices, "timestamp").unwrap_or_default();
    let meta_title = extract_claude_metadata_title(&records);
    let title = meta_title
        .or_else(|| {
            turns
                .first()
                .map(|t| derive_title(&t.user_text))
                .filter(|t| !t.is_empty())
        })
        .unwrap_or_else(|| id.clone());

    let (last_context_tokens, last_cache_read_tokens) = turns
        .iter()
        .rev()
        .find(|t| t.last_context_tokens.is_some())
        .map(|t| (t.last_context_tokens, t.last_cache_read_tokens))
        .unwrap_or((None, None));

    let summary = SessionSummary {
        id,
        harness: HarnessKind::Claude,
        title,
        cwd,
        file_path: path.to_string_lossy().into_owned(),
        updated_at,
        turn_count: turns.len(),
        last_context_tokens,
        last_cache_read_tokens,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    };

    Ok((summary, turns))
}

/// Fast bounded summary parser for session-list indexing and live watcher updates.
/// Reads at most 512 KB head + 64 KB tail without loading multi-MB transcripts.
pub fn parse_claude_summary_fast(path: &Path) -> Result<SessionSummary> {
    let (head, tail, _is_windowed) = read_bounded_head_tail(path)?;
    let (head_lines, _) = parse_complete_lines(&head);
    let (tail_lines, _) = parse_complete_lines(&tail);

    let mut valid_records = 0usize;
    let mut id: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut custom_title: Option<String> = None;
    let mut ai_title: Option<String> = None;
    let mut summary_title: Option<String> = None;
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

        match rec_type(&rec) {
            Some("custom-title") => {
                if let Some(t) = rec
                    .get("customTitle")
                    .and_then(Value::as_str)
                    .map(derive_title)
                    .filter(|s| !s.is_empty())
                {
                    custom_title = Some(t);
                }
            }
            Some("ai-title") => {
                if let Some(t) = rec
                    .get("aiTitle")
                    .and_then(Value::as_str)
                    .map(derive_title)
                    .filter(|s| !s.is_empty())
                {
                    ai_title = Some(t);
                }
            }
            Some("summary") => {
                if let Some(t) = rec
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(derive_title)
                    .filter(|s| !s.is_empty())
                {
                    summary_title = Some(t);
                }
            }
            _ => {}
        }

        if let Some(sid) = rec
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            id = Some(sid.to_string());
        }
        if let Some(c) = rec
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            cwd = Some(c.to_string());
        }
        if let Some(ts) = rec
            .get("timestamp")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            updated_at = Some(ts.to_string());
        }
        if !is_sidechain(&rec) && !is_meta(&rec) {
            if let Some(user_text) = extract_human_user_text(&rec) {
                turn_count += 1;
                if title.is_none() {
                    let derived = derive_title(&user_text);
                    if !derived.is_empty() {
                        title = Some(derived);
                    }
                }
            } else if rec_type(&rec) == Some("assistant") {
                if let Some(usage) = rec.get("message").and_then(|m| m.get("usage")) {
                    let input = usage
                        .get("input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cache_create = usage
                        .get("cache_creation_input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cache_read = usage
                        .get("cache_read_input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    if input > 0 || cache_create > 0 || cache_read > 0 {
                        last_context_tokens = Some(input + cache_create + cache_read);
                        last_cache_read_tokens = Some(cache_read);
                    }
                }
            }
        }
    }

    if valid_records == 0 {
        return Err(AdapterError::InvalidForkRequest(
            "no valid JSONL records in Claude session".to_string(),
        ));
    }

    let id = id
        .or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    let title = custom_title
        .or(ai_title)
        .or(summary_title)
        .or(title)
        .unwrap_or_else(|| id.clone());
    let updated_at = updated_at
        .or_else(|| file_mtime_rfc3339(path))
        .unwrap_or_default();

    Ok(SessionSummary {
        id,
        harness: HarnessKind::Claude,
        title,
        cwd: cwd.unwrap_or_default(),
        file_path: path.to_string_lossy().into_owned(),
        updated_at,
        turn_count,
        last_context_tokens,
        last_cache_read_tokens,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    })
}

pub fn fork_claude_session(
    source_path: &Path,
    projects_root: &Path,
    target_anchor_uuid: &str,
    excluded_turn_ids: &[String],
    new_cwd: Option<&str>,
) -> Result<ForkedSessionResult> {
    let bytes = fs::read(source_path)?;
    let records = parse_records(&bytes)?;
    let uuid_to_idx = build_uuid_index(&records);

    let &anchor_idx = uuid_to_idx
        .get(target_anchor_uuid)
        .ok_or_else(|| AdapterError::AnchorNotFound {
            anchor_id: target_anchor_uuid.to_string(),
        })?;

    let chain_indices = walk_active_chain(&records, &uuid_to_idx, target_anchor_uuid);
    let ownership = classify_chain_turns(&records, &chain_indices);

    let excluded_set: HashSet<&str> = excluded_turn_ids.iter().map(String::as_str).collect();
    for turn in &ownership.turns {
        if excluded_set.contains(turn.id.as_str()) && turn.is_before_compaction {
            return Err(AdapterError::PreCompactionPruneBlocked {
                turn_id: turn.id.clone(),
            });
        }
    }

    if let Some(anchor_owner) = ownership.record_turn_id.get(&anchor_idx).and_then(Option::as_deref)
    {
        if excluded_set.contains(anchor_owner) {
            return Err(AdapterError::InvalidForkRequest(format!(
                "cannot exclude the target anchor's own turn: {anchor_owner}"
            )));
        }
    }

    let new_session_id = Uuid::new_v4().to_string();

    let mut dropped_uuids: HashSet<String> = HashSet::new();
    let mut kept_chain: Vec<(usize, Option<String>)> = Vec::new();
    let mut prev_kept_uuid: Option<String> = None;
    let mut last_kept_prompt: Option<String> = None;

    for &idx in &chain_indices {
        let rec = &records[idx];
        let owner_turn = ownership.record_turn_id.get(&idx).and_then(Option::as_deref);
        let is_excluded = owner_turn.is_some_and(|tid| excluded_set.contains(tid));

        if is_excluded {
            if let Some(u) = rec_uuid(rec) {
                dropped_uuids.insert(u.to_string());
            }
            continue;
        }

        let relinked_parent = rec
            .get("parentUuid")
            .and_then(Value::as_str)
            .filter(|parent| dropped_uuids.contains(*parent))
            .map(|_| prev_kept_uuid.clone());

        if let Some(prompt) = extract_human_user_text(rec) {
            last_kept_prompt = Some(prompt);
        }

        kept_chain.push((idx, relinked_parent.flatten()));
        if let Some(u) = rec_uuid(rec) {
            prev_kept_uuid = Some(u.to_string());
        }
    }

    let target_cwd = match new_cwd {
        Some(cwd) => cwd.to_string(),
        None => {
            let kept_indices: Vec<usize> = kept_chain.iter().map(|(idx, _)| *idx).collect();
            latest_field_str(&records, &kept_indices, "cwd").unwrap_or_default()
        }
    };

    let target_dir = if new_cwd.is_none() {
        source_path
            .parent()
            .filter(|parent| parent.starts_with(projects_root))
            .map(Path::to_path_buf)
            .unwrap_or_else(|| projects_root.join(encode_cwd(&target_cwd)))
    } else {
        projects_root.join(encode_cwd(&target_cwd))
    };
    let new_file_path = target_dir.join(format!("{new_session_id}.jsonl"));

    let mut output = String::new();

    // Retain preceding session-level metadata records without UUIDs (excluding last-prompt
    // and sidechain records).
    for (idx, rec) in records.iter().enumerate() {
        if idx > anchor_idx {
            break;
        }
        if rec_uuid(rec).is_some()
            || rec_type(rec) == Some("last-prompt")
            || is_sidechain(rec)
        {
            continue;
        }
        let mut cloned = rec.clone();
        rewrite_session_and_cwd(&mut cloned, &new_session_id, &target_cwd);
        append_json_line(&mut output, &cloned)?;
    }

    for (idx, relinked_parent) in &kept_chain {
        let mut cloned = records[*idx].clone();
        if let Some(parent_uuid) = relinked_parent {
            if let Some(obj) = cloned.as_object_mut() {
                obj.insert("parentUuid".to_string(), Value::String(parent_uuid.clone()));
            }
        } else if records[*idx]
            .get("parentUuid")
            .and_then(Value::as_str)
            .is_some_and(|p| dropped_uuids.contains(p))
        {
            if let Some(obj) = cloned.as_object_mut() {
                obj.insert("parentUuid".to_string(), Value::Null);
            }
        }
        rewrite_session_and_cwd(&mut cloned, &new_session_id, &target_cwd);
        append_json_line(&mut output, &cloned)?;
    }

    let leaf_uuid = prev_kept_uuid.unwrap_or_else(|| target_anchor_uuid.to_string());
    let mut last_prompt_obj = json!({
        "type": "last-prompt",
        "sessionId": new_session_id,
        "leafUuid": leaf_uuid,
    });
    if let Some(obj) = last_prompt_obj.as_object_mut() {
        if !target_cwd.is_empty() {
            obj.insert("cwd".to_string(), Value::String(target_cwd.clone()));
        }
        if let Some(prompt) = last_kept_prompt {
            obj.insert("lastPrompt".to_string(), Value::String(prompt));
        }
    }
    append_json_line(&mut output, &last_prompt_obj)?;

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
        let value: Value = serde_json::from_slice(line)?;
        records.push(value);
    }
    Ok(records)
}

fn build_uuid_index(records: &[Value]) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    for (idx, rec) in records.iter().enumerate() {
        if let Some(u) = rec_uuid(rec) {
            map.insert(u.to_string(), idx);
        }
    }
    map
}

fn resolve_active_leaf_uuid<'a>(
    records: &'a [Value],
    uuid_to_idx: &HashMap<String, usize>,
) -> Option<&'a str> {
    // `last-prompt` is a periodically written checkpoint of the active branch
    // (its leafUuid can lag behind records appended later in the same live turn).
    let checkpoint_leaf = records.iter().rev().find_map(|rec| {
        if rec_type(rec) == Some("last-prompt") {
            rec.get("leafUuid")
                .and_then(Value::as_str)
                .filter(|leaf| uuid_to_idx.contains_key(*leaf))
        } else {
            None
        }
    });

    let newest_active_record = records.iter().rev().find_map(|rec| {
        if is_sidechain(rec) {
            return None;
        }
        if matches!(rec_type(rec), Some("user") | Some("assistant")) {
            rec_uuid(rec)
        } else {
            None
        }
    });

    match (checkpoint_leaf, newest_active_record) {
        (Some(checkpoint), Some(newest))
            if newest == checkpoint
                || chain_contains_ancestor(records, uuid_to_idx, newest, checkpoint) =>
        {
            // The newest record continues the checkpointed branch (records were
            // appended after the last `last-prompt` was written) — follow it.
            Some(newest)
        }
        // Either a record is an abandoned sibling branch (e.g. after `/rewind`),
        // or there is no newer user/assistant record: keep the checkpoint leaf.
        (Some(checkpoint), _) => Some(checkpoint),
        (None, Some(newest)) => Some(newest),
        (None, None) => None,
    }
}

fn chain_contains_ancestor(
    records: &[Value],
    uuid_to_idx: &HashMap<String, usize>,
    start_uuid: &str,
    ancestor_uuid: &str,
) -> bool {
    let mut seen = HashSet::new();
    let mut current = Some(start_uuid);
    while let Some(u) = current {
        if u == ancestor_uuid {
            return true;
        }
        let Some(&idx) = uuid_to_idx.get(u) else {
            break;
        };
        if !seen.insert(idx) {
            break;
        }
        current = parent_uuid_of(&records[idx]);
    }
    false
}

fn walk_active_chain(
    records: &[Value],
    uuid_to_idx: &HashMap<String, usize>,
    leaf_uuid: &str,
) -> Vec<usize> {
    let mut indices = Vec::new();
    let mut seen = HashSet::new();
    let mut current = Some(leaf_uuid);

    while let Some(u) = current {
        let Some(&idx) = uuid_to_idx.get(u) else {
            break;
        };
        if !seen.insert(idx) {
            break;
        }
        indices.push(idx);
        current = parent_uuid_of(&records[idx]);
    }

    indices.reverse();
    indices
}

fn parent_uuid_of(rec: &Value) -> Option<&str> {
    rec.get("parentUuid").and_then(Value::as_str).or_else(|| {
        if is_compact_boundary(rec) {
            rec.get("logicalParentUuid").and_then(Value::as_str)
        } else {
            None
        }
    })
}

fn rec_type(rec: &Value) -> Option<&str> {
    rec.get("type").and_then(Value::as_str)
}

fn rec_uuid(rec: &Value) -> Option<&str> {
    rec.get("uuid").and_then(Value::as_str)
}

fn is_sidechain(rec: &Value) -> bool {
    rec.get("isSidechain")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn is_meta(rec: &Value) -> bool {
    rec.get("isMeta").and_then(Value::as_bool).unwrap_or(false)
}

fn is_compact_boundary(rec: &Value) -> bool {
    rec_type(rec) == Some("system")
        && rec.get("subtype").and_then(Value::as_str) == Some("compact_boundary")
}

fn extract_claude_metadata_title(records: &[Value]) -> Option<String> {
    let mut custom_title: Option<String> = None;
    let mut ai_title: Option<String> = None;
    let mut summary_title: Option<String> = None;
    for rec in records {
        match rec_type(rec) {
            Some("custom-title") => {
                if let Some(t) = rec
                    .get("customTitle")
                    .and_then(Value::as_str)
                    .map(derive_title)
                    .filter(|s| !s.is_empty())
                {
                    custom_title = Some(t);
                }
            }
            Some("ai-title") => {
                if let Some(t) = rec
                    .get("aiTitle")
                    .and_then(Value::as_str)
                    .map(derive_title)
                    .filter(|s| !s.is_empty())
                {
                    ai_title = Some(t);
                }
            }
            Some("summary") => {
                if let Some(t) = rec
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(derive_title)
                    .filter(|s| !s.is_empty())
                {
                    summary_title = Some(t);
                }
            }
            _ => {}
        }
    }
    custom_title.or(ai_title).or(summary_title)
}

fn extract_human_user_images(rec: &Value) -> Vec<String> {
    if rec_type(rec) != Some("user") || is_sidechain(rec) || is_meta(rec) {
        return Vec::new();
    }
    let Some(Value::Array(items)) = rec.get("message").and_then(|m| m.get("content")) else {
        return Vec::new();
    };
    let mut images = Vec::new();
    for item in items {
        if item.get("type").and_then(Value::as_str) == Some("image") {
            if let Some(source) = item.get("source") {
                if source.get("type").and_then(Value::as_str) == Some("base64") {
                    if let (Some(media_type), Some(data)) = (
                        source.get("media_type").and_then(Value::as_str),
                        source.get("data").and_then(Value::as_str),
                    ) {
                        if !media_type.is_empty() && !data.is_empty() {
                            images.push(format!("data:{media_type};base64,{data}"));
                        }
                    }
                }
            }
        }
    }
    images
}

fn is_compact_summary(rec: &Value) -> bool {
    rec.get("isCompactSummary")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn rec_origin_kind(rec: &Value) -> Option<&str> {
    rec.get("origin")
        .and_then(|o| o.get("kind"))
        .and_then(Value::as_str)
}

fn extract_xml_tag_body<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)?;
    let inner = text[start..start + end].trim();
    (!inner.is_empty()).then_some(inner)
}

fn is_synthetic_claude_user_record(rec: &Value, raw_text: &str) -> bool {
    if is_compact_summary(rec) {
        return true;
    }
    if let Some(kind) = rec_origin_kind(rec) {
        if matches!(
            kind,
            "task-notification" | "peer" | "auto-continuation" | "system"
        ) {
            return true;
        }
    }
    let trimmed = raw_text.trim_start();
    const SYNTHETIC_PREFIXES: &[&str] = &[
        "<task-notification>",
        "<local-command-stdout>",
        "<local-command-stderr>",
        "<local-command-caveat>",
        "<system-reminder>",
    ];
    SYNTHETIC_PREFIXES.iter().any(|p| trimmed.starts_with(p))
}

fn clean_claude_slash_command(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !trimmed.contains("<command-name>") && !trimmed.contains("<command-message>") {
        return None;
    }
    let cmd_name = extract_xml_tag_body(trimmed, "command-name")
        .or_else(|| extract_xml_tag_body(trimmed, "command-message"))?;
    let normalized = if cmd_name.starts_with('/') {
        cmd_name.to_string()
    } else {
        format!("/{cmd_name}")
    };
    if let Some(args) = extract_xml_tag_body(trimmed, "command-args") {
        Some(format!("{normalized} {args}"))
    } else {
        Some(normalized)
    }
}

fn extract_raw_user_text(rec: &Value) -> Option<String> {
    if rec_type(rec) != Some("user") || is_sidechain(rec) || is_meta(rec) {
        return None;
    }
    let content = rec.get("message")?.get("content")?;
    match content {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Array(items) => {
            let parts: Vec<&str> = items
                .iter()
                .filter(|item| item.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .collect();
            (!parts.is_empty()).then(|| parts.join("\n\n"))
        }
        _ => None,
    }
}

fn parse_synthetic_user_step(rec: &Value) -> Option<ToolCallSummary> {
    let raw = extract_raw_user_text(rec)?;
    if !is_synthetic_claude_user_record(rec, &raw) {
        return None;
    }
    let trimmed = raw.trim();
    let id = rec_uuid(rec).unwrap_or("synthetic").to_string();

    if rec_origin_kind(rec) == Some("task-notification") || trimmed.starts_with("<task-notification>") {
        let status = extract_xml_tag_body(trimmed, "status").unwrap_or("completed");
        let summary = extract_xml_tag_body(trimmed, "summary")
            .unwrap_or("Background task notification");
        let task_id = extract_xml_tag_body(trimmed, "task-id");
        let input_summary = match task_id {
            Some(tid) => truncate_chars(&format!("[{tid}] {summary}"), SUMMARY_MAX_CHARS),
            None => truncate_chars(summary, SUMMARY_MAX_CHARS),
        };
        return Some(ToolCallSummary {
            id,
            name: "task-notification".to_string(),
            input_summary,
            output_summary: Some(status.to_string()),
            is_error: status.eq_ignore_ascii_case("failed")
                || status.eq_ignore_ascii_case("error"),
        });
    }

    if let Some(stdout) = extract_xml_tag_body(trimmed, "local-command-stdout") {
        return Some(ToolCallSummary {
            id,
            name: "local-command".to_string(),
            input_summary: truncate_chars(stdout, SUMMARY_MAX_CHARS),
            output_summary: None,
            is_error: false,
        });
    }

    if let Some(stderr) = extract_xml_tag_body(trimmed, "local-command-stderr") {
        return Some(ToolCallSummary {
            id,
            name: "local-command".to_string(),
            input_summary: truncate_chars(stderr, SUMMARY_MAX_CHARS),
            output_summary: None,
            is_error: true,
        });
    }

    None
}

fn extract_human_user_text(rec: &Value) -> Option<String> {
    let raw = extract_raw_user_text(rec)?;
    if is_synthetic_claude_user_record(rec, &raw) {
        return None;
    }
    if let Some(cmd) = clean_claude_slash_command(&raw) {
        return Some(cmd);
    }
    Some(raw)
}

struct TurnMeta {
    id: String,
    is_before_compaction: bool,
}

struct ChainOwnership {
    turns: Vec<TurnMeta>,
    record_turn_id: HashMap<usize, Option<String>>,
}

fn classify_chain_turns(records: &[Value], chain_indices: &[usize]) -> ChainOwnership {
    let mut turns: Vec<TurnMeta> = Vec::new();
    let mut record_turn_id: HashMap<usize, Option<String>> = HashMap::new();
    let mut current_turn_id: Option<String> = None;

    for &idx in chain_indices {
        let rec = &records[idx];
        if is_compact_boundary(rec) {
            for turn in &mut turns {
                turn.is_before_compaction = true;
            }
            record_turn_id.insert(idx, None);
            current_turn_id = None;
            continue;
        }

        if extract_human_user_text(rec).is_some() {
            let tid = rec_uuid(rec)
                .map(str::to_string)
                .unwrap_or_else(|| format!("turn-{idx}"));
            turns.push(TurnMeta {
                id: tid.clone(),
                is_before_compaction: false,
            });
            record_turn_id.insert(idx, Some(tid.clone()));
            current_turn_id = Some(tid);
        } else {
            record_turn_id.insert(idx, current_turn_id.clone());
        }
    }

    ChainOwnership {
        turns,
        record_turn_id,
    }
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

fn build_turns(records: &[Value], active_indices: &[usize]) -> Vec<Turn> {
    let mut turns: Vec<WorkingTurn> = Vec::new();

    for &idx in active_indices {
        let rec = &records[idx];
        if is_sidechain(rec) {
            continue;
        }

        if is_compact_boundary(rec) {
            for turn in &mut turns {
                turn.is_before_compaction = true;
            }
            continue;
        }

        if let Some(user_text) = extract_human_user_text(rec) {
            let user_images = extract_human_user_images(rec);
            let id = rec_uuid(rec)
                .map(str::to_string)
                .unwrap_or_else(|| format!("turn-{idx}"));
            let timestamp = rec
                .get("timestamp")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            turns.push(WorkingTurn {
                id: id.clone(),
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
                native_anchor_id: id,
            });
            continue;
        }

        let Some(current) = turns.last_mut() else {
            continue;
        };

        if matches!(rec_type(rec), Some("user") | Some("assistant")) {
            if let Some(u) = rec_uuid(rec) {
                current.native_anchor_id = u.to_string();
            }
            if current.timestamp.is_empty() {
                if let Some(ts) = rec.get("timestamp").and_then(Value::as_str) {
                    current.timestamp = ts.to_string();
                }
            }
        }

        match rec_type(rec) {
            Some("assistant") => append_assistant_record(current, rec),
            Some("user") => {
                if let Some(step) = parse_synthetic_user_step(rec) {
                    current.tool_calls.push(step.clone());
                    current
                        .assistant_blocks
                        .push(AssistantBlock::ToolCall { tool_call: step });
                } else {
                    append_tool_results(current, rec);
                }
            }
            _ => {}
        }
    }

    turns.into_iter().map(WorkingTurn::into_turn).collect()
}

fn append_assistant_record(turn: &mut WorkingTurn, rec: &Value) {
    let Some(message) = rec.get("message") else {
        return;
    };

    if let Some(usage) = message.get("usage") {
        let input = usage
            .get("input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cache_create = usage
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cache_read = usage
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let output = usage
            .get("output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);

        turn.last_context_tokens = Some(input + cache_create + cache_read);
        turn.last_cache_read_tokens = Some(cache_read);
        turn.total_output_tokens += output;
        turn.saw_usage = true;
    }

    let Some(content) = message.get("content") else {
        return;
    };

    match content {
        Value::String(text) => {
            if !text.trim().is_empty() {
                turn.assistant_blocks.push(AssistantBlock::Text {
                    text: text.clone(),
                    is_intermediate: false,
                });
            }
        }
        Value::Array(items) => {
            for item in items {
                match item.get("type").and_then(Value::as_str) {
                    Some("thinking") => {
                        if let Some(text) = item.get("thinking").and_then(Value::as_str) {
                            if !text.trim().is_empty() {
                                turn.thinking_parts.push(text.to_string());
                                turn.assistant_blocks.push(AssistantBlock::Thinking {
                                    text: text.to_string(),
                                });
                            }
                        }
                    }
                    Some("text") => {
                        if let Some(text) = item.get("text").and_then(Value::as_str) {
                            if !text.trim().is_empty() {
                                turn.assistant_blocks.push(AssistantBlock::Text {
                                    text: text.to_string(),
                                    is_intermediate: false,
                                });
                            }
                        }
                    }
                    Some("tool_use") => {
                        let id = item
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let input_summary = summarize_tool_input(item.get("input"));
                        let rec_cwd = rec.get("cwd").and_then(Value::as_str).unwrap_or("");
                        turn.file_changes
                            .record_tool_call(&name, item.get("input"), rec_cwd);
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
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn append_tool_results(turn: &mut WorkingTurn, rec: &Value) {
    let Some(items) = rec
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    else {
        return;
    };

    for item in items {
        if item.get("type").and_then(Value::as_str) != Some("tool_result") {
            continue;
        }
        let Some(tool_use_id) = item.get("tool_use_id").and_then(Value::as_str) else {
            continue;
        };
        let output_summary = extract_tool_result_text(item.get("content"));
        let is_error = item
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if let Some(&(tc_idx, block_idx)) = turn.tool_call_locs.get(tool_use_id) {
            if let Some(tc) = turn.tool_calls.get_mut(tc_idx) {
                tc.output_summary = output_summary.clone();
                tc.is_error = is_error;
            }
            if let Some(AssistantBlock::ToolCall { tool_call }) =
                turn.assistant_blocks.get_mut(block_idx)
            {
                tool_call.output_summary = output_summary;
                tool_call.is_error = is_error;
            }
        }
    }
}

fn summarize_tool_input(input: Option<&Value>) -> String {
    let Some(input) = input else {
        return String::new();
    };
    if let Some(obj) = input.as_object() {
        for key in ["command", "file_path", "path", "pattern", "query", "url"] {
            if let Some(val) = obj.get(key).and_then(Value::as_str) {
                return truncate_chars(val, SUMMARY_MAX_CHARS);
            }
        }
    }
    let raw = serde_json::to_string(input).unwrap_or_default();
    truncate_chars(&raw, SUMMARY_MAX_CHARS)
}

fn extract_tool_result_text(content: Option<&Value>) -> Option<String> {
    match content? {
        Value::String(s) => Some(truncate_chars(s, SUMMARY_MAX_CHARS)),
        Value::Array(items) => {
            let parts: Vec<&str> = items
                .iter()
                .filter(|item| item.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(truncate_chars(&parts.join("\n"), SUMMARY_MAX_CHARS))
            }
        }
        other => serde_json::to_string(other)
            .ok()
            .map(|s| truncate_chars(&s, SUMMARY_MAX_CHARS)),
    }
}

fn latest_field_str(records: &[Value], active_indices: &[usize], field: &str) -> Option<String> {
    for &idx in active_indices.iter().rev() {
        if let Some(val) = records[idx]
            .get(field)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(val.to_string());
        }
    }
    for rec in records.iter().rev() {
        if let Some(val) = rec
            .get(field)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(val.to_string());
        }
    }
    None
}

fn derive_title(user_text: &str) -> String {
    let first_line = user_text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    truncate_chars(first_line, TITLE_MAX_CHARS)
}

fn rewrite_session_and_cwd(record: &mut Value, new_session_id: &str, target_cwd: &str) {
    if let Some(obj) = record.as_object_mut() {
        if obj.contains_key("sessionId") {
            obj.insert(
                "sessionId".to_string(),
                Value::String(new_session_id.to_string()),
            );
        }
        if obj.contains_key("cwd") && !target_cwd.is_empty() {
            obj.insert("cwd".to_string(), Value::String(target_cwd.to_string()));
        }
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

    use serde_json::{json, Value};
    use tempfile::tempdir;

    use super::*;
    use crate::adapters::{atomic_write, extract_headings, parse_complete_lines, AdapterError};
    use crate::models::{AssistantBlock, HarnessKind};

    fn write_jsonl(path: &Path, records: &[Value]) {
        let mut content = String::new();
        for rec in records {
            content.push_str(&serde_json::to_string(rec).unwrap());
            content.push('\n');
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

    fn user_text_record(
        uuid: &str,
        parent_uuid: Option<&str>,
        session_id: &str,
        cwd: &str,
        ts: &str,
        text: &str,
    ) -> Value {
        json!({
            "type": "user",
            "uuid": uuid,
            "parentUuid": parent_uuid,
            "sessionId": session_id,
            "cwd": cwd,
            "timestamp": ts,
            "isSidechain": false,
            "message": {
                "role": "user",
                "content": text
            }
        })
    }

    fn assistant_record(
        uuid: &str,
        parent_uuid: &str,
        session_id: &str,
        cwd: &str,
        ts: &str,
        content: Value,
        usage: Option<Value>,
    ) -> Value {
        let mut message = json!({
            "role": "assistant",
            "content": content
        });
        if let Some(u) = usage {
            message["usage"] = u;
        }
        json!({
            "type": "assistant",
            "uuid": uuid,
            "parentUuid": parent_uuid,
            "sessionId": session_id,
            "cwd": cwd,
            "timestamp": ts,
            "isSidechain": false,
            "message": message
        })
    }

    fn last_prompt_record(session_id: &str, leaf_uuid: &str, cwd: &str, prompt: &str) -> Value {
        json!({
            "type": "last-prompt",
            "sessionId": session_id,
            "leafUuid": leaf_uuid,
            "cwd": cwd,
            "lastPrompt": prompt
        })
    }

    fn three_turn_compacted_fixture(session_id: &str, cwd: &str) -> Vec<Value> {
        vec![
            user_text_record("u1", None, session_id, cwd, "2026-12-22T01:00:00Z", "Analyze auth"),
            assistant_record(
                "a1",
                "u1",
                session_id,
                cwd,
                "2026-12-22T01:00:05Z",
                json!([{ "type": "text", "text": "# Auth Overview\nInitial analysis." }]),
                Some(json!({
                    "input_tokens": 100,
                    "cache_creation_input_tokens": 200,
                    "cache_read_input_tokens": 300,
                    "output_tokens": 50
                })),
            ),
            json!({
                "type": "system",
                "subtype": "compact_boundary",
                "uuid": "cb1",
                "parentUuid": "a1",
                "sessionId": session_id,
                "cwd": cwd,
                "timestamp": "2026-12-22T01:01:00Z",
                "isSidechain": false
            }),
            user_text_record(
                "u2",
                Some("cb1"),
                session_id,
                cwd,
                "2026-12-22T01:02:00Z",
                "Draft middleware",
            ),
            assistant_record(
                "a2",
                "u2",
                session_id,
                cwd,
                "2026-12-22T01:02:10Z",
                json!([{ "type": "text", "text": "## Middleware\nUse bearer token." }]),
                Some(json!({
                    "input_tokens": 400,
                    "cache_creation_input_tokens": 100,
                    "cache_read_input_tokens": 500,
                    "output_tokens": 80
                })),
            ),
            user_text_record(
                "u3",
                Some("a2"),
                session_id,
                cwd,
                "2026-12-22T01:03:00Z",
                "Finalize plan",
            ),
            assistant_record(
                "a3",
                "u3",
                session_id,
                cwd,
                "2026-12-22T01:03:10Z",
                json!([{ "type": "text", "text": "## Final Plan\nShip it." }]),
                Some(json!({
                    "input_tokens": 600,
                    "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": 900,
                    "output_tokens": 120
                })),
            ),
            last_prompt_record(session_id, "a3", cwd, "Finalize plan"),
        ]
    }

    #[test]
    fn parses_multistep_tool_loop_and_resolves_active_rewind_leaf() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("sess-1.jsonl");
        let sid = "sess-1";
        let cwd = "/Users/dev/project";

        let records = vec![
            user_text_record(
                "u1",
                None,
                sid,
                cwd,
                "2026-12-22T01:00:00Z",
                "Inspect auth module",
            ),
            // Meta user record should NOT start a new turn.
            json!({
                "type": "user",
                "uuid": "u1-meta",
                "parentUuid": "u1",
                "sessionId": sid,
                "cwd": cwd,
                "timestamp": "2026-12-22T01:00:01Z",
                "isSidechain": false,
                "isMeta": true,
                "message": {
                    "role": "user",
                    "content": "system meta note"
                }
            }),
            assistant_record(
                "a1-step1",
                "u1-meta",
                sid,
                cwd,
                "2026-12-22T01:00:02Z",
                json!([
                    { "type": "thinking", "thinking": "Let me inspect the auth file first." },
                    { "type": "text", "text": "Checking the auth handler." },
                    { "type": "tool_use", "id": "tu-1", "name": "Read", "input": { "file_path": "src/auth.rs" } }
                ]),
                Some(json!({
                    "input_tokens": 500,
                    "cache_creation_input_tokens": 1000,
                    "cache_read_input_tokens": 200,
                    "output_tokens": 40
                })),
            ),
            // Tool result user record should NOT start a new turn.
            json!({
                "type": "user",
                "uuid": "u1-tr",
                "parentUuid": "a1-step1",
                "sessionId": sid,
                "cwd": cwd,
                "timestamp": "2026-12-22T01:00:03Z",
                "isSidechain": false,
                "message": {
                    "role": "user",
                    "content": [
                        {
                            "type": "tool_result",
                            "tool_use_id": "tu-1",
                            "content": "pub fn verify() -> bool { true }",
                            "is_error": false
                        }
                    ]
                }
            }),
            // Abandoned /rewind sibling leaf branching off u1-tr — NOT pointed to by last-prompt.
            assistant_record(
                "a1-abandoned",
                "u1-tr",
                sid,
                cwd,
                "2026-12-22T01:00:04Z",
                json!([{ "type": "text", "text": "# Abandoned\nWrong branch." }]),
                Some(json!({
                    "input_tokens": 9999,
                    "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": 0,
                    "output_tokens": 999
                })),
            ),
            // Active leaf pointed to by last-prompt.leafUuid.
            assistant_record(
                "a1-final",
                "u1-tr",
                sid,
                cwd,
                "2026-12-22T01:00:05Z",
                json!([{ "type": "text", "text": "# Findings\n## Summary\nAuth always returns true.\n### Next Steps\nAdd token checks." }]),
                Some(json!({
                    "input_tokens": 1200,
                    "cache_creation_input_tokens": 300,
                    "cache_read_input_tokens": 4500,
                    "output_tokens": 160
                })),
            ),
            last_prompt_record(sid, "a1-final", cwd, "Inspect auth module"),
        ];

        write_jsonl(&file, &records);

        let (summary, turns) = parse_claude_session(&file).unwrap();
        assert_eq!(summary.id, sid);
        assert_eq!(summary.harness, HarnessKind::Claude);
        assert_eq!(summary.cwd, cwd);
        assert_eq!(summary.turn_count, 1);
        assert_eq!(summary.last_context_tokens, Some(1200 + 300 + 4500));
        assert_eq!(summary.last_cache_read_tokens, Some(4500));

        assert_eq!(turns.len(), 1);
        let turn = &turns[0];
        assert_eq!(turn.id, "u1");
        assert_eq!(turn.native_anchor_id, "a1-final");
        assert_eq!(turn.user_text, "Inspect auth module");
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].id, "tu-1");
        assert_eq!(turn.tool_calls[0].name, "Read");
        assert_eq!(
            turn.tool_calls[0].output_summary.as_deref(),
            Some("pub fn verify() -> bool { true }")
        );
        assert!(!turn.tool_calls[0].is_error);
        assert!(!turn.assistant_markdown.contains("Abandoned"));
        assert!(turn.assistant_markdown.contains("Auth always returns true."));
        assert_eq!(
            turn.thinking.as_deref(),
            Some("Let me inspect the auth file first.")
        );

        let has_intermediate_prose = turn.assistant_blocks.iter().any(|b| match b {
            AssistantBlock::Text {
                text,
                is_intermediate,
            } => text == "Checking the auth handler." && *is_intermediate,
            _ => false,
        });
        assert!(
            has_intermediate_prose,
            "expected intermediate narrative prose in assistant_blocks: {:?}",
            turn.assistant_blocks
        );

        assert_eq!(turn.last_context_tokens, Some(1200 + 300 + 4500));
        assert_eq!(turn.last_cache_read_tokens, Some(4500));
        assert_eq!(turn.total_output_tokens, Some(40 + 160));
        assert_eq!(turn.headings, vec!["Findings", "Summary", "Next Steps"]);
    }

    #[test]
    fn parses_records_appended_after_last_prompt_checkpoint() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("live.jsonl");
        let sid = "sess-live";
        let cwd = "/Users/dev/project";

        let records = vec![
            user_text_record("u1", None, sid, cwd, "2026-12-24T04:00:00Z", "Fix the parser"),
            assistant_record(
                "a1-step1",
                "u1",
                sid,
                cwd,
                "2026-12-24T04:00:05Z",
                json!([
                    { "type": "thinking", "thinking": "Inspecting parser." },
                    { "type": "tool_use", "id": "tu-1", "name": "Edit", "input": { "file_path": "src/parser.rs" } }
                ]),
                Some(json!({
                    "input_tokens": 1000,
                    "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": 500,
                    "output_tokens": 30
                })),
            ),
            json!({
                "type": "user",
                "uuid": "u1-tr",
                "parentUuid": "a1-step1",
                "sessionId": sid,
                "cwd": cwd,
                "timestamp": "2026-12-24T04:00:06Z",
                "isSidechain": false,
                "message": {
                    "role": "user",
                    "content": [
                        {
                            "type": "tool_result",
                            "tool_use_id": "tu-1",
                            "content": "ok",
                            "is_error": false
                        }
                    ]
                }
            }),
            // Checkpoint written mid-turn, before the final response streamed in.
            last_prompt_record(sid, "u1-tr", cwd, "Fix the parser"),
            // Records appended after the checkpoint continue the same branch.
            assistant_record(
                "a1-final",
                "u1-tr",
                sid,
                cwd,
                "2026-12-24T04:00:10Z",
                json!([{ "type": "text", "text": "Parser fixed and verified." }]),
                Some(json!({
                    "input_tokens": 1200,
                    "cache_creation_input_tokens": 0,
                    "cache_read_input_tokens": 800,
                    "output_tokens": 60
                })),
            ),
        ];

        write_jsonl(&file, &records);
        let (summary, turns) = parse_claude_session(&file).unwrap();
        assert_eq!(summary.turn_count, 1);
        assert_eq!(turns.len(), 1);
        let turn = &turns[0];
        assert_eq!(turn.id, "u1");
        assert!(
            turn.assistant_markdown.contains("Parser fixed and verified."),
            "assistant text appended after last-prompt must be included: {:?}",
            turn.assistant_markdown
        );
        assert_eq!(turn.native_anchor_id, "a1-final");
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].id, "tu-1");
        assert_eq!(turn.total_output_tokens, Some(30 + 60));
        assert_eq!(turn.last_context_tokens, Some(1200 + 800));
    }

    #[test]
    fn keeps_last_prompt_leaf_when_abandoned_branch_appended_later() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("rewind.jsonl");
        let sid = "sess-rewind";
        let cwd = "/Users/dev/project";

        let records = vec![
            user_text_record("u1", None, sid, cwd, "2026-12-24T04:00:00Z", "Inspect"),
            assistant_record(
                "a1",
                "u1",
                sid,
                cwd,
                "2026-12-24T04:00:05Z",
                json!([{ "type": "text", "text": "Active answer." }]),
                None,
            ),
            last_prompt_record(sid, "a1", cwd, "Inspect"),
            // Abandoned sibling branch appended after the checkpoint.
            assistant_record(
                "a1-abandoned",
                "u1",
                sid,
                cwd,
                "2026-12-24T04:00:06Z",
                json!([{ "type": "text", "text": "Abandoned answer." }]),
                None,
            ),
        ];

        write_jsonl(&file, &records);
        let (_summary, turns) = parse_claude_session(&file).unwrap();
        assert_eq!(turns.len(), 1);
        let turn = &turns[0];
        assert!(turn.assistant_markdown.contains("Active answer."));
        assert!(!turn.assistant_markdown.contains("Abandoned answer."));
        assert_eq!(turn.native_anchor_id, "a1");
    }

    #[test]
    fn detects_compaction_boundary_and_blocks_pre_compaction_prune() {
        let dir = tempdir().unwrap();
        let projects_root = dir.path().join("projects");
        let source = dir.path().join("compacted.jsonl");
        write_jsonl(&source, &three_turn_compacted_fixture("sess-c", "/tmp/repo"));

        let (_summary, turns) = parse_claude_session(&source).unwrap();
        assert_eq!(turns.len(), 3);
        assert!(turns[0].is_before_compaction);
        assert!(!turns[1].is_before_compaction);
        assert!(!turns[2].is_before_compaction);

        let err = fork_claude_session(&source, &projects_root, "a3", &[turns[0].id.clone()], None)
            .expect_err("pruning pre-compaction turn must fail");
        assert!(
            matches!(err, AdapterError::PreCompactionPruneBlocked { .. }),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn fork_preserves_prefix_rewrites_session_id_and_worktree_cwd_atomically() {
        let dir = tempdir().unwrap();
        let projects_root = dir.path().join("projects");
        let source = dir.path().join("source.jsonl");
        write_jsonl(&source, &three_turn_compacted_fixture("sess-orig", "/tmp/repo"));
        let original_bytes = fs::read(&source).unwrap();

        let result = fork_claude_session(
            &source,
            &projects_root,
            "a2",
            &[],
            Some("/tmp/wt/repo"),
        )
        .unwrap();

        // Source file must remain completely untouched.
        assert_eq!(fs::read(&source).unwrap(), original_bytes);

        let expected_path = projects_root
            .join("-tmp-wt-repo")
            .join(format!("{}.jsonl", result.new_session_id));
        assert_eq!(result.new_file_path, expected_path);
        assert_eq!(result.target_cwd, "/tmp/wt/repo");
        assert!(expected_path.exists());
        assert_ne!(result.new_session_id, "sess-orig");

        // No stray temp files left behind.
        let dir_entries: Vec<_> = fs::read_dir(expected_path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(dir_entries.len(), 1);

        let forked_records = read_jsonl(&expected_path);
        assert!(
            forked_records
                .iter()
                .all(|r| r.get("uuid").and_then(Value::as_str) != Some("u3")
                    && r.get("uuid").and_then(Value::as_str) != Some("a3")),
            "Turn 3 must be absent from fork"
        );

        let last_prompt = forked_records
            .iter()
            .rev()
            .find(|r| r.get("type").and_then(Value::as_str) == Some("last-prompt"))
            .expect("fork must contain last-prompt");
        assert_eq!(last_prompt.get("leafUuid").and_then(Value::as_str), Some("a2"));

        for rec in &forked_records {
            if let Some(sid) = rec.get("sessionId").and_then(Value::as_str) {
                assert_eq!(sid, result.new_session_id);
            }
            if let Some(cwd) = rec.get("cwd").and_then(Value::as_str) {
                assert_eq!(cwd, "/tmp/wt/repo");
            }
        }
    }

    #[test]
    fn fork_prunes_post_compaction_middle_turn_and_relinks_parent_uuid() {
        let dir = tempdir().unwrap();
        let projects_root = dir.path().join("projects");
        let source = dir.path().join("source.jsonl");
        write_jsonl(&source, &three_turn_compacted_fixture("sess-p", "/tmp/repo"));

        let result =
            fork_claude_session(&source, &projects_root, "a3", &["u2".to_string()], None).unwrap();

        let forked_records = read_jsonl(&result.new_file_path);
        let by_uuid: std::collections::HashMap<&str, &Value> = forked_records
            .iter()
            .filter_map(|r| r.get("uuid").and_then(Value::as_str).map(|u| (u, r)))
            .collect();

        assert!(!by_uuid.contains_key("u2"));
        assert!(!by_uuid.contains_key("a2"));
        assert!(by_uuid.contains_key("u3"));

        // Walk parentUuid from u3 and verify it chains cleanly back to Turn 1's leaf ("a1").
        let mut cur = by_uuid["u3"].get("parentUuid").and_then(Value::as_str);
        let mut visited = Vec::new();
        while let Some(u) = cur {
            visited.push(u);
            if u == "a1" {
                break;
            }
            cur = by_uuid
                .get(u)
                .and_then(|r| r.get("parentUuid").and_then(Value::as_str));
        }
        assert_eq!(
            visited.last().copied(),
            Some("a1"),
            "expected u3 parentUuid chain to reach a1, got {visited:?}"
        );

        let (_summary, turns) = parse_claude_session(&result.new_file_path).unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].id, "u1");
        assert!(turns[0].is_before_compaction);
        assert_eq!(turns[1].id, "u3");
        assert!(!turns[1].is_before_compaction);
    }

    #[test]
    fn handles_partial_trailing_jsonl_line_gracefully() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("partial.jsonl");

        let complete_1 = serde_json::to_string(&user_text_record(
            "u1",
            None,
            "sess-partial",
            "/tmp/repo",
            "2026-12-22T01:00:00Z",
            "Hello",
        ))
        .unwrap();
        let complete_2 = serde_json::to_string(&assistant_record(
            "a1",
            "u1",
            "sess-partial",
            "/tmp/repo",
            "2026-12-22T01:00:05Z",
            json!([{ "type": "text", "text": "Hi there!" }]),
            None,
        ))
        .unwrap();
        let complete_part = format!("{complete_1}\n{complete_2}\n");
        let mut bytes = complete_part.as_bytes().to_vec();
        // Append mid-JSON partial write including split multi-byte UTF-8 sequence.
        bytes.extend_from_slice(b"{\"type\":\"user\",\"text\":\"\xF0\x9F");
        fs::write(&file, &bytes).unwrap();

        let (lines, consumed) = parse_complete_lines(&bytes);
        assert_eq!(lines.len(), 2);
        assert_eq!(consumed, complete_part.len());
        assert!(consumed < bytes.len());

        let (summary, turns) = parse_claude_session(&file).unwrap();
        assert_eq!(summary.id, "sess-partial");
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].assistant_markdown, "Hi there!");
    }

    #[test]
    fn extracts_h1_to_h3_headings_ignoring_code_fences_and_h4() {
        let md = "\
# Title
Regular text #not-a-heading
```md
# Inside Fence
## Also Inside Fence
```
## Section Two ##
### Sub Section
#### Ignored H4
~~~
### Inside Tilde Fence
~~~
";
        assert_eq!(
            extract_headings(md),
            vec!["Title", "Section Two", "Sub Section"]
        );
    }

    #[test]
    fn encode_cwd_replaces_slashes_with_hyphens() {
        assert_eq!(encode_cwd("/Users/dev/my/repo"), "-Users-dev-my-repo");
    }

    #[test]
    fn atomic_write_creates_target_without_leftover_temp_files() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("nested").join("out.jsonl");
        atomic_write(&target, b"{\"ok\":true}\n").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"{\"ok\":true}\n");
        let entries: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["out.jsonl"]);
    }

    #[test]
    fn prefers_custom_and_ai_title_and_extracts_inline_user_images() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("claude-titled.jsonl");
        let records = vec![
            json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": null,
                "sessionId": "sess-titled",
                "cwd": "/Users/dev/SportsClub",
                "timestamp": "2026-12-22T01:00:00Z",
                "message": {
                    "role": "user",
                    "content": [
                        { "type": "text", "text": "Read .agent-handoff/latest.md and continue" },
                        {
                            "type": "image",
                            "source": {
                                "type": "base64",
                                "media_type": "image/png",
                                "data": "iVBORw0KGgo="
                            }
                        }
                    ]
                }
            }),
            assistant_record(
                "a1",
                "u1",
                "sess-titled",
                "/Users/dev/SportsClub",
                "2026-12-22T01:00:05Z",
                json!([{ "type": "text", "text": "Done reading." }]),
                None,
            ),
            json!({
                "type": "ai-title",
                "aiTitle": "PR #138 handoff progress",
                "sessionId": "sess-titled"
            }),
        ];
        write_jsonl(&file, &records);

        let fast = parse_claude_summary_fast(&file).unwrap();
        assert_eq!(fast.title, "PR #138 handoff progress");

        let (summary, turns) = parse_claude_session(&file).unwrap();
        assert_eq!(summary.title, "PR #138 handoff progress");
        assert_eq!(
            turns[0].user_images,
            vec!["data:image/png;base64,iVBORw0KGgo="]
        );

        // custom-title takes precedence over ai-title
        let mut with_custom = records;
        with_custom.push(json!({
            "type": "custom-title",
            "customTitle": "My Renamed Session",
            "sessionId": "sess-titled"
        }));
        write_jsonl(&file, &with_custom);
        assert_eq!(
            parse_claude_summary_fast(&file).unwrap().title,
            "My Renamed Session"
        );
        assert_eq!(
            parse_claude_session(&file).unwrap().0.title,
            "My Renamed Session"
        );
    }

    #[test]
    fn folds_task_notifications_compact_summaries_and_cleans_slash_commands() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("claude-synthetic.jsonl");
        let records = vec![
            user_text_record(
                "u1",
                None,
                "sess-syn",
                "/Users/dev/repo",
                "2026-12-22T01:00:00Z",
                "Run background review tasks",
            ),
            assistant_record(
                "a1",
                "u1",
                "sess-syn",
                "/Users/dev/repo",
                "2026-12-22T01:00:02Z",
                json!([{ "type": "text", "text": "Dispatched background agent." }]),
                None,
            ),
            json!({
                "type": "user",
                "uuid": "tn1",
                "parentUuid": "a1",
                "sessionId": "sess-syn",
                "cwd": "/Users/dev/repo",
                "timestamp": "2026-12-22T01:01:00Z",
                "origin": { "kind": "task-notification", "producer": "session-task" },
                "message": {
                    "role": "user",
                    "content": "<task-notification>\n<task-id>a70faad</task-id>\n<status>failed</status>\n<summary>Agent \"Review R06-2 Task 9\" failed: HTTP 429</summary>\n</task-notification>"
                }
            }),
            assistant_record(
                "a2",
                "tn1",
                "sess-syn",
                "/Users/dev/repo",
                "2026-12-22T01:01:05Z",
                json!([{ "type": "text", "text": "The background reviewer hit rate limit." }]),
                None,
            ),
            json!({
                "type": "system",
                "subtype": "compact_boundary",
                "uuid": "cb1",
                "parentUuid": "a2",
                "sessionId": "sess-syn",
                "cwd": "/Users/dev/repo",
                "timestamp": "2026-12-22T01:02:00Z"
            }),
            json!({
                "type": "user",
                "uuid": "cs1",
                "parentUuid": "cb1",
                "sessionId": "sess-syn",
                "cwd": "/Users/dev/repo",
                "timestamp": "2026-12-22T01:02:01Z",
                "isCompactSummary": true,
                "message": {
                    "role": "user",
                    "content": "This session is being continued from a previous conversation..."
                }
            }),
            user_text_record(
                "u2",
                Some("cs1"),
                "sess-syn",
                "/Users/dev/repo",
                "2026-12-22T01:03:00Z",
                "<command-name>/statusline</command-name>\n<command-message>statusline</command-message>\n<command-args></command-args>",
            ),
            json!({
                "type": "user",
                "uuid": "lc1",
                "parentUuid": "u2",
                "sessionId": "sess-syn",
                "cwd": "/Users/dev/repo",
                "timestamp": "2026-12-22T01:03:01Z",
                "message": {
                    "role": "user",
                    "content": "<local-command-stdout>Statusline updated.</local-command-stdout>"
                }
            }),
            assistant_record(
                "a3",
                "lc1",
                "sess-syn",
                "/Users/dev/repo",
                "2026-12-22T01:03:02Z",
                json!([{ "type": "text", "text": "Done." }]),
                None,
            ),
        ];
        write_jsonl(&file, &records);

        let fast = parse_claude_summary_fast(&file).unwrap();
        assert_eq!(fast.turn_count, 2);
        assert_eq!(fast.title, "Run background review tasks");

        let (summary, turns) = parse_claude_session(&file).unwrap();
        assert_eq!(summary.turn_count, 2);
        assert_eq!(turns.len(), 2);

        // Turn 1 absorbed the task-notification as a collapsed step and kept the follow-up answer
        assert_eq!(turns[0].user_text, "Run background review tasks");
        assert!(turns[0].is_before_compaction);
        assert_eq!(turns[0].tool_calls.len(), 1);
        assert_eq!(turns[0].tool_calls[0].name, "task-notification");
        assert!(turns[0].tool_calls[0].is_error);
        assert!(turns[0].tool_calls[0].input_summary.contains("Review R06-2 Task 9"));
        assert_eq!(
            turns[0].assistant_markdown,
            "The background reviewer hit rate limit."
        );

        // Turn 2 is the cleaned slash command (with local-command-stdout folded as a step)
        assert_eq!(turns[1].user_text, "/statusline");
        assert!(!turns[1].is_before_compaction);
        assert_eq!(turns[1].tool_calls.len(), 1);
        assert_eq!(turns[1].tool_calls[0].name, "local-command");
        assert_eq!(turns[1].tool_calls[0].input_summary, "Statusline updated.");
    }
}
