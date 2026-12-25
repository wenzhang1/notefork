use std::collections::HashSet;
use std::fs;
use std::path::Path;

use chrono::Utc;
use serde_json::Value;
use uuid::Uuid;

use super::dom::{
    analyze_records, latest_cwd, parse_records, rec_type, resolve_anchor_index,
};
use crate::adapters::{append_json_line, atomic_write, AdapterError, ForkedSessionResult, Result};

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

