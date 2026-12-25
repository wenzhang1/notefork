use thiserror::Error;

pub use crate::models::{DispatchResult, DispatchStatus, FrontmostApp, HarnessKind};

mod ax;
mod dispatch;
mod driver;
mod terminal_detect;
mod terminal_spawn;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use ax::{
    compute_composer_click_point, is_chat_composer_focused_meta, score_chat_input_candidate,
    ChatInputCandidate,
};
pub use dispatch::{
    app_matches_harness, default_app_for_harness, default_app_for_harness_with_terminal,
    dispatch_feedback, dispatch_feedback_with_hook, is_claude_desktop_app, is_codex_desktop_app,
    is_gui_chat_host, is_session_mismatch, is_terminal_app, resolve_dispatch_target,
    resolve_dispatch_target_with_terminal,
};
pub use driver::MacOsDriver;
pub use terminal_detect::{detect_ghostty_active_session_hint, is_session_running};
#[cfg(test)]
pub(crate) use terminal_detect::{
    extract_terminal_hint_candidates_from_ps_rows, extract_terminal_hint_from_ps_rows,
    parse_ps_rows,
};
pub use terminal_spawn::{build_ghostty_args, build_shell_resume_command, posix_shell_quote};

pub const GHOSTTY_BUNDLE_ID: &str = "com.mitchellh.ghostty";
pub const ITERM2_BUNDLE_ID: &str = "com.googlecode.iterm2";
pub const TERMINAL_BUNDLE_ID: &str = "com.apple.Terminal";
pub const ANTIGRAVITY_BUNDLE_ID: &str = "com.google.antigravity";
pub const CURSOR_BUNDLE_ID: &str = "com.todesktop.230313mzl4w4u92";
pub const CODEX_DESKTOP_BUNDLE_ID: &str = "com.openai.codex";
pub const CLAUDE_DESKTOP_BUNDLE_ID: &str = "com.anthropic.claudefordesktop";
pub const NOTEFORK_BUNDLE_ID: &str = "com.notefork.app";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalApp {
    Ghostty,
    ITerm2,
    Terminal,
}

impl TerminalApp {
    pub fn from_pref(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "iterm2" | "iterm" => TerminalApp::ITerm2,
            "terminal" | "terminal.app" | "apple_terminal" => TerminalApp::Terminal,
            _ => TerminalApp::Ghostty,
        }
    }

    pub fn bundle_id(self) -> &'static str {
        match self {
            TerminalApp::Ghostty => GHOSTTY_BUNDLE_ID,
            TerminalApp::ITerm2 => ITERM2_BUNDLE_ID,
            TerminalApp::Terminal => TERMINAL_BUNDLE_ID,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            TerminalApp::Ghostty => "Ghostty",
            TerminalApp::ITerm2 => "iTerm2",
            TerminalApp::Terminal => "Terminal",
        }
    }

    pub fn as_frontmost_app(self) -> FrontmostApp {
        FrontmostApp {
            bundle_id: self.bundle_id().to_string(),
            pid: 0,
            name: self.display_name().to_string(),
        }
    }
}

#[derive(Debug, Error)]
pub enum MacOsError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid session id: {0}")]
    InvalidSessionId(String),
    #[error("unsupported harness for shell resume: {0}")]
    UnsupportedHarness(HarnessKind),
    #[error("command failed ({program}): {stderr}")]
    CommandFailed { program: String, stderr: String },
    #[error("utf8 error: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
}

pub type Result<T> = std::result::Result<T, MacOsError>;

#[derive(Debug, Clone)]
pub struct DispatchRequest {
    pub viewed_session_id: String,
    pub summoned_session_id: Option<String>,
    pub summoned_app: Option<FrontmostApp>,
    pub formatted_text: String,
    pub auto_enter: bool,
    pub force_paste: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveTerminalHint {
    pub harness: Option<HarnessKind>,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowFocusHint {
    pub window_title: Option<String>,
    /// High-signal active-session texts (selected sidebar items, focused controls,
    /// active chat header bar in the main pane, headings outside the left sidebar).
    pub primary_texts: Vec<String>,
    /// General visible texts collected as a lower-priority fallback.
    pub visible_texts: Vec<String>,
}

pub trait PlatformDriver: Send + Sync {
    fn frontmost_app(&self) -> Option<FrontmostApp>;
    fn is_accessibility_trusted(&self) -> bool;
    fn set_clipboard(&self, text: &str) -> Result<()>;
    fn activate_app(&self, bundle_id: &str) -> Result<()>;
    fn send_paste(&self, auto_enter: bool) -> Result<()>;
    fn send_cmd_n(&self) -> Result<()>;
    fn list_running_cmdlines(&self) -> Result<Vec<String>>;
    fn spawn_ghostty(&self, cwd: &str, command: &str) -> Result<()>;
    fn spawn_terminal(&self, _terminal: TerminalApp, cwd: &str, command: &str) -> Result<()> {
        self.spawn_ghostty(cwd, command)
    }
    fn open_accessibility_settings(&self) -> Result<()>;
    fn reveal_in_finder(&self, path: &str) -> Result<()>;
    fn detect_active_terminal_hint(
        &self,
        _pid: i32,
        _codex_sessions_root: &std::path::Path,
        _claude_projects_root: &std::path::Path,
        _antigravity_cli_brain: &std::path::Path,
    ) -> ActiveTerminalHint {
        ActiveTerminalHint::default()
    }
    fn focused_window_hint(&self, _pid: i32) -> WindowFocusHint {
        WindowFocusHint::default()
    }
    /// Best-effort: for GUI chat apps (Antigravity / Cursor / Claude Desktop / Codex Desktop),
    /// locate and focus the chat composer input box when keyboard focus was lost (e.g. after
    /// clicking a sidebar, file tree, or menu) so Cmd+V pastes cleanly into the dialog.
    fn focus_chat_input(&self, _app: &FrontmostApp) -> bool {
        false
    }
}
