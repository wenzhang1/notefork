use crate::adapters::DEFAULT_TITLE_MAX_CHARS;
use crate::models::{SessionSummary, Turn};

mod dom;
mod fork;
mod meta;
mod stream;

#[cfg(test)]
mod tests;

pub(crate) const SUMMARY_MAX_CHARS: usize = 240;
pub(crate) const TITLE_MAX_CHARS: usize = DEFAULT_TITLE_MAX_CHARS;

pub use dom::parse_codex_session;
pub use fork::fork_codex_session;
pub use meta::{
    extract_codex_uuid_from_path, load_codex_metadata_titles, load_codex_subagent_ids,
};
pub use stream::{
    parse_codex_indexed, parse_codex_indexed_incremental, parse_codex_summary_fast,
    parse_codex_turn_steps,
};
pub(crate) use stream::CodexStreamCursor;

/// Codex files at or above 1 MiB defer parsing of heavy `reasoning` (encrypted blobs),
/// `custom_tool_call`, and `custom_tool_call_output` payloads until a turn's steps are expanded.
pub const LAZY_STEPS_THRESHOLD_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct CodexIndexedSession {
    pub summary: SessionSummary,
    pub turns: Vec<Turn>,
    /// Per-turn `(byte_start, byte_end)` offsets in the JSONL file (parallel with `turns`).
    pub turn_byte_ranges: Vec<(u64, u64)>,
    /// Byte offset immediately after the last complete `\n`-terminated line parsed.
    pub parsed_offset: u64,
    /// Whether heavy steps were deferred for lazy per-turn seek loading.
    pub steps_lazy: bool,
    pub(crate) cursor: CodexStreamCursor,
}

