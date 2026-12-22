use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use thiserror::Error;
use uuid::Uuid;

pub mod antigravity;
pub mod claude;
pub mod codex;

#[derive(Debug, Error)]
pub enum AdapterError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid path: {0}")]
    InvalidPath(PathBuf),
    #[error("target anchor uuid not found: {anchor_id}")]
    AnchorNotFound { anchor_id: String },
    #[error("cannot prune pre-compaction turn: {turn_id}")]
    PreCompactionPruneBlocked { turn_id: String },
    #[error("invalid fork request: {0}")]
    InvalidForkRequest(String),
}

pub type Result<T> = std::result::Result<T, AdapterError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkedSessionResult {
    pub new_session_id: String,
    pub new_file_path: PathBuf,
    pub target_cwd: String,
}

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

pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let truncated: String = text.chars().take(max_chars).collect();
    format!("{truncated}...")
}
