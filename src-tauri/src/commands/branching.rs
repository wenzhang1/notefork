use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use chrono::Utc;
use tauri::{AppHandle, State};
use uuid::Uuid;

use crate::adapters::{antigravity, claude, codex, cursor};
use crate::commands::{hide_main_window, DEFAULT_HANDOFF_CHAR_BUDGET, RECENT_COMMITS_LIMIT};
use crate::git;
use crate::macos::{self, PlatformDriver, TerminalApp, ANTIGRAVITY_BUNDLE_ID, CURSOR_BUNDLE_ID};
use crate::models::{
    BranchEdge, BranchKind, BranchLaunchResult, BranchRequest, FrontmostApp, GitCommitInfo,
    HarnessKind, PendingLink, ReturnBranchResult, SessionSummary, WorktreeBase, WorktreeStatus,
    WorktreeView,
};
use crate::state::{merge_sessions_cache, AppState, OverlayState, SessionDetailCache};
use crate::store::Store;
use crate::watcher::{SessionIndexer, WatchRoots};

#[cfg(test)]
pub(crate) fn execute_branch_session(
    store: &Store,
    watch_roots: &WatchRoots,
    worktrees_root: &Path,
    driver: &dyn PlatformDriver,
    req: BranchRequest,
    on_before_switch: impl FnOnce(),
) -> Result<BranchLaunchResult, String> {
    execute_branch_session_with_host(
        store,
        watch_roots,
        worktrees_root,
        driver,
        req,
        None,
        TerminalApp::Ghostty,
        on_before_switch,
    )
}

fn is_antigravity_cli_session_file(file_path: &str) -> bool {
    file_path
        .replace('\\', "/")
        .contains("/.gemini/antigravity-cli/")
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_branch_session_with_host(
    store: &Store,
    watch_roots: &WatchRoots,
    worktrees_root: &Path,
    driver: &dyn PlatformDriver,
    req: BranchRequest,
    summoned_app: Option<&FrontmostApp>,
    default_terminal: TerminalApp,
    on_before_switch: impl FnOnce(),
) -> Result<BranchLaunchResult, String> {
    let label = {
        let trimmed = req.label.trim();
        if trimmed.is_empty() {
            format!("Branch from #{}", req.target_turn_index)
        } else {
            trimmed.to_string()
        }
    };
    let opening_prompt = req
        .opening_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let now = Utc::now().to_rfc3339();

    if req.harness == HarnessKind::Cursor {
        if req.isolate_worktree {
            return Err("Worktree isolation is not supported for Cursor in V1.".to_string());
        }

        let (_summary, turns) =
            cursor::parse_cursor_session(Path::new(&req.source_file_path))
                .map_err(|e| e.to_string())?;
        let selected_ids: Vec<String> = if req.selected_turn_ids.is_empty() {
            turns
                .iter()
                .filter(|t| t.index <= req.target_turn_index)
                .map(|t| t.id.clone())
                .collect()
        } else {
            req.selected_turn_ids.clone()
        };

        let handoff = cursor::build_cursor_handoff(
            &turns,
            &selected_ids,
            DEFAULT_HANDOFF_CHAR_BUDGET,
        );
        let payload = match opening_prompt {
            Some(prompt) if handoff.markdown.is_empty() => {
                format!("## Opening Prompt\n{prompt}")
            }
            Some(prompt) => format!("{}\n\n## Opening Prompt\n{prompt}", handoff.markdown),
            None => handoff.markdown.clone(),
        };
        if payload.trim().is_empty() {
            return Err("No turns or opening prompt selected for Cursor handoff.".to_string());
        }

        let pending_link = PendingLink {
            id: Uuid::new_v4().to_string(),
            parent_session_id: req.source_session_id,
            parent_turn_index: req.target_turn_index,
            label,
            notes: req.notes,
            created_at: now,
        };
        store
            .insert_pending_link(&pending_link)
            .map_err(|e| e.to_string())?;

        let copied = driver.set_clipboard(&payload).is_ok();
        let opening_prompt_copied = opening_prompt.is_some() && copied;
        let trusted = driver.is_accessibility_trusted();
        let pasted = if trusted && copied {
            on_before_switch();
            let _ = driver.activate_app(CURSOR_BUNDLE_ID);
            driver.send_cmd_n().is_ok() && driver.send_paste(false).is_ok()
        } else {
            false
        };

        let message = if !trusted {
            if copied {
                "Accessibility permission is missing. Context handoff copied to clipboard — press Cmd+N and Cmd+V in Cursor."
                    .to_string()
            } else {
                "Accessibility permission is missing and failed to copy context handoff to clipboard."
                    .to_string()
            }
        } else if pasted {
            "Opened a new Cursor chat and pasted context handoff. Link it from the pending banner once detected."
                .to_string()
        } else if copied {
            "Context handoff copied to clipboard and switched to Cursor.".to_string()
        } else {
            "Switched to Cursor, but failed to copy context handoff to clipboard.".to_string()
        };

        return Ok(BranchLaunchResult {
            new_session_id: None,
            branch_edge: None,
            pending_link: Some(pending_link),
            worktree: None,
            handoff_markdown: Some(payload),
            handoff_exceeds_budget: handoff.exceeds_budget,
            opening_prompt_copied,
            accessibility_missing: !trusted,
            message,
        });
    }

    if req.harness == HarnessKind::Antigravity {
        if req.isolate_worktree {
            return Err("Worktree isolation is not supported for Antigravity in V1.".to_string());
        }

        let (_summary, turns) =
            antigravity::parse_antigravity_session(Path::new(&req.source_file_path))
                .map_err(|e| e.to_string())?;
        let selected_ids: Vec<String> = if req.selected_turn_ids.is_empty() {
            turns
                .iter()
                .filter(|t| t.index <= req.target_turn_index)
                .map(|t| t.id.clone())
                .collect()
        } else {
            req.selected_turn_ids.clone()
        };

        let handoff = antigravity::build_antigravity_handoff(
            &turns,
            &selected_ids,
            DEFAULT_HANDOFF_CHAR_BUDGET,
        );
        let payload = match opening_prompt {
            Some(prompt) if handoff.markdown.is_empty() => {
                format!("## Opening Prompt\n{prompt}")
            }
            Some(prompt) => format!("{}\n\n## Opening Prompt\n{prompt}", handoff.markdown),
            None => handoff.markdown.clone(),
        };
        if payload.trim().is_empty() {
            return Err("No turns or opening prompt selected for Antigravity handoff.".to_string());
        }

        let pending_link = PendingLink {
            id: Uuid::new_v4().to_string(),
            parent_session_id: req.source_session_id,
            parent_turn_index: req.target_turn_index,
            label,
            notes: req.notes,
            created_at: now,
        };
        store
            .insert_pending_link(&pending_link)
            .map_err(|e| e.to_string())?;

        let copied = driver.set_clipboard(&payload).is_ok();
        let opening_prompt_copied = opening_prompt.is_some() && copied;
        let trusted = driver.is_accessibility_trusted();
        if is_antigravity_cli_session_file(&req.source_file_path) {
            let term_name = default_terminal.display_name();
            let spawned = if trusted && copied {
                on_before_switch();
                driver
                    .spawn_terminal(default_terminal, &req.source_cwd, "agy")
                    .is_ok()
            } else {
                false
            };
            let message = if !trusted {
                if copied {
                    "Accessibility permission is missing. Context handoff copied to clipboard — run `agy` and press Cmd+V to paste it."
                        .to_string()
                } else {
                    "Accessibility permission is missing and failed to copy context handoff to clipboard."
                        .to_string()
                }
            } else if spawned {
                format!(
                    "Opened a new agy CLI session in {term_name} and copied context handoff — press Cmd+V to paste it."
                )
            } else if copied {
                "Context handoff copied to clipboard — run `agy` and press Cmd+V to paste it."
                    .to_string()
            } else {
                "Failed to copy context handoff to clipboard.".to_string()
            };
            return Ok(BranchLaunchResult {
                new_session_id: None,
                branch_edge: None,
                pending_link: Some(pending_link),
                worktree: None,
                handoff_markdown: Some(payload),
                handoff_exceeds_budget: handoff.exceeds_budget,
                opening_prompt_copied,
                accessibility_missing: !trusted,
                message,
            });
        }
        let pasted = if trusted && copied {
            on_before_switch();
            let _ = driver.activate_app(ANTIGRAVITY_BUNDLE_ID);
            driver.send_cmd_n().is_ok() && driver.send_paste(false).is_ok()
        } else {
            false
        };

        let message = if !trusted {
            if copied {
                "Accessibility permission is missing. Context handoff copied to clipboard — press Cmd+N and Cmd+V in Antigravity."
                    .to_string()
            } else {
                "Accessibility permission is missing and failed to copy context handoff to clipboard."
                    .to_string()
            }
        } else if pasted {
            "Opened a new Antigravity chat and pasted context handoff. Link it from the pending banner once detected."
                .to_string()
        } else if copied {
            "Context handoff copied to clipboard and switched to Antigravity.".to_string()
        } else {
            "Switched to Antigravity, but failed to copy context handoff to clipboard.".to_string()
        };

        return Ok(BranchLaunchResult {
            new_session_id: None,
            branch_edge: None,
            pending_link: Some(pending_link),
            worktree: None,
            handoff_markdown: Some(payload),
            handoff_exceeds_budget: handoff.exceeds_budget,
            opening_prompt_copied,
            accessibility_missing: !trusted,
            message,
        });
    }

    // Claude Code / Codex native JSONL fork path.
    let mut created_worktree = None;
    let mut repo_root_for_cleanup = None;
    if req.isolate_worktree {
        let repo_root = git::detect_repo_root(Path::new(&req.source_cwd)).ok_or_else(|| {
            "Cannot isolate worktree: source directory is not a Git repository.".to_string()
        })?;
        let base = req
            .worktree_base
            .unwrap_or(WorktreeBase::CurrentWorkingTree);
        let wt = git::create_isolated_worktree(&repo_root, worktrees_root, &label, base)
            .map_err(|e| e.to_string())?;
        repo_root_for_cleanup = Some(repo_root);
        created_worktree = Some(wt);
    }

    let new_cwd = created_worktree.as_ref().map(|wt| wt.path.as_str());
    let fork_res = match req.harness {
        HarnessKind::Claude => claude::fork_claude_session(
            Path::new(&req.source_file_path),
            &watch_roots.claude_projects,
            &req.target_anchor_id,
            &req.excluded_turn_ids,
            new_cwd,
        ),
        HarnessKind::Codex => codex::fork_codex_session(
            Path::new(&req.source_file_path),
            &watch_roots.codex_sessions,
            &req.target_anchor_id,
            &req.excluded_turn_ids,
            new_cwd,
        ),
        HarnessKind::Antigravity | HarnessKind::Cursor => unreachable!(),
    };

    let forked = match fork_res {
        Ok(res) => res,
        Err(err) => {
            if let (Some(repo_root), Some(wt)) = (repo_root_for_cleanup, created_worktree) {
                let _ = git::remove_worktree(&repo_root, Path::new(&wt.path), true);
            }
            return Err(err.to_string());
        }
    };

    if let Some(ref mut wt) = created_worktree {
        wt.session_id = Some(forked.new_session_id.clone());
        store.upsert_worktree(wt).map_err(|e| e.to_string())?;
    }

    let edge = BranchEdge {
        child_session_id: forked.new_session_id.clone(),
        parent_session_id: req.source_session_id,
        parent_turn_id: req.target_turn_id,
        parent_turn_index: req.target_turn_index,
        harness: req.harness,
        branch_kind: BranchKind::NativeFork,
        label,
        notes: req.notes,
        worktree_path: created_worktree.as_ref().map(|w| w.path.clone()),
        git_base_ref: created_worktree.as_ref().map(|w| w.base_ref.clone()),
        created_at: now,
    };
    store.insert_branch_edge(&edge).map_err(|e| e.to_string())?;

    // Claude Code & Codex default to pasting `/resume <session_id>` into the active terminal
    // dialog (whichever compatible terminal summoned NoteFork, or the configured default terminal),
    // unless:
    // - the user explicitly chooses a new terminal window,
    // - git worktree isolation is enabled (requires a new working directory), or
    // - NoteFork was summoned from Codex Desktop / Claude Desktop GUI (which do not support CLI
    //   `/resume` slash-paste; copy the new session ID and activate the Desktop app instead).
    let open_in_new_window = req.isolate_worktree || req.open_in_new_window;
    let is_matching_desktop = summoned_app.is_some_and(|app| {
        (req.harness == HarnessKind::Codex && macos::is_codex_desktop_app(app))
            || (req.harness == HarnessKind::Claude && macos::is_claude_desktop_app(app))
    });

    if !open_in_new_window && is_matching_desktop {
        let desktop = summoned_app.expect("checked is_matching_desktop");
        let copied = driver.set_clipboard(&forked.new_session_id).is_ok();
        on_before_switch();
        let _ = driver.activate_app(&desktop.bundle_id);
        let message = if copied {
            format!(
                "Forked branch ready. Copied session ID `{}` — switch to it in {} (or enable 'Open in a new terminal window' to launch via CLI).",
                forked.new_session_id, desktop.name
            )
        } else {
            format!(
                "Forked branch `{}` created, but failed to copy session ID to clipboard.",
                forked.new_session_id
            )
        };
        return Ok(BranchLaunchResult {
            new_session_id: Some(forked.new_session_id),
            branch_edge: Some(edge),
            pending_link: None,
            worktree: created_worktree,
            handoff_markdown: None,
            handoff_exceeds_budget: false,
            opening_prompt_copied: false,
            accessibility_missing: false,
            message,
        });
    }

    if !open_in_new_window {
        let target_app = summoned_app
            .filter(|app| macos::is_terminal_app(app))
            .cloned()
            .unwrap_or_else(|| default_terminal.as_frontmost_app());
        let cli_name = match req.harness {
            HarnessKind::Codex => "Codex",
            HarnessKind::Claude => "Claude Code",
            HarnessKind::Antigravity | HarnessKind::Cursor => unreachable!(),
        };
        let resume_slash = format!("/resume {}", forked.new_session_id);
        let copied = driver.set_clipboard(&resume_slash).is_ok();
        let trusted = driver.is_accessibility_trusted();
        let pasted = if trusted && copied {
            on_before_switch();
            let _ = driver.activate_app(&target_app.bundle_id);
            driver.send_paste(false).is_ok()
        } else {
            false
        };

        let message = if !trusted {
            if copied {
                format!(
                    "Accessibility permission is missing. Copied `{resume_slash}` to clipboard — paste it into {cli_name}."
                )
            } else {
                format!(
                    "Accessibility permission is missing and failed to copy `{resume_slash}` to clipboard."
                )
            }
        } else if pasted {
            format!(
                "Forked branch ready. Pasted `{resume_slash}` into {cli_name} ({}) — press Enter to switch.",
                target_app.name
            )
        } else if copied {
            format!(
                "Forked branch ready. Copied `{resume_slash}` to clipboard — paste it into {cli_name}."
            )
        } else {
            format!(
                "Forked branch `{}` created, but failed to copy `{resume_slash}` to clipboard.",
                forked.new_session_id
            )
        };

        return Ok(BranchLaunchResult {
            new_session_id: Some(forked.new_session_id),
            branch_edge: Some(edge),
            pending_link: None,
            worktree: created_worktree,
            handoff_markdown: None,
            handoff_exceeds_budget: false,
            opening_prompt_copied: false,
            accessibility_missing: !trusted,
            message,
        });
    }

    let resume_cmd = macos::build_shell_resume_command(req.harness, &forked.new_session_id)
        .map_err(|e| e.to_string())?;

    // Always copy opening prompt to clipboard instead of injecting keystrokes into a booting TUI.
    // Degrade clipboard failures gracefully so a forked session/worktree is never left stranded.
    let (opening_prompt_copied, clipboard_failed) = if let Some(prompt) = opening_prompt {
        match driver.set_clipboard(prompt) {
            Ok(()) => (true, false),
            Err(_) => (false, true),
        }
    } else {
        (false, false)
    };

    on_before_switch();
    driver
        .spawn_terminal(default_terminal, &forked.target_cwd, &resume_cmd)
        .map_err(|e| e.to_string())?;

    let term_name = default_terminal.display_name();
    let message = if opening_prompt_copied {
        format!(
            "Branch launched in {term_name}. Opening prompt copied — press Cmd+V once the session loads."
        )
    } else if clipboard_failed {
        format!(
            "Branch launched in {term_name}, but failed to copy the opening prompt to clipboard."
        )
    } else {
        format!("Branch launched in {term_name}.")
    };

    Ok(BranchLaunchResult {
        new_session_id: Some(forked.new_session_id),
        branch_edge: Some(edge),
        pending_link: None,
        worktree: created_worktree,
        handoff_markdown: None,
        handoff_exceeds_budget: false,
        opening_prompt_copied,
        accessibility_missing: false,
        message,
    })
}

#[cfg(test)]
pub(crate) fn execute_return_to_branch(
    driver: &dyn PlatformDriver,
    harness: HarnessKind,
    session_id: String,
    cwd: String,
    title: String,
    on_before_switch: impl FnOnce(),
) -> Result<ReturnBranchResult, String> {
    execute_return_to_branch_with_host(
        driver,
        harness,
        session_id,
        cwd,
        title,
        None,
        TerminalApp::Ghostty,
        on_before_switch,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_return_to_branch_with_host(
    driver: &dyn PlatformDriver,
    harness: HarnessKind,
    session_id: String,
    cwd: String,
    title: String,
    summoned_app: Option<&FrontmostApp>,
    default_terminal: TerminalApp,
    on_before_switch: impl FnOnce(),
) -> Result<ReturnBranchResult, String> {
    execute_return_to_branch_with_source(
        driver,
        harness,
        session_id,
        cwd,
        title,
        None,
        summoned_app,
        default_terminal,
        on_before_switch,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_return_to_branch_with_source(
    driver: &dyn PlatformDriver,
    harness: HarnessKind,
    session_id: String,
    cwd: String,
    title: String,
    source_file_path: Option<&str>,
    summoned_app: Option<&FrontmostApp>,
    default_terminal: TerminalApp,
    on_before_switch: impl FnOnce(),
) -> Result<ReturnBranchResult, String> {
    if harness == HarnessKind::Cursor {
        let identifier = if title.trim().is_empty() {
            session_id.clone()
        } else {
            format!("{} ({session_id})", title.trim())
        };
        let copied = driver.set_clipboard(&identifier).is_ok();
        on_before_switch();
        driver
            .activate_app(CURSOR_BUNDLE_ID)
            .map_err(|e| e.to_string())?;
        let (copied_identifier, message) = if copied {
            (
                Some(identifier),
                "Switched to Cursor and copied conversation identifier to clipboard.".to_string(),
            )
        } else {
            (
                None,
                "Switched to Cursor, but failed to copy conversation identifier to clipboard."
                    .to_string(),
            )
        };
        return Ok(ReturnBranchResult {
            already_running: false,
            activated_app: "Cursor".to_string(),
            copied_identifier,
            message,
        });
    }

    if harness == HarnessKind::Antigravity && source_file_path.is_some_and(is_antigravity_cli_session_file) {
        let active_terminal = summoned_app
            .filter(|app| macos::is_terminal_app(app))
            .cloned()
            .unwrap_or_else(|| default_terminal.as_frontmost_app());
        let cmdlines = driver.list_running_cmdlines().map_err(|e| e.to_string())?;
        if macos::is_session_running(&cmdlines, HarnessKind::Antigravity, &session_id) {
            on_before_switch();
            driver
                .activate_app(&active_terminal.bundle_id)
                .map_err(|e| e.to_string())?;
            return Ok(ReturnBranchResult {
                already_running: true,
                activated_app: active_terminal.name.clone(),
                copied_identifier: None,
                message: format!(
                    "This branch session is already running in {} — switched to {} to avoid duplicate writers.",
                    active_terminal.name, active_terminal.name
                ),
            });
        }
        let resume_cmd = format!(
            "agy --conversation {}",
            macos::posix_shell_quote(&session_id)
        );
        on_before_switch();
        driver
            .spawn_terminal(default_terminal, &cwd, &resume_cmd)
            .map_err(|e| e.to_string())?;
        let term_name = default_terminal.display_name();
        return Ok(ReturnBranchResult {
            already_running: false,
            activated_app: term_name.to_string(),
            copied_identifier: None,
            message: format!("Launched agy CLI branch session in {term_name}."),
        });
    }

    if harness == HarnessKind::Antigravity {
        let identifier = if title.trim().is_empty() {
            session_id.clone()
        } else {
            format!("{} ({session_id})", title.trim())
        };
        let copied = driver.set_clipboard(&identifier).is_ok();
        on_before_switch();
        driver
            .activate_app(ANTIGRAVITY_BUNDLE_ID)
            .map_err(|e| e.to_string())?;
        let (copied_identifier, message) = if copied {
            (
                Some(identifier),
                "Switched to Antigravity and copied conversation identifier to clipboard."
                    .to_string(),
            )
        } else {
            (
                None,
                "Switched to Antigravity, but failed to copy conversation identifier to clipboard."
                    .to_string(),
            )
        };
        return Ok(ReturnBranchResult {
            already_running: false,
            activated_app: "Antigravity".to_string(),
            copied_identifier,
            message,
        });
    }

    let is_matching_desktop = summoned_app.is_some_and(|app| {
        (harness == HarnessKind::Codex && macos::is_codex_desktop_app(app))
            || (harness == HarnessKind::Claude && macos::is_claude_desktop_app(app))
    });
    if is_matching_desktop {
        let desktop = summoned_app.expect("checked is_matching_desktop");
        let copied = driver.set_clipboard(&session_id).is_ok();
        on_before_switch();
        driver
            .activate_app(&desktop.bundle_id)
            .map_err(|e| e.to_string())?;
        let (copied_identifier, message) = if copied {
            (
                Some(session_id),
                format!("Switched to {} and copied session ID to clipboard.", desktop.name),
            )
        } else {
            (
                None,
                format!("Switched to {}, but failed to copy session ID to clipboard.", desktop.name),
            )
        };
        return Ok(ReturnBranchResult {
            already_running: false,
            activated_app: desktop.name.clone(),
            copied_identifier,
            message,
        });
    }

    let active_terminal = summoned_app
        .filter(|app| macos::is_terminal_app(app))
        .cloned()
        .unwrap_or_else(|| default_terminal.as_frontmost_app());
    let cmdlines = driver.list_running_cmdlines().map_err(|e| e.to_string())?;
    if macos::is_session_running(&cmdlines, harness, &session_id) {
        on_before_switch();
        driver
            .activate_app(&active_terminal.bundle_id)
            .map_err(|e| e.to_string())?;
        return Ok(ReturnBranchResult {
            already_running: true,
            activated_app: active_terminal.name.clone(),
            copied_identifier: None,
            message: format!(
                "This branch session is already running in {} — switched to {} to avoid duplicate writers.",
                active_terminal.name, active_terminal.name
            ),
        });
    }

    let resume_cmd =
        macos::build_shell_resume_command(harness, &session_id).map_err(|e| e.to_string())?;
    on_before_switch();
    driver
        .spawn_terminal(default_terminal, &cwd, &resume_cmd)
        .map_err(|e| e.to_string())?;

    let term_name = default_terminal.display_name();
    Ok(ReturnBranchResult {
        already_running: false,
        activated_app: term_name.to_string(),
        copied_identifier: None,
        message: format!("Launched branch session in {term_name}."),
    })
}

pub(crate) fn execute_remove_worktree(
    store: &Store,
    repo_root: &Path,
    wt_path: &str,
    force: bool,
) -> Result<(), String> {
    git::remove_worktree(repo_root, Path::new(wt_path), force).map_err(|e| e.to_string())?;
    store.delete_worktree(wt_path).map_err(|e| e.to_string())?;
    store
        .clear_branch_worktree_path(wt_path)
        .map_err(|e| e.to_string())
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn branch_session_cmd(
    req: BranchRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<BranchLaunchResult, String> {
    let store = Arc::clone(&state.store);
    let watch_roots = state.watch_roots.clone();
    let worktrees_root = state.worktrees_root.clone();
    let driver = Arc::clone(&state.driver);
    let sessions_cache = Arc::clone(&state.sessions_cache);
    let initial_scan_done = Arc::clone(&state.initial_scan_done);
    let summoned_app = state
        .overlay
        .lock()
        .ok()
        .and_then(|o| o.summoned_app.clone());
    let default_terminal = state
        .store
        .get_preferences()
        .map(|p| TerminalApp::from_pref(&p.default_terminal))
        .unwrap_or(TerminalApp::Ghostty);
    tauri::async_runtime::spawn_blocking(move || {
        let result = execute_branch_session_with_host(
            &store,
            &watch_roots,
            &worktrees_root,
            driver.as_ref(),
            req,
            summoned_app.as_ref(),
            default_terminal,
            || hide_main_window(&app),
        )?;
        // Refresh cache with the newly forked session so list_sessions sees it immediately.
        let already_scanned = initial_scan_done
            .lock()
            .map(|g| *g)
            .unwrap_or(false);
        if result.new_session_id.is_some() && already_scanned {
            let scanned = SessionIndexer::scan_all(&watch_roots);
            merge_sessions_cache(&sessions_cache, scanned);
        }
        Ok(result)
    })
    .await
    .map_err(|e| format!("branch_session_cmd task failed: {e}"))?
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn return_to_branch_cmd(
    harness: HarnessKind,
    session_id: String,
    cwd: String,
    title: String,
    file_path: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ReturnBranchResult, String> {
    let driver = Arc::clone(&state.driver);
    let summoned_app = state
        .overlay
        .lock()
        .ok()
        .and_then(|o| o.summoned_app.clone());
    let default_terminal = state
        .store
        .get_preferences()
        .map(|p| TerminalApp::from_pref(&p.default_terminal))
        .unwrap_or(TerminalApp::Ghostty);
    tauri::async_runtime::spawn_blocking(move || {
        execute_return_to_branch_with_source(
            driver.as_ref(),
            harness,
            session_id,
            cwd,
            title,
            file_path.as_deref(),
            summoned_app.as_ref(),
            default_terminal,
            || {
                hide_main_window(&app);
            },
        )
    })
    .await
    .map_err(|e| format!("return_to_branch_cmd task failed: {e}"))?
}

#[tauri::command(rename_all = "snake_case")]
pub fn list_branch_edges(state: State<'_, AppState>) -> Result<Vec<BranchEdge>, String> {
    state.store.list_branch_edges().map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn update_branch_meta_cmd(
    child_session_id: String,
    label: String,
    notes: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .store
        .update_branch_meta(&child_session_id, &label, &notes)
        .map_err(|e| e.to_string())
}

pub(crate) fn remove_local_session_file_if_allowed(
    watch_roots: &WatchRoots,
    harness: HarnessKind,
    file_path: &Path,
) -> Result<bool, String> {
    let allowed_root = match harness {
        HarnessKind::Codex => &watch_roots.codex_sessions,
        HarnessKind::Claude => &watch_roots.claude_projects,
        HarnessKind::Antigravity | HarnessKind::Cursor => return Ok(false),
    };

    if !file_path.exists() {
        return Ok(false);
    }

    let canonical_root = std::fs::canonicalize(allowed_root)
        .map_err(|e| format!("Failed to resolve session root: {e}"))?;
    let canonical_file = std::fs::canonicalize(file_path)
        .map_err(|e| format!("Failed to resolve session file: {e}"))?;

    let is_jsonl = canonical_file
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"));

    if !canonical_file.starts_with(&canonical_root) || !canonical_file.is_file() || !is_jsonl {
        return Err("Refusing to delete file outside Claude/Codex session directories.".to_string());
    }

    match std::fs::remove_file(&canonical_file) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("Failed to delete local session file: {err}")),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_delete_branch_edge(
    store: &Store,
    watch_roots: &WatchRoots,
    sessions_cache: &Mutex<Vec<SessionSummary>>,
    summary_by_path: Option<&Mutex<HashMap<PathBuf, (SystemTime, SessionSummary)>>>,
    detail_cache: Option<&Mutex<SessionDetailCache>>,
    overlay: &Mutex<OverlayState>,
    child_session_id: &str,
    delete_local_file: bool,
    file_path_hint: Option<&str>,
    harness_hint: Option<HarnessKind>,
) -> Result<(), String> {
    let cached_target = sessions_cache.lock().ok().and_then(|guard| {
        guard
            .iter()
            .find(|s| s.id == child_session_id)
            .map(|s| (s.harness, s.file_path.clone()))
    });

    if delete_local_file {
        let target_harness = harness_hint.or_else(|| cached_target.as_ref().map(|(h, _)| *h));
        let target_path = file_path_hint
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| cached_target.as_ref().map(|(_, p)| PathBuf::from(p)));

        if let (Some(harness), Some(path)) = (target_harness, target_path) {
            remove_local_session_file_if_allowed(watch_roots, harness, &path)?;
            if let Some(path_cache) = summary_by_path {
                if let Ok(mut guard) = path_cache.lock() {
                    guard.remove(&path);
                }
            }
            if let Some(details) = detail_cache {
                if let Ok(mut guard) = details.lock() {
                    guard.entries.remove(&path);
                }
            }
        }
    }

    store
        .delete_branch_edge(child_session_id)
        .map_err(|e| e.to_string())?;
    if let Ok(mut guard) = sessions_cache.lock() {
        guard.retain(|s| s.id != child_session_id);
    }
    if let Ok(mut ov) = overlay.lock() {
        if ov.summoned_session_id.as_deref() == Some(child_session_id) {
            ov.summoned_session_id = None;
            ov.session_match_exact = false;
        }
        if ov
            .summoned_session
            .as_ref()
            .is_some_and(|s| s.id == child_session_id)
        {
            ov.summoned_session = None;
            ov.session_match_exact = false;
        }
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn delete_branch_edge_cmd(
    child_session_id: String,
    delete_local_file: Option<bool>,
    file_path: Option<String>,
    harness: Option<HarnessKind>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    execute_delete_branch_edge(
        &state.store,
        &state.watch_roots,
        &state.sessions_cache,
        Some(&state.summary_by_path),
        Some(&state.detail_cache),
        &state.overlay,
        &child_session_id,
        delete_local_file.unwrap_or(false),
        file_path.as_deref(),
        harness,
    )
}

#[tauri::command(rename_all = "snake_case")]
pub fn list_pending_links(state: State<'_, AppState>) -> Result<Vec<PendingLink>, String> {
    state.store.list_pending_links().map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn confirm_pending_link(
    pending_id: String,
    new_session_id: String,
    state: State<'_, AppState>,
) -> Result<BranchEdge, String> {
    let pending = state
        .store
        .list_pending_links()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|p| p.id == pending_id)
        .ok_or_else(|| format!("Pending link not found: {pending_id}"))?;

    let inferred_harness = state
        .sessions_cache
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .iter()
                .find(|s| s.id == new_session_id || s.id == pending.parent_session_id)
                .map(|s| s.harness)
        })
        .unwrap_or(HarnessKind::Antigravity);

    let edge = BranchEdge {
        child_session_id: new_session_id,
        parent_session_id: pending.parent_session_id,
        parent_turn_id: format!("turn-{}", pending.parent_turn_index),
        parent_turn_index: pending.parent_turn_index,
        harness: inferred_harness,
        branch_kind: BranchKind::ContextHandoff,
        label: pending.label,
        notes: pending.notes,
        worktree_path: None,
        git_base_ref: None,
        created_at: Utc::now().to_rfc3339(),
    };
    state
        .store
        .insert_branch_edge(&edge)
        .map_err(|e| e.to_string())?;
    state
        .store
        .delete_pending_link(&pending_id)
        .map_err(|e| e.to_string())?;
    Ok(edge)
}

#[tauri::command(rename_all = "snake_case")]
pub fn dismiss_pending_link(pending_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .store
        .delete_pending_link(&pending_id)
        .map_err(|e| e.to_string())
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn list_git_commits(cwd: String) -> Result<Vec<GitCommitInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(repo_root) = git::detect_repo_root(Path::new(&cwd)) else {
            return Ok(Vec::new());
        };
        git::list_recent_commits(&repo_root, RECENT_COMMITS_LIMIT).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("list_git_commits task failed: {e}"))?
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn list_worktrees_cmd(state: State<'_, AppState>) -> Result<Vec<WorktreeView>, String> {
    let store = Arc::clone(&state.store);
    tauri::async_runtime::spawn_blocking(move || {
        let records = store.list_worktrees().map_err(|e| e.to_string())?;
        let views = records
            .into_iter()
            .map(|record| {
                let path = Path::new(&record.path);
                let status = git::inspect_worktree_status(path).unwrap_or_else(|_| WorktreeStatus {
                    path: record.path.clone(),
                    is_dirty: false,
                    changed_files: 0,
                    exists: path.exists(),
                });
                WorktreeView { record, status }
            })
            .collect();
        Ok(views)
    })
    .await
    .map_err(|e| format!("list_worktrees_cmd task failed: {e}"))?
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn remove_worktree_cmd(
    repo_root: String,
    wt_path: String,
    force: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let store = Arc::clone(&state.store);
    tauri::async_runtime::spawn_blocking(move || {
        execute_remove_worktree(&store, Path::new(&repo_root), &wt_path, force)
    })
    .await
    .map_err(|e| format!("remove_worktree_cmd task failed: {e}"))?
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn reveal_worktree_cmd(
    wt_path: String,
    open_in_ghostty: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let driver = Arc::clone(&state.driver);
    let default_terminal = state
        .store
        .get_preferences()
        .map(|p| TerminalApp::from_pref(&p.default_terminal))
        .unwrap_or(TerminalApp::Ghostty);
    tauri::async_runtime::spawn_blocking(move || {
        if open_in_ghostty {
            hide_main_window(&app);
            driver
                .spawn_terminal(default_terminal, &wt_path, "")
                .map_err(|e| e.to_string())
        } else {
            driver.reveal_in_finder(&wt_path).map_err(|e| e.to_string())
        }
    })
    .await
    .map_err(|e| format!("reveal_worktree_cmd task failed: {e}"))?
}
