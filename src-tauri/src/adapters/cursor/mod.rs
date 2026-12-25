use crate::adapters::handoff::{build_prose_handoff, HandoffPayload};
use crate::models::Turn;

mod meta;
mod molten;
mod parse;

#[cfg(test)]
mod tests;

pub(crate) const SUMMARY_MAX_CHARS: usize = 240;

pub use meta::{
    detect_active_cursor_composer, load_cursor_context_tokens, load_cursor_metadata,
    CursorComposerMeta,
};
pub use molten::{
    decode_molten_path, discover_molten_sessions, encode_molten_path, load_molten_archived_ids,
    molten_dir_from_user_dir,
};
pub use parse::{parse_cursor_session, parse_cursor_summary_fast};

pub fn build_cursor_handoff(
    turns: &[Turn],
    selected_turn_ids: &[String],
    max_chars_warning: usize,
) -> HandoffPayload {
    build_prose_handoff(turns, selected_turn_ids, max_chars_warning)
}
