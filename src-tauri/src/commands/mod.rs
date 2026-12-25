use std::str::FromStr;

use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::Shortcut;

pub mod annotations;
pub mod branching;
pub mod dispatch;
pub mod files;
pub mod sessions;
pub mod system;

#[cfg(test)]
mod tests;

pub use crate::state::*;

pub const DEFAULT_HANDOFF_CHAR_BUDGET: usize = 12_000;
pub const RECENT_COMMITS_LIMIT: usize = 20;

pub(crate) fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

pub(crate) fn normalize_shortcut(hotkey: &str) -> Result<Shortcut, String> {
    let trimmed = hotkey.trim();
    if trimmed.is_empty() {
        return Err("Hotkey cannot be empty.".to_string());
    }
    let mut parts = Vec::new();
    for raw in trimmed.split('+') {
        let token = raw.trim();
        if token.is_empty() {
            return Err(format!("Invalid hotkey format: {hotkey}"));
        }
        let mapped = match token.to_ascii_lowercase().as_str() {
            "option" | "opt" | "alt" | "⌥" => "Alt",
            "command" | "cmd" | "super" | "meta" | "⌘" => "Super",
            "control" | "ctrl" | "⌃" => "Control",
            "shift" | "⇧" => "Shift",
            "spacebar" | "space" => "Space",
            _ => token,
        };
        parts.push(mapped);
    }
    let normalized = parts.join("+");
    Shortcut::from_str(&normalized)
        .map_err(|err| format!("Invalid hotkey '{hotkey}' (normalized '{normalized}'): {err}"))
}
