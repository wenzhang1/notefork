use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;
use uuid::Uuid;

use super::{AdapterError, Result};
use crate::models::{FileChangeKind, ModifiedFileSummary};

pub(crate) const MAX_SUMMARY_HEAD_BYTES: usize = 512 * 1024;
pub(crate) const MAX_SUMMARY_TAIL_BYTES: usize = 64 * 1024;
pub(crate) const DEFAULT_TITLE_MAX_CHARS: usize = 80;

/// Extract H1-H3 ATX Markdown headings, ignoring fenced code blocks.
pub fn extract_headings(markdown: &str) -> Vec<String> {
    let mut headings = Vec::new();
    let mut active_fence: Option<(u8, usize)> = None;

    for raw_line in markdown.lines() {
        let stripped = strip_up_to_three_leading_spaces(raw_line);

        if let Some((fence_char, open_len)) = active_fence {
            if is_closing_fence(stripped, fence_char, open_len) {
                active_fence = None;
            }
            continue;
        }

        if let Some(fence) = parse_opening_fence(stripped) {
            active_fence = Some(fence);
            continue;
        }

        if let Some(heading) = parse_atx_heading(stripped) {
            headings.push(heading);
        }
    }

    headings
}

fn strip_up_to_three_leading_spaces(line: &str) -> &str {
    let mut count = 0;
    for byte in line.bytes() {
        if byte == b' ' && count < 3 {
            count += 1;
        } else {
            break;
        }
    }
    &line[count..]
}

fn parse_opening_fence(line: &str) -> Option<(u8, usize)> {
    let first = *line.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let len = line.bytes().take_while(|&b| b == first).count();
    if len < 3 {
        return None;
    }
    // CommonMark forbids backticks in the info string of a backtick code fence.
    if first == b'`' && line[len..].contains('`') {
        return None;
    }
    Some((first, len))
}

fn is_closing_fence(line: &str, fence_char: u8, open_len: usize) -> bool {
    let len = line.bytes().take_while(|&b| b == fence_char).count();
    len >= open_len && line[len..].trim().is_empty()
}

fn parse_atx_heading(line: &str) -> Option<String> {
    let level = line.bytes().take_while(|&b| b == b'#').count();
    if !(1..=3).contains(&level) {
        return None;
    }
    let after_hashes = &line[level..];
    if !after_hashes.starts_with([' ', '\t']) {
        return None;
    }
    let trimmed = after_hashes.trim();
    // Strip optional closing sequence of `#`s preceded by whitespace (or all `#`s).
    let without_closing = {
        let stripped_end = trimmed.trim_end_matches('#');
        if stripped_end.is_empty() {
            ""
        } else if stripped_end.len() < trimmed.len()
            && stripped_end.ends_with([' ', '\t'])
        {
            stripped_end.trim_end()
        } else {
            trimmed
        }
    };
    if without_closing.is_empty() {
        None
    } else {
        Some(without_closing.to_string())
    }
}

/// Atomically write `bytes` to `path` via `<target>.tmp.<uuid>` -> flush/sync_all -> rename.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let file_name = path
        .file_name()
        .ok_or_else(|| AdapterError::InvalidPath(path.to_path_buf()))?
        .to_string_lossy();
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = parent {
        fs::create_dir_all(dir)?;
    }

    let tmp_name = format!("{file_name}.tmp.{}", Uuid::new_v4());
    let tmp_path = match parent {
        Some(dir) => dir.join(tmp_name),
        None => PathBuf::from(tmp_name),
    };

    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(AdapterError::Io(err));
    }
    Ok(())
}

/// Split `bytes` into complete `\n`-terminated lines (excluding blank lines and stripping
/// trailing `\r`), returning the slices and the consumed byte count immediately after the
/// last `\n`. Incomplete trailing bytes (including split UTF-8 or mid-JSON writes) are left
/// unconsumed.
pub fn parse_complete_lines(bytes: &[u8]) -> (Vec<&[u8]>, usize) {
    let Some(last_nl) = bytes.iter().rposition(|&b| b == b'\n') else {
        return (Vec::new(), 0);
    };
    let consumed = last_nl + 1;
    let lines = bytes[..last_nl]
        .split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.iter().all(|b| b.is_ascii_whitespace()))
        .collect();
    (lines, consumed)
}


pub(crate) fn file_mtime_rfc3339(path: &Path) -> Option<String> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let dt: DateTime<Utc> = modified.into();
    Some(dt.to_rfc3339_opts(SecondsFormat::Secs, true))
}

/// Reads a bounded head (up to 512 KB) and tail (up to 64 KB) window from `path` so
/// session-list indexing stays O(1) even on hundreds-of-MB JSONL rollouts.
/// Returns `(head_bytes, tail_bytes, is_windowed)`.
pub(crate) fn read_bounded_head_tail(path: &Path) -> Result<(Vec<u8>, Vec<u8>, bool)> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    if file_len <= MAX_SUMMARY_HEAD_BYTES as u64 {
        let mut head = Vec::with_capacity(file_len as usize);
        file.read_to_end(&mut head)?;
        return Ok((head, Vec::new(), false));
    }

    let mut head = vec![0u8; MAX_SUMMARY_HEAD_BYTES];
    let n = read_up_to(&mut file, &mut head)?;
    head.truncate(n);

    let tail_len = (MAX_SUMMARY_TAIL_BYTES as u64).min(file_len);
    let tail_start = file_len - tail_len;
    file.seek(SeekFrom::Start(tail_start))?;
    let mut tail = vec![0u8; tail_len as usize];
    let tn = read_up_to(&mut file, &mut tail)?;
    tail.truncate(tn);

    // Drop any partial first line in the tail window when seeking into the middle of the file.
    if tail_start > 0 {
        if let Some(first_nl) = tail.iter().position(|&b| b == b'\n') {
            tail = tail[first_nl + 1..].to_vec();
        } else {
            tail.clear();
        }
    }

    Ok((head, tail, true))
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match file.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let truncated: String = text.chars().take(max_chars).collect();
    format!("{truncated}...")
}

/// Counts line additions and removals between two snippets by trimming identical
/// leading and trailing context lines (keeps small edits accurate like git diff).
pub(crate) fn count_line_diff(old_text: &str, new_text: &str) -> (usize, usize) {
    let old_lines: Vec<&str> = if old_text.is_empty() {
        Vec::new()
    } else {
        old_text.lines().collect()
    };
    let new_lines: Vec<&str> = if new_text.is_empty() {
        Vec::new()
    } else {
        new_text.lines().collect()
    };

    let mut prefix = 0usize;
    let min_len = old_lines.len().min(new_lines.len());
    while prefix < min_len && old_lines[prefix] == new_lines[prefix] {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while prefix + suffix < min_len
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let removed = old_lines.len().saturating_sub(prefix + suffix);
    let added = new_lines.len().saturating_sub(prefix + suffix);
    (added, removed)
}

#[derive(Debug, Default, Clone)]
pub(crate) struct FileChangeTracker {
    entries: Vec<ModifiedFileSummary>,
    index_by_path: HashMap<String, usize>,
}

const MAX_DIFF_PREVIEW_CHARS: usize = 32_000;

fn append_diff_preview(slot: &mut Option<String>, chunk: Option<String>) {
    let Some(chunk) = chunk else {
        return;
    };
    let trimmed = chunk.trim_end_matches('\n');
    if trimmed.is_empty() {
        return;
    }
    match slot {
        Some(existing) => {
            if existing.len() >= MAX_DIFF_PREVIEW_CHARS {
                return;
            }
            existing.push('\n');
            let remaining = MAX_DIFF_PREVIEW_CHARS.saturating_sub(existing.len());
            if trimmed.len() <= remaining {
                existing.push_str(trimmed);
            } else {
                existing.push_str(&truncate_utf8_prefix(trimmed, remaining));
                existing.push_str("\n... (diff truncated)");
            }
        }
        None => {
            if trimmed.len() <= MAX_DIFF_PREVIEW_CHARS {
                *slot = Some(trimmed.to_string());
            } else {
                let mut s = truncate_utf8_prefix(trimmed, MAX_DIFF_PREVIEW_CHARS).to_string();
                s.push_str("\n... (diff truncated)");
                *slot = Some(s);
            }
        }
    }
}

fn truncate_utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn build_edit_diff_hunk(old_s: &str, new_s: &str) -> Option<String> {
    if old_s == new_s {
        return None;
    }
    let old_lines: Vec<&str> = if old_s.is_empty() {
        Vec::new()
    } else {
        old_s.lines().collect()
    };
    let new_lines: Vec<&str> = if new_s.is_empty() {
        Vec::new()
    } else {
        new_s.lines().collect()
    };

    let mut prefix = 0usize;
    let min_len = old_lines.len().min(new_lines.len());
    while prefix < min_len && old_lines[prefix] == new_lines[prefix] {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while prefix + suffix < min_len
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_mid = &old_lines[prefix..old_lines.len() - suffix];
    let new_mid = &new_lines[prefix..new_lines.len() - suffix];
    if old_mid.is_empty() && new_mid.is_empty() {
        return None;
    }

    let ctx_before = prefix.min(3);
    let ctx_after = suffix.min(3);
    let old_count = ctx_before + old_mid.len() + ctx_after;
    let new_count = ctx_before + new_mid.len() + ctx_after;

    let mut out = String::new();
    out.push_str(&format!("@@ -{old_count} +{new_count} @@\n"));
    for line in &old_lines[prefix - ctx_before..prefix] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    for line in old_mid {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in new_mid {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    let suffix_start = old_lines.len() - suffix;
    for line in &old_lines[suffix_start..suffix_start + ctx_after] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    Some(out)
}

fn build_added_file_diff(content: &str, kind: FileChangeKind) -> Option<String> {
    if content.is_empty() {
        return None;
    }
    let lines: Vec<&str> = content.lines().collect();
    let header = if kind == FileChangeKind::Created {
        format!("@@ -0,0 +1,{} @@ (new file)\n", lines.len())
    } else {
        format!("@@ +{} lines @@ (written)\n", lines.len())
    };
    let mut out = String::with_capacity(header.len() + content.len().min(MAX_DIFF_PREVIEW_CHARS));
    out.push_str(&header);
    for line in lines {
        if out.len() >= MAX_DIFF_PREVIEW_CHARS {
            out.push_str("... (diff truncated)\n");
            break;
        }
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    Some(out)
}

impl FileChangeTracker {
    pub fn record_entry(
        &mut self,
        raw_path: &str,
        cwd: &str,
        added: usize,
        removed: usize,
        kind: FileChangeKind,
        diff_chunk: Option<String>,
    ) {
        let unwrapped = unwrap_json_string(raw_path);
        let trimmed = unwrapped
            .trim()
            .trim_matches('"')
            .trim_start_matches("file://");
        if trimmed.is_empty() {
            return;
        }
        let resolved = if Path::new(trimmed).is_absolute() || cwd.trim().is_empty() {
            trimmed.to_string()
        } else {
            Path::new(cwd)
                .join(trimmed)
                .to_string_lossy()
                .into_owned()
        };
        let display = make_display_path(&resolved, cwd);

        if let Some(&idx) = self.index_by_path.get(&resolved) {
            let entry = &mut self.entries[idx];
            entry.added_lines += added;
            entry.removed_lines += removed;
            if kind == FileChangeKind::Deleted {
                entry.kind = FileChangeKind::Deleted;
            }
            append_diff_preview(&mut entry.diff_preview, diff_chunk);
            return;
        }

        let idx = self.entries.len();
        self.index_by_path.insert(resolved.clone(), idx);
        let mut diff_preview = None;
        append_diff_preview(&mut diff_preview, diff_chunk);
        self.entries.push(ModifiedFileSummary {
            path: resolved,
            display_path: display,
            added_lines: added,
            removed_lines: removed,
            kind,
            diff_preview,
        });
    }

    pub fn record_tool_call(&mut self, tool_name: &str, raw_args: Option<&Value>, cwd: &str) {
        let Some(args_val) = raw_args else {
            return;
        };
        let parsed_owned: Value;
        let args = if let Some(s) = args_val.as_str() {
            if let Ok(v) = serde_json::from_str::<Value>(s) {
                parsed_owned = v;
                &parsed_owned
            } else {
                // Codex `apply_patch` passes raw patch text directly as a string input
                if tool_name.eq_ignore_ascii_case("apply_patch")
                    || s.contains("*** Begin Patch")
                {
                    self.record_apply_patch(s, cwd);
                }
                return;
            }
        } else {
            args_val
        };

        let name_lc = tool_name.trim().to_ascii_lowercase();
        let short_name = name_lc.rsplit(':').next().unwrap_or(&name_lc);

        match short_name {
            "apply_patch" => {
                if let Some(patch) = first_string_value(args, &["patch", "input", "content"]) {
                    self.record_apply_patch(&patch, cwd);
                }
            }
            "edit" | "edit_file" | "editfile" | "strreplace" | "str_replace"
            | "replace_file_content" | "file_edit" => {
                let Some(path) = first_string_value(
                    args,
                    &["Path", "path", "file_path", "TargetFile", "target_file"],
                ) else {
                    return;
                };

                if let Some(edits) = first_array_value(args, &["Edits", "edits"]) {
                    let mut total_add = 0usize;
                    let mut total_rem = 0usize;
                    let mut combined_diff: Option<String> = None;
                    for edit in &edits {
                        let old_s = first_string_value(
                            edit,
                            &["Target", "old_string", "old_str", "TargetContent"],
                        )
                        .unwrap_or_default();
                        let new_s = first_string_value(
                            edit,
                            &["Replacement", "new_string", "new_str", "ReplacementContent"],
                        )
                        .unwrap_or_default();
                        let (a, r) = count_line_diff(&old_s, &new_s);
                        total_add += a;
                        total_rem += r;
                        append_diff_preview(&mut combined_diff, build_edit_diff_hunk(&old_s, &new_s));
                    }
                    self.record_entry(
                        &path,
                        cwd,
                        total_add,
                        total_rem,
                        FileChangeKind::Modified,
                        combined_diff,
                    );
                } else {
                    let old_s = first_string_value(
                        args,
                        &["Target", "old_string", "old_str", "TargetContent"],
                    )
                    .unwrap_or_default();
                    let new_s = first_string_value(
                        args,
                        &["Replacement", "new_string", "new_str", "ReplacementContent"],
                    )
                    .unwrap_or_default();
                    let (a, r) = count_line_diff(&old_s, &new_s);
                    let diff = build_edit_diff_hunk(&old_s, &new_s);
                    self.record_entry(&path, cwd, a, r, FileChangeKind::Modified, diff);
                }
            }
            "multiedit" | "multi_edit" | "multi_replace_file_content" => {
                let Some(path) = first_string_value(
                    args,
                    &["file_path", "Path", "path", "TargetFile", "target_file"],
                ) else {
                    return;
                };
                let chunks = first_array_value(args, &["edits", "Edits", "ReplacementChunks"]);
                let mut total_add = 0usize;
                let mut total_rem = 0usize;
                let mut combined_diff: Option<String> = None;
                if let Some(items) = chunks {
                    for item in &items {
                        let old_s = first_string_value(
                            item,
                            &["old_string", "old_str", "Target", "TargetContent"],
                        )
                        .unwrap_or_default();
                        let new_s = first_string_value(
                            item,
                            &["new_string", "new_str", "Replacement", "ReplacementContent"],
                        )
                        .unwrap_or_default();
                        let (a, r) = count_line_diff(&old_s, &new_s);
                        total_add += a;
                        total_rem += r;
                        append_diff_preview(&mut combined_diff, build_edit_diff_hunk(&old_s, &new_s));
                    }
                }
                self.record_entry(
                    &path,
                    cwd,
                    total_add,
                    total_rem,
                    FileChangeKind::Modified,
                    combined_diff,
                );
            }
            "write" | "write_file" | "writefile" | "write_to_file" | "create_file" => {
                let Some(path) = first_string_value(
                    args,
                    &["Path", "path", "file_path", "TargetFile", "target_file"],
                ) else {
                    return;
                };
                let content = first_string_value(
                    args,
                    &["Content", "content", "contents", "CodeContent"],
                )
                .unwrap_or_default();
                let added = if content.is_empty() {
                    0
                } else {
                    content.lines().count()
                };
                let overwrite = first_bool_value(args, &["Overwrite", "overwrite"]).unwrap_or(false);
                let append = first_bool_value(args, &["Append", "append"]).unwrap_or(false);
                let kind = if overwrite || append {
                    FileChangeKind::Modified
                } else {
                    FileChangeKind::Created
                };
                let diff = build_added_file_diff(&content, kind);
                self.record_entry(&path, cwd, added, 0, kind, diff);
            }
            "notebookedit" | "notebook_edit" => {
                if let Some(path) = first_string_value(args, &["notebook_path", "path"]) {
                    let new_s = first_string_value(args, &["new_source"]).unwrap_or_default();
                    let added = if new_s.is_empty() { 0 } else { new_s.lines().count() };
                    let diff = build_added_file_diff(&new_s, FileChangeKind::Modified);
                    self.record_entry(&path, cwd, added, 0, FileChangeKind::Modified, diff);
                }
            }
            "delete" | "delete_file" | "deletefile" | "remove_file" => {
                if let Some(path) = first_string_value(args, &["path", "file_path", "Path"]) {
                    self.record_entry(
                        &path,
                        cwd,
                        0,
                        0,
                        FileChangeKind::Deleted,
                        Some("@@ Deleted file @@".to_string()),
                    );
                }
            }
            _ => {}
        }
    }

    pub fn record_apply_patch(&mut self, patch_text: &str, cwd: &str) {
        let mut current_file: Option<(String, FileChangeKind, usize, usize, String)> = None;
        let flush = |tracker: &mut Self,
                     state: &mut Option<(String, FileChangeKind, usize, usize, String)>| {
            if let Some((path, kind, added, removed, diff_buf)) = state.take() {
                let diff_opt = if diff_buf.trim().is_empty() {
                    if kind == FileChangeKind::Deleted {
                        Some("@@ Deleted file @@".to_string())
                    } else {
                        None
                    }
                } else {
                    Some(diff_buf)
                };
                tracker.record_entry(&path, cwd, added, removed, kind, diff_opt);
            }
        };

        for line in patch_text.lines() {
            if let Some(p) = line.strip_prefix("*** Add File: ") {
                flush(self, &mut current_file);
                current_file = Some((
                    p.trim().to_string(),
                    FileChangeKind::Created,
                    0,
                    0,
                    String::new(),
                ));
            } else if let Some(p) = line.strip_prefix("*** Update File: ") {
                flush(self, &mut current_file);
                current_file = Some((
                    p.trim().to_string(),
                    FileChangeKind::Modified,
                    0,
                    0,
                    String::new(),
                ));
            } else if let Some(p) = line.strip_prefix("*** Delete File: ") {
                flush(self, &mut current_file);
                current_file = Some((
                    p.trim().to_string(),
                    FileChangeKind::Deleted,
                    0,
                    0,
                    String::new(),
                ));
            } else if let Some(p) = line.strip_prefix("*** Move to: ") {
                if let Some((ref mut path, _, _, _, _)) = current_file {
                    *path = p.trim().to_string();
                }
            } else if line.starts_with("*** End Patch") || line.starts_with("*** End of File") {
                continue;
            } else if let Some((_, _, ref mut added, ref mut removed, ref mut diff_buf)) =
                current_file
            {
                if line.starts_with('+') && !line.starts_with("+++") {
                    *added += 1;
                } else if line.starts_with('-') && !line.starts_with("---") {
                    *removed += 1;
                }
                if diff_buf.len() < MAX_DIFF_PREVIEW_CHARS {
                    diff_buf.push_str(line);
                    diff_buf.push('\n');
                }
            }
        }
        flush(self, &mut current_file);
    }

    pub fn into_vec(self) -> Vec<ModifiedFileSummary> {
        self.entries
    }
}

/// Antigravity transcripts serialize individual tool-arg values as JSON-encoded strings
/// (e.g. `Path: "\"/Users/.../models.rs\""`, `Edits: "[{\"Target\":\"...\",\"Replacement\":\"...\"}]"`).
fn unwrap_json_string(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        if let Ok(decoded) = serde_json::from_str::<String>(trimmed) {
            return decoded;
        }
    }
    raw.to_string()
}

fn first_string_value(obj: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(s) = obj.get(*key).and_then(Value::as_str) {
            return Some(unwrap_json_string(s));
        }
    }
    None
}

fn first_array_value(obj: &Value, keys: &[&str]) -> Option<Vec<Value>> {
    for key in keys {
        let Some(val) = obj.get(*key) else {
            continue;
        };
        if let Some(arr) = val.as_array() {
            return Some(arr.clone());
        }
        if let Some(s) = val.as_str() {
            let trimmed = s.trim();
            if trimmed.starts_with('[') {
                if let Ok(arr) = serde_json::from_str::<Vec<Value>>(trimmed) {
                    return Some(arr);
                }
            }
        }
    }
    None
}

fn first_bool_value(obj: &Value, keys: &[&str]) -> Option<bool> {
    for key in keys {
        let Some(val) = obj.get(*key) else {
            continue;
        };
        if let Some(b) = val.as_bool() {
            return Some(b);
        }
        if let Some(s) = val.as_str() {
            match s.trim() {
                "true" => return Some(true),
                "false" => return Some(false),
                _ => {}
            }
        }
    }
    None
}

pub(crate) fn make_display_path(full_path: &str, cwd: &str) -> String {
    let clean_cwd = cwd.trim().trim_end_matches('/');
    if !clean_cwd.is_empty() {
        let prefix = format!("{clean_cwd}/");
        if let Some(rel) = full_path.strip_prefix(&prefix) {
            if !rel.is_empty() {
                return rel.to_string();
            }
        }
    }
    full_path.to_string()
}


pub(crate) fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

pub(crate) fn decode_file_uri(uri: &str) -> Option<String> {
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

pub(crate) fn strip_xml_block(input: &str, open_tag: &str, close_tag: &str) -> String {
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

pub(crate) fn extract_xml_tag_body<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)?;
    let inner = text[start..start + end].trim();
    (!inner.is_empty()).then_some(inner)
}

pub(crate) fn derive_title(user_text: &str) -> String {
    derive_title_with_limit(user_text, DEFAULT_TITLE_MAX_CHARS)
}

pub(crate) fn derive_title_with_limit(user_text: &str, max_chars: usize) -> String {
    let first_line = user_text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    truncate_chars(first_line, max_chars)
}

pub(crate) fn append_json_line(out: &mut String, value: &Value) -> Result<()> {
    out.push_str(&serde_json::to_string(value)?);
    out.push('\n');
    Ok(())
}


#[cfg(test)]
mod file_change_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tracks_claude_antigravity_and_codex_apply_patch_changes() {
        let mut tracker = FileChangeTracker::default();
        // Claude Edit
        tracker.record_tool_call(
            "Edit",
            Some(&json!({
                "file_path": "/repo/src/app.ts",
                "old_string": "const a = 1;\nconst b = 2;\nconst c = 3;",
                "new_string": "const a = 1;\nconst b = 20;\nconst d = 4;\nconst c = 3;"
            })),
            "/repo",
        );
        // Antigravity edit_file with double-JSON-encoded Path and Edits string
        tracker.record_tool_call(
            "edit_file",
            Some(&json!({
                "Path": "\"/repo/src/app.ts\"",
                "Edits": "[{\"Target\":\"old\",\"Replacement\":\"new1\\nnew2\"}]"
            })),
            "/repo",
        );
        // Codex apply_patch raw string
        let patch = "*** Begin Patch\n*** Update File: src/lib.rs\n@@ -1,2 +1,3 @@\n fn a() {}\n-let x = 1;\n+let x = 2;\n+let y = 3;\n*** Add File: docs/plan.md\n+# Plan\n+Details\n*** End Patch";
        tracker.record_tool_call("apply_patch", Some(&Value::String(patch.to_string())), "/repo");

        let files = tracker.into_vec();
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].path, "/repo/src/app.ts");
        assert_eq!(files[0].display_path, "src/app.ts");
        assert_eq!(files[0].added_lines, 4); // 2 from Edit + 2 from edit_file
        assert_eq!(files[0].removed_lines, 2); // 1 from Edit + 1 from edit_file
        let app_diff = files[0]
            .diff_preview
            .as_deref()
            .expect("edit diff_preview should be captured");
        assert!(app_diff.contains("-const b = 2;"));
        assert!(app_diff.contains("+const b = 20;"));
        assert!(app_diff.contains("-old"));
        assert!(app_diff.contains("+new1"));
        assert_eq!(files[1].display_path, "src/lib.rs");
        assert_eq!(files[1].added_lines, 2);
        assert_eq!(files[1].removed_lines, 1);
        let lib_diff = files[1]
            .diff_preview
            .as_deref()
            .expect("apply_patch diff_preview should be captured");
        assert!(lib_diff.contains("-let x = 1;"));
        assert!(lib_diff.contains("+let x = 2;"));
        assert_eq!(files[2].display_path, "docs/plan.md");
        assert_eq!(files[2].kind, FileChangeKind::Created);
        assert_eq!(files[2].added_lines, 2);
        assert!(files[2]
            .diff_preview
            .as_deref()
            .is_some_and(|d| d.contains("+# Plan")));
    }
}


#[cfg(test)]
mod common_helper_tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn decode_file_uri_handles_scheme_spaces_and_empty_inputs() {
        assert_eq!(decode_file_uri("   "), None);
        assert_eq!(decode_file_uri("file://"), None);
        assert_eq!(
            decode_file_uri("file:///Users/dev/My%20Repo/app"),
            Some("/Users/dev/My Repo/app".to_string())
        );
        assert_eq!(
            decode_file_uri("/plain/path%20here"),
            Some("/plain/path here".to_string())
        );
    }

    #[test]
    fn strip_xml_block_removes_multiple_blocks_and_unclosed_tail() {
        let input = "hello <meta>a</meta> world <meta>b</meta>!<meta>unclosed";
        assert_eq!(strip_xml_block(input, "<meta>", "</meta>"), "hello  world !");
    }

    #[test]
    fn derive_title_picks_first_non_empty_line_and_truncates() {
        assert_eq!(derive_title("\n  \n  First line  \nSecond line"), "First line");
        assert_eq!(derive_title_with_limit("abcdef", 4), "abcd...");
        assert_eq!(derive_title("   \n\t  "), "");
    }

    #[test]
    fn file_stamp_and_append_json_line_work_as_expected() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("sample.jsonl");
        let mut out = String::new();
        append_json_line(&mut out, &json!({"k": 1})).unwrap();
        assert_eq!(out, "{\"k\":1}\n");
        std::fs::write(&file, &out).unwrap();
        let (len, mtime) = file_stamp(&file).unwrap();
        assert_eq!(len, out.len() as u64);
        assert!(mtime.is_some());
    }
}
