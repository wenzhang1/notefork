use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde_json::{json, Value};
use uuid::Uuid;

use super::encode_cwd;
use super::parse::{
    build_uuid_index, extract_human_user_text, is_compact_boundary, is_sidechain, latest_field_str,
    parse_records, rec_type, rec_uuid, walk_active_chain,
};
use crate::adapters::{append_json_line, atomic_write, AdapterError, ForkedSessionResult, Result};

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
