use super::{
    DispatchRequest, DispatchResult, DispatchStatus, FrontmostApp, HarnessKind, PlatformDriver,
    TerminalApp, ANTIGRAVITY_BUNDLE_ID, CLAUDE_DESKTOP_BUNDLE_ID, CODEX_DESKTOP_BUNDLE_ID,
    CURSOR_BUNDLE_ID,
};

pub fn is_terminal_app(app: &FrontmostApp) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    bid.contains("ghostty")
        || name.contains("ghostty")
        || bid == "com.googlecode.iterm2"
        || bid.contains("iterm")
        || name.contains("iterm")
        || bid == "com.apple.terminal"
        || name == "terminal"
        || bid.contains("dev.warp")
        || name == "warp"
        || bid.contains("wezterm")
        || name.contains("wezterm")
        || bid.contains("kovidgoyal.kitty")
        || name == "kitty"
        || bid.contains("alacritty")
        || name.contains("alacritty")
        || bid.contains("microsoft.vscode")
        || name.contains("visual studio code")
        || name == "code"
}

pub fn is_codex_desktop_app(app: &FrontmostApp) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    bid == CODEX_DESKTOP_BUNDLE_ID
        || bid.contains("openai.codex")
        || name == "codex"
        || name.contains("codex desktop")
}

pub fn is_claude_desktop_app(app: &FrontmostApp) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    bid == CLAUDE_DESKTOP_BUNDLE_ID
        || bid.contains("anthropic.claude")
        || name == "claude"
        || name.contains("claude desktop")
}

pub fn is_gui_chat_host(app: &FrontmostApp) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    bid.contains("antigravity")
        || name.contains("antigravity")
        || bid == CURSOR_BUNDLE_ID
        || bid.contains("cursor")
        || name.contains("cursor")
        || name.contains("grok build")
        || is_codex_desktop_app(app)
        || is_claude_desktop_app(app)
}

pub fn app_matches_harness(app: &FrontmostApp, harness: HarnessKind) -> bool {
    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    match harness {
        HarnessKind::Antigravity => {
            bid.contains("antigravity")
                || name.contains("antigravity")
                || is_terminal_app(app)
        }
        HarnessKind::Cursor => {
            bid == CURSOR_BUNDLE_ID
                || bid.contains("cursor")
                || name.contains("cursor")
                || name.contains("grok build")
        }
        HarnessKind::Claude => is_terminal_app(app) || is_claude_desktop_app(app),
        HarnessKind::Codex => is_terminal_app(app) || is_codex_desktop_app(app),
    }
}

pub fn default_app_for_harness_with_terminal(
    harness: HarnessKind,
    terminal: TerminalApp,
) -> FrontmostApp {
    match harness {
        HarnessKind::Antigravity => FrontmostApp {
            bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
            pid: 0,
            name: "Antigravity".to_string(),
        },
        HarnessKind::Cursor => FrontmostApp {
            bundle_id: CURSOR_BUNDLE_ID.to_string(),
            pid: 0,
            name: "Cursor".to_string(),
        },
        HarnessKind::Claude | HarnessKind::Codex => terminal.as_frontmost_app(),
    }
}

pub fn default_app_for_harness(harness: HarnessKind) -> FrontmostApp {
    default_app_for_harness_with_terminal(harness, TerminalApp::Ghostty)
}

/// Resolve the effective target application & matched session id for feedback dispatch.
///
/// - When NoteFork was summoned from a host app compatible with the viewed session's harness
///   (any supported terminal or Codex/Claude Desktop for Claude/Codex, Antigravity for Antigravity,
///   Cursor/Grok Build for Cursor), keep the captured `summoned_app` so feedback pastes right back
///   into the app the user summoned from.
/// - When NoteFork was summoned from an unrelated app (e.g., Chrome, Finder, Slack), from a
///   different harness, or without a captured app, route feedback to the viewed session's
///   canonical host harness app (or configured default terminal for Claude/Codex).
pub fn resolve_dispatch_target_with_terminal(
    viewed_harness: Option<HarnessKind>,
    summoned_app: Option<FrontmostApp>,
    summoned_session_id: Option<String>,
    viewed_session_id: &str,
    default_terminal: TerminalApp,
) -> (Option<FrontmostApp>, Option<String>) {
    let Some(harness) = viewed_harness else {
        return (summoned_app, summoned_session_id);
    };
    if let Some(app) = summoned_app.as_ref() {
        if app_matches_harness(app, harness) {
            // For GUI chat apps (Antigravity / Cursor / Codex Desktop / Claude Desktop)
            // and `agy` CLI sessions hosted in a terminal, only enforce the mismatch guard
            // when we positively identified the exact open chat.
            if summoned_session_id.is_none()
                && (is_gui_chat_host(app)
                    || (harness == HarnessKind::Antigravity && is_terminal_app(app)))
            {
                return (summoned_app, Some(viewed_session_id.to_string()));
            }
            return (summoned_app, summoned_session_id);
        }
    }
    (
        Some(default_app_for_harness_with_terminal(
            harness,
            default_terminal,
        )),
        Some(viewed_session_id.to_string()),
    )
}

pub fn resolve_dispatch_target(
    viewed_harness: Option<HarnessKind>,
    summoned_app: Option<FrontmostApp>,
    summoned_session_id: Option<String>,
    viewed_session_id: &str,
) -> (Option<FrontmostApp>, Option<String>) {
    resolve_dispatch_target_with_terminal(
        viewed_harness,
        summoned_app,
        summoned_session_id,
        viewed_session_id,
        TerminalApp::Ghostty,
    )
}

pub fn is_session_mismatch(
    viewed_session_id: &str,
    summoned_session_id: Option<&str>,
    summoned_app: Option<&FrontmostApp>,
    force_paste: bool,
) -> bool {
    if force_paste {
        return false;
    }
    match summoned_session_id {
        Some(summoned) => summoned != viewed_session_id,
        None => summoned_app.is_some(),
    }
}

pub fn dispatch_feedback(driver: &dyn PlatformDriver, req: DispatchRequest) -> DispatchResult {
    dispatch_feedback_with_hook(driver, req, || {})
}

pub fn dispatch_feedback_with_hook(
    driver: &dyn PlatformDriver,
    req: DispatchRequest,
    on_before_switch: impl FnOnce(),
) -> DispatchResult {
    if is_session_mismatch(
        &req.viewed_session_id,
        req.summoned_session_id.as_deref(),
        req.summoned_app.as_ref(),
        req.force_paste,
    ) {
        let target_app = req.summoned_app.map(|a| a.name);
        return DispatchResult {
            status: DispatchStatus::SessionMismatch,
            message: "Viewing a different session than the one active when NoteFork was summoned."
                .to_string(),
            target_app,
            copied_to_clipboard: false,
            batch_id: None,
        };
    }

    if !driver.is_accessibility_trusted() {
        let target_app = req.summoned_app.as_ref().map(|a| a.name.clone());
        let (copied, message) = match driver.set_clipboard(&req.formatted_text) {
            Ok(()) => (
                true,
                "macOS Accessibility permission is required for auto-paste. Feedback was copied to clipboard."
                    .to_string(),
            ),
            Err(err) => (
                false,
                format!(
                    "macOS Accessibility permission is required for auto-paste, and failed to copy feedback to clipboard: {err}"
                ),
            ),
        };
        return DispatchResult {
            status: DispatchStatus::AccessibilityMissing,
            message,
            target_app,
            copied_to_clipboard: copied,
            batch_id: None,
        };
    }

    if let Err(err) = driver.set_clipboard(&req.formatted_text) {
        return DispatchResult {
            status: DispatchStatus::CopiedOnly,
            message: format!("Failed to copy feedback to clipboard: {err}"),
            target_app: req.summoned_app.map(|a| a.name),
            copied_to_clipboard: false,
            batch_id: None,
        };
    }

    let Some(app) = req.summoned_app else {
        return DispatchResult {
            status: DispatchStatus::CopiedOnly,
            message: "Feedback copied to clipboard (no target app captured).".to_string(),
            target_app: None,
            copied_to_clipboard: true,
            batch_id: None,
        };
    };

    on_before_switch();

    if let Err(err) = driver.activate_app(&app.bundle_id) {
        return DispatchResult {
            status: DispatchStatus::CopiedOnly,
            message: format!(
                "Feedback copied to clipboard, but failed to activate {}: {err}",
                app.name
            ),
            target_app: Some(app.name),
            copied_to_clipboard: true,
            batch_id: None,
        };
    }

    if is_gui_chat_host(&app) {
        let _ = driver.focus_chat_input(&app);
    }

    if let Err(err) = driver.send_paste(req.auto_enter) {
        return DispatchResult {
            status: DispatchStatus::CopiedOnly,
            message: format!(
                "Feedback copied to clipboard, but failed to paste into {}: {err}",
                app.name
            ),
            target_app: Some(app.name),
            copied_to_clipboard: true,
            batch_id: None,
        };
    }

    DispatchResult {
        status: DispatchStatus::Sent,
        message: if req.auto_enter {
            format!("Sent feedback to {} and pressed Enter.", app.name)
        } else {
            format!("Pasted feedback into {}.", app.name)
        },
        target_app: Some(app.name),
        copied_to_clipboard: true,
        batch_id: None,
    }
}
