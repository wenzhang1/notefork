pub use crate::adapters::handoff::HandoffPayload;
use crate::adapters::handoff::build_prose_handoff;
use crate::models::Turn;

mod meta;
mod parse;

#[cfg(test)]
mod tests;

pub(crate) const SUMMARY_MAX_CHARS: usize = 240;

pub use meta::{
    load_antigravity_metadata, load_antigravity_metadata_for_brains, AntigravityConversationMeta,
};
pub use parse::{parse_antigravity_session, parse_antigravity_summary_fast};
#[cfg(test)]
pub(crate) use parse::clean_antigravity_user_text_and_images;

pub fn build_antigravity_handoff(
    turns: &[Turn],
    selected_turn_ids: &[String],
    max_chars_warning: usize,
) -> HandoffPayload {
    build_prose_handoff(turns, selected_turn_ids, max_chars_warning)
}
