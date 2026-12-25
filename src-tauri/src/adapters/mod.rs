use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::models::{HarnessKind, SessionSummary};

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod common;
pub mod cursor;
pub mod handoff;

pub use common::{atomic_write, extract_headings, parse_complete_lines};
pub use handoff::{build_prose_handoff, HandoffPayload};
pub(crate) use common::{
    append_json_line, decode_file_uri, derive_title, file_mtime_rfc3339, file_stamp,
    make_display_path, read_bounded_head_tail, extract_xml_tag_body, strip_xml_block, truncate_chars, FileChangeTracker,
    DEFAULT_TITLE_MAX_CHARS,
};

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

pub fn parse_summary_fast(harness: HarnessKind, path: &Path) -> Result<SessionSummary> {
    match harness {
        HarnessKind::Claude => claude::parse_claude_summary_fast(path),
        HarnessKind::Codex => codex::parse_codex_summary_fast(path),
        HarnessKind::Antigravity => antigravity::parse_antigravity_summary_fast(path),
        HarnessKind::Cursor => cursor::parse_cursor_summary_fast(path),
    }
}
