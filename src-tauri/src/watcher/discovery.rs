use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::WatchRoots;
use crate::adapters::cursor;
use crate::models::HarnessKind;

const SESSION_ID_SCAN_LINES: usize = 32;


struct WatchedRoot {
    raw: PathBuf,
    canonical: Option<PathBuf>,
}

impl WatchedRoot {
    fn new(raw: PathBuf) -> Self {
        let canonical = fs::canonicalize(&raw).ok();
        Self { raw, canonical }
    }

    fn normalize_relative<'a>(&self, path: &'a Path) -> Option<(PathBuf, &'a Path)> {
        if self.raw.as_os_str().is_empty() {
            return None;
        }
        if let Ok(rel) = path.strip_prefix(&self.raw) {
            return Some((path.to_path_buf(), rel));
        }
        if let Some(canon) = &self.canonical {
            if let Ok(rel) = path.strip_prefix(canon) {
                return Some((self.raw.join(rel), rel));
            }
        }
        None
    }
}

pub(super) struct NormalizedRoots {
    claude_projects: WatchedRoot,
    codex_sessions: WatchedRoot,
    antigravity_brain: WatchedRoot,
    antigravity_cli_brain: WatchedRoot,
    cursor_projects: WatchedRoot,
    cursor_molten: Option<WatchedRoot>,
    pub(super) cursor_user_dir: PathBuf,
}

impl NormalizedRoots {
    pub(super) fn from_watch_roots(roots: &WatchRoots) -> Self {
        let cursor_molten =
            cursor::molten_dir_from_user_dir(&roots.cursor_user_dir).map(WatchedRoot::new);
        Self {
            claude_projects: WatchedRoot::new(roots.claude_projects.clone()),
            codex_sessions: WatchedRoot::new(roots.codex_sessions.clone()),
            antigravity_brain: WatchedRoot::new(roots.antigravity_brain.clone()),
            antigravity_cli_brain: WatchedRoot::new(roots.antigravity_cli_brain.clone()),
            cursor_projects: WatchedRoot::new(roots.cursor_projects.clone()),
            cursor_molten,
            cursor_user_dir: roots.cursor_user_dir.clone(),
        }
    }

    pub(super) fn is_molten_index_path(&self, path: &Path) -> bool {
        let Some(ref molten) = self.cursor_molten else {
            return false;
        };
        molten
            .normalize_relative(path)
            .and_then(|(_, rel)| rel.file_name().and_then(|s| s.to_str()))
            .is_some_and(|name| {
                name == "molten-search-index.sqlite"
                    || name == "molten-search-index.sqlite-wal"
                    || name == "sidebar-state.json"
            })
    }

    pub(super) fn classify(&self, path: &Path) -> Option<(HarnessKind, PathBuf)> {
        if let Some((normalized, rel)) = self.claude_projects.normalize_relative(path) {
            if is_valid_claude_rel(rel) {
                return Some((HarnessKind::Claude, normalized));
            }
        }
        if let Some((normalized, rel)) = self.codex_sessions.normalize_relative(path) {
            if is_valid_jsonl_rel(rel) {
                return Some((HarnessKind::Codex, normalized));
            }
        }
        if let Some((normalized, rel)) = self.antigravity_brain.normalize_relative(path) {
            if is_valid_antigravity_rel(rel) {
                return Some((HarnessKind::Antigravity, normalized));
            }
        }
        if let Some((normalized, rel)) = self.antigravity_cli_brain.normalize_relative(path) {
            if is_valid_antigravity_rel(rel) {
                return Some((HarnessKind::Antigravity, normalized));
            }
        }
        if let Some((normalized, rel)) = self.cursor_projects.normalize_relative(path) {
            if is_valid_cursor_rel(rel) {
                return Some((HarnessKind::Cursor, normalized));
            }
        }
        if let Some(ref molten) = self.cursor_molten {
            if let Some((normalized, rel)) = molten.normalize_relative(path) {
                if rel
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|name| {
                        name == "molten-search-index.sqlite"
                            || name == "molten-search-index.sqlite-wal"
                            || name == "sidebar-state.json"
                    })
                {
                    return Some((HarnessKind::Cursor, normalized));
                }
            }
        }
        None
    }
}

fn is_valid_jsonl_file_name(name: &str) -> bool {
    !name.starts_with('.') && !name.contains(".tmp.") && name.ends_with(".jsonl")
}

fn is_valid_jsonl_rel(rel: &Path) -> bool {
    let mut has_normal = false;
    for comp in rel.components() {
        let Component::Normal(part) = comp else {
            return false;
        };
        if part.to_string_lossy().starts_with('.') {
            return false;
        }
        has_normal = true;
    }
    has_normal
        && rel
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(is_valid_jsonl_file_name)
}

fn is_valid_claude_rel(rel: &Path) -> bool {
    if !is_valid_jsonl_rel(rel) {
        return false;
    }
    if rel
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|name| name.starts_with("agent-"))
    {
        return false;
    }
    !rel.components()
        .any(|c| matches!(c, Component::Normal(p) if p.to_str() == Some("subagents")))
}

fn is_valid_antigravity_rel(rel: &Path) -> bool {
    let parts: Vec<&str> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    parts.len() == 4
        && !parts[0].is_empty()
        && !parts[0].starts_with('.')
        && parts[1] == ".system_generated"
        && parts[2] == "logs"
        && parts[3] == "transcript.jsonl"
}

fn is_valid_cursor_rel(rel: &Path) -> bool {
    if !is_valid_jsonl_rel(rel) {
        return false;
    }
    let parts: Vec<&str> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    // Matches `<project>/agent-transcripts/<id>/<id>.jsonl` or `<project>/agent-transcripts/<id>.jsonl`
    // while excluding any `subagents` subdirectory.
    (parts.len() == 3 || parts.len() == 4)
        && parts[1] == "agent-transcripts"
        && !parts.contains(&"subagents")
}

pub(super) fn discover_cursor_transcripts(projects_root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(project_entries) = fs::read_dir(projects_root) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for proj in project_entries.flatten() {
        let Ok(ft) = proj.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let Some(proj_name) = proj.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if proj_name.starts_with('.') {
            continue;
        }
        let transcripts_dir = proj.path().join("agent-transcripts");
        let Ok(entries) = fs::read_dir(&transcripts_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(eft) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.') || name_str == "subagents" {
                continue;
            }
            let path = entry.path();
            if eft.is_dir() {
                let nested = path.join(format!("{name_str}.jsonl"));
                if nested.is_file() {
                    results.push((name_str.to_string(), nested));
                }
            } else if eft.is_file() && is_valid_jsonl_file_name(name_str) {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    results.push((stem.to_string(), path));
                }
            }
        }
    }
    results
}

pub(super) fn collect_jsonl_files(dir: &Path, skip_subagents: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            if skip_subagents && name_str == "subagents" {
                continue;
            }
            collect_jsonl_files(&path, skip_subagents, out);
        } else if file_type.is_file() && is_valid_jsonl_file_name(name_str) {
            if skip_subagents && name_str.starts_with("agent-") {
                continue;
            }
            out.push(path);
        }
    }
}

pub(super) fn discover_antigravity_transcripts(brain_root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(brain_root) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(conv_id) = name.to_str() else {
            continue;
        };
        if conv_id.is_empty() || conv_id.starts_with('.') {
            continue;
        }
        let transcript_path = entry
            .path()
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        if transcript_path.is_file() {
            results.push((conv_id.to_string(), transcript_path));
        }
    }
    results
}

pub(super) fn discover_antigravity_transcripts_for_roots(
    brain_roots: &[&Path],
) -> Vec<(String, PathBuf)> {
    let mut seen = HashSet::new();
    let mut results = Vec::new();
    for root in brain_roots {
        for (conv_id, path) in discover_antigravity_transcripts(root) {
            if seen.insert(conv_id.clone()) {
                results.push((conv_id, path));
            }
        }
    }
    results
}

pub(super) fn extract_antigravity_session_id(transcript_path: &Path) -> Option<String> {
    let logs = transcript_path.parent()?;
    let sys_gen = logs.parent()?;
    let conv_dir = sys_gen.parent()?;
    if logs.file_name().and_then(|s| s.to_str()) == Some("logs")
        && sys_gen.file_name().and_then(|s| s.to_str()) == Some(".system_generated")
    {
        return conv_dir
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    None
}

pub(super) fn extract_json_session_id(
    path: &Path,
    extract: impl Fn(&Value) -> Option<&str>,
) -> String {
    if let Ok(file) = File::open(path) {
        let reader = BufReader::new(file);
        for line in reader.lines().take(SESSION_ID_SCAN_LINES).flatten() {
            if let Ok(val) = serde_json::from_str::<Value>(&line) {
                if let Some(sid) = extract(&val).filter(|s| !s.is_empty()) {
                    return sid.to_string();
                }
            }
        }
    }
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

