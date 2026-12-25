use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::models::Turn;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HandoffPayload {
    pub markdown: String,
    pub char_count: usize,
    pub exceeds_budget: bool,
    pub included_turns: usize,
}

/// Builds a deterministic prose-only Markdown handoff from the selected turns.
/// Shared by GUI chat hosts (Antigravity and Cursor) that branch via context handoff.
pub fn build_prose_handoff(
    turns: &[Turn],
    selected_turn_ids: &[String],
    max_chars_warning: usize,
) -> HandoffPayload {
    let selected: HashSet<&str> = selected_turn_ids.iter().map(String::as_str).collect();
    let included: Vec<&Turn> = turns
        .iter()
        .filter(|t| selected.contains(t.id.as_str()))
        .collect();

    if included.is_empty() {
        return HandoffPayload {
            markdown: String::new(),
            char_count: 0,
            exceeds_budget: false,
            included_turns: 0,
        };
    }

    let mut sections = Vec::with_capacity(included.len() + 1);
    sections.push("# Context Handoff\n\nContinuing from the selected turns below:".to_string());

    for turn in &included {
        let mut section = format!("## Turn #{}\n\n### User\n{}", turn.index, turn.user_text);
        if !turn.assistant_markdown.trim().is_empty() {
            section.push_str("\n\n### Assistant\n");
            section.push_str(&turn.assistant_markdown);
        }
        sections.push(section);
    }

    let markdown = sections.join("\n\n");
    let char_count = markdown.chars().count();
    let exceeds_budget = char_count > max_chars_warning;

    HandoffPayload {
        markdown,
        char_count,
        exceeds_budget,
        included_turns: included.len(),
    }
}
