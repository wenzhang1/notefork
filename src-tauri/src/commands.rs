use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use chrono::Utc;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};
use uuid::Uuid;

use crate::adapters::{antigravity, claude, codex, cursor, truncate_chars};
use crate::git;
use crate::macos::{
    self, DispatchRequest, PlatformDriver, TerminalApp, ANTIGRAVITY_BUNDLE_ID, CURSOR_BUNDLE_ID,
};
use crate::models::{
    Annotation, AssistantBlock, Bookmark, BranchEdge, BranchKind, BranchLaunchResult, BranchRequest,
    DispatchResult, DispatchStatus, FrontmostApp, GitCommitInfo, HarnessKind, LocalFileContent,
    OverlayContext, PendingLink, ReturnBranchResult, SessionDetail, SessionPage, SessionSummary,
    SessionWindow, Turn, TurnOutlineItem, TurnStepsPayload, UserPreferences, WorktreeBase,
    WorktreeStatus, WorktreeView,
};
use crate::store::Store;
use crate::updater::{self, StagedUpdate, UpdateCheckResult, UpdateDownloadResult};
use crate::watcher::{SessionIndexer, WatchRoots};

pub const DEFAULT_HANDOFF_CHAR_BUDGET: usize = 12_000;
pub const RECENT_COMMITS_LIMIT: usize = 20;
const DETAIL_CACHE_CAPACITY: usize = 12;
const OUTLINE_PREVIEW_MAX_CHARS: usize = 160;

#[derive(Debug, Clone)]
pub struct CachedSessionEntry {
    pub harness: HarnessKind,
    pub file_len: u64,
    pub mtime: Option<SystemTime>,
    pub summary: SessionSummary,
    pub turns: Vec<Turn>,
    pub codex_indexed: Option<codex::CodexIndexedSession>,
    pub loaded_steps: HashMap<String, TurnStepsPayload>,
    pub last_used_seq: u64,
}

#[derive(Debug, Default)]
pub struct SessionDetailCache {
    pub entries: HashMap<PathBuf, CachedSessionEntry>,
    pub git_roots: HashMap<String, Option<String>>,
    pub seq: u64,
}

impl SessionDetailCache {
    pub fn load_or_refresh(
        &mut self,
        harness: HarnessKind,
        path: &Path,
    ) -> Result<&mut CachedSessionEntry, String> {
        let (file_len, mtime) = if harness == HarnessKind::Cursor {
            if let Some((db_path, _sid)) = cursor::decode_molten_path(path) {
                let db_meta = std::fs::metadata(&db_path).map_err(|e| e.to_string())?;
                let wal_path = PathBuf::from(format!("{}-wal", db_path.to_string_lossy()));
                let wal_meta = std::fs::metadata(&wal_path).ok();
                let len = db_meta.len() + wal_meta.as_ref().map_or(0, |m| m.len());
                let mt = match (db_meta.modified().ok(), wal_meta.and_then(|m| m.modified().ok())) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                (len, mt)
            } else {
                let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
                (meta.len(), meta.modified().ok())
            }
        } else {
            let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
            (meta.len(), meta.modified().ok())
        };
        let key = path.to_path_buf();

        let exact_hit = self
            .entries
            .get(&key)
            .is_some_and(|e| e.harness == harness && e.file_len == file_len && e.mtime == mtime);

        if exact_hit {
            self.seq += 1;
            let seq = self.seq;
            let entry = self.entries.get_mut(&key).expect("checked exact_hit");
            entry.last_used_seq = seq;
            return Ok(entry);
        }

        // Fast incremental tail append for Codex rollouts when the file only grew.
        if harness == HarnessKind::Codex {
            let prev_indexed = self
                .entries
                .get(&key)
                .filter(|e| e.harness == HarnessKind::Codex)
                .and_then(|e| e.codex_indexed.as_ref())
                .filter(|idx| file_len >= idx.parsed_offset)
                .cloned();

            let indexed = codex::parse_codex_indexed_incremental(path, prev_indexed.as_ref())
                .map_err(|e| e.to_string())?;
            let summary = indexed.summary.clone();
            let turns = indexed.turns.clone();
            let mut loaded_steps = self
                .entries
                .get(&key)
                .map(|e| e.loaded_steps.clone())
                .unwrap_or_default();
            // Invalidate the last turn's cached lazy steps since new records may have appended to it.
            if let Some(last_turn) = turns.last() {
                loaded_steps.remove(&last_turn.id);
            }
            return Ok(self.insert_entry(
                key,
                CachedSessionEntry {
                    harness,
                    file_len,
                    mtime,
                    summary,
                    turns,
                    codex_indexed: Some(indexed),
                    loaded_steps,
                    last_used_seq: 0,
                },
            ));
        }

        let (summary, turns) = match harness {
            HarnessKind::Claude => claude::parse_claude_session(path),
            HarnessKind::Antigravity => antigravity::parse_antigravity_session(path),
            HarnessKind::Cursor => cursor::parse_cursor_session(path),
            HarnessKind::Codex => unreachable!(),
        }
        .map_err(|e| e.to_string())?;

        Ok(self.insert_entry(
            key,
            CachedSessionEntry {
                harness,
                file_len,
                mtime,
                summary,
                turns,
                codex_indexed: None,
                loaded_steps: HashMap::new(),
                last_used_seq: 0,
            },
        ))
    }

    fn insert_entry(
        &mut self,
        key: PathBuf,
        mut entry: CachedSessionEntry,
    ) -> &mut CachedSessionEntry {
        if !self.entries.contains_key(&key) && self.entries.len() >= DETAIL_CACHE_CAPACITY {
            if let Some(evict_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_used_seq)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&evict_key);
            }
        }
        self.seq += 1;
        entry.last_used_seq = self.seq;
        self.entries.insert(key.clone(), entry);
        self.entries.get_mut(&key).expect("just inserted")
    }

    pub fn cached_git_root(&mut self, cwd: &str) -> Option<String> {
        if cwd.is_empty() {
            return None;
        }
        if let Some(cached) = self.git_roots.get(cwd) {
            return cached.clone();
        }
        let detected = git::detect_repo_root(Path::new(cwd))
            .map(|p| p.to_string_lossy().into_owned());
        self.git_roots.insert(cwd.to_string(), detected.clone());
        detected
    }
}

pub(crate) fn strip_turn_steps_for_window(turn: &Turn) -> Turn {
    let thinking_count = turn
        .thinking_count
        .max(usize::from(turn.thinking.is_some()));
    let tool_call_count = turn.tool_call_count.max(turn.tool_calls.len());
    let has_steps = thinking_count > 0 || tool_call_count > 0;
    if !has_steps {
        return turn.clone();
    }

    let text_blocks: Vec<AssistantBlock> = turn
        .assistant_blocks
        .iter()
        .filter(|b| matches!(b, AssistantBlock::Text { .. }))
        .cloned()
        .collect();

    Turn {
        assistant_blocks: text_blocks,
        thinking: None,
        tool_calls: Vec::new(),
        thinking_count,
        tool_call_count,
        steps_lazy: true,
        ..turn.clone()
    }
}

pub(crate) fn build_session_window(
    cache: &mut SessionDetailCache,
    store: &Store,
    harness: HarnessKind,
    path: &Path,
    end_exclusive: Option<usize>,
    limit: usize,
    focus_turn_index: Option<usize>,
) -> Result<SessionWindow, String> {
    let (mut summary, total_turns, window_start, window_end, outline, turns) = {
        let entry = cache.load_or_refresh(harness, path)?;
        let total = entry.turns.len();
        let eff_limit = limit.clamp(1, 200);

        let (window_start, window_end) = if total == 0 {
            (0, 0)
        } else if let Some(focus_1based) = focus_turn_index {
            let pos = entry
                .turns
                .iter()
                .position(|t| t.index == focus_1based)
                .unwrap_or_else(|| total.saturating_sub(1));
            let half = eff_limit / 2;
            let end = (pos + eff_limit - half).min(total);
            let start = end.saturating_sub(eff_limit);
            (start, end)
        } else if let Some(end_req) = end_exclusive {
            let end = end_req.min(total);
            let start = end.saturating_sub(eff_limit);
            (start, end)
        } else {
            let end = total;
            let start = end.saturating_sub(eff_limit);
            (start, end)
        };

        let outline: Vec<TurnOutlineItem> = entry
            .turns
            .iter()
            .map(|t| TurnOutlineItem {
                id: t.id.clone(),
                index: t.index,
                user_text: truncate_chars(&t.user_text, OUTLINE_PREVIEW_MAX_CHARS),
                headings: t.headings.clone(),
                timestamp: t.timestamp.clone(),
                last_context_tokens: t.last_context_tokens,
                last_cache_read_tokens: t.last_cache_read_tokens,
                total_output_tokens: t.total_output_tokens,
                is_before_compaction: t.is_before_compaction,
                is_truncated: t.is_truncated,
                native_anchor_id: t.native_anchor_id.clone(),
                thinking_count: t.thinking_count.max(usize::from(t.thinking.is_some())),
                tool_call_count: t.tool_call_count.max(t.tool_calls.len()),
            })
            .collect();

        let turns: Vec<Turn> = entry.turns[window_start..window_end]
            .iter()
            .map(strip_turn_steps_for_window)
            .collect();

        (
            entry.summary.clone(),
            total,
            window_start,
            window_end,
            outline,
            turns,
        )
    };

    enrich_summaries(store, std::slice::from_mut(&mut summary));
    let git_repo_root = cache.cached_git_root(&summary.cwd);

    Ok(SessionWindow {
        summary,
        total_turns,
        window_start,
        window_end,
        has_earlier: window_start > 0,
        has_later: window_end < total_turns,
        outline,
        turns,
        is_git_repo: git_repo_root.is_some(),
        git_repo_root,
    })
}

pub(crate) fn load_turn_steps_cached(
    cache: &mut SessionDetailCache,
    harness: HarnessKind,
    path: &Path,
    turn_id: &str,
) -> Result<TurnStepsPayload, String> {
    let entry = cache.load_or_refresh(harness, path)?;
    if let Some(cached) = entry.loaded_steps.get(turn_id) {
        return Ok(cached.clone());
    }

    let Some(turn_pos) = entry.turns.iter().position(|t| t.id == turn_id) else {
        return Ok(TurnStepsPayload {
            turn_id: turn_id.to_string(),
            thinkings: Vec::new(),
            tool_calls: Vec::new(),
        });
    };

    let payload = if let Some(indexed) = entry.codex_indexed.as_ref().filter(|i| i.steps_lazy) {
        let (byte_start, byte_end) = indexed
            .turn_byte_ranges
            .get(turn_pos)
            .copied()
            .unwrap_or((0, 0));
        codex::parse_codex_turn_steps(path, turn_id, byte_start, byte_end)
            .map_err(|e| e.to_string())?
    } else {
        let turn = &entry.turns[turn_pos];
        let mut thinkings: Vec<String> = turn
            .assistant_blocks
            .iter()
            .filter_map(|b| match b {
                AssistantBlock::Thinking { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        if thinkings.is_empty() {
            if let Some(t) = turn.thinking.as_ref().filter(|s| !s.is_empty()) {
                thinkings.push(t.clone());
            }
        }
        TurnStepsPayload {
            turn_id: turn_id.to_string(),
            thinkings,
            tool_calls: turn.tool_calls.clone(),
        }
    };

    entry.loaded_steps.insert(turn_id.to_string(), payload.clone());
    Ok(payload)
}

#[derive(Debug, Default, Clone)]
pub struct OverlayState {
    pub summoned_app: Option<FrontmostApp>,
    pub summoned_session_id: Option<String>,
    pub summoned_session: Option<SessionSummary>,
    pub session_match_exact: bool,
    pub current_hotkey: Option<String>,
    pub last_shown_at: Option<std::time::Instant>,
    pub has_positioned: bool,
}

pub struct AppState {
    pub store: Arc<Store>,
    pub watch_roots: WatchRoots,
    pub worktrees_root: PathBuf,
    pub driver: Arc<dyn PlatformDriver>,
    pub overlay: Arc<Mutex<OverlayState>>,
    pub sessions_cache: Arc<Mutex<Vec<SessionSummary>>>,
    pub summary_by_path: Arc<Mutex<HashMap<PathBuf, (SystemTime, SessionSummary)>>>,
    pub detail_cache: Arc<Mutex<SessionDetailCache>>,
    pub initial_scan_done: Arc<Mutex<bool>>,
    pub staged_update: Arc<Mutex<Option<StagedUpdate>>>,
}

pub(crate) fn sort_summaries(summaries: &mut [SessionSummary]) {
    summaries.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });
}

pub(crate) fn upsert_session_cache_entry(
    cache: &Mutex<Vec<SessionSummary>>,
    summary: SessionSummary,
) {
    if let Ok(mut guard) = cache.lock() {
        if let Some(existing) = guard
            .iter_mut()
            .find(|s| s.id == summary.id && s.harness == summary.harness)
        {
            *existing = summary;
        } else {
            guard.push(summary);
        }
        sort_summaries(&mut guard);
    }
}

pub(crate) fn merge_sessions_cache(
    cache: &Mutex<Vec<SessionSummary>>,
    scanned: Vec<SessionSummary>,
) {
    if let Ok(mut guard) = cache.lock() {
        for incoming in scanned {
            match guard
                .iter_mut()
                .find(|s| s.id == incoming.id && s.harness == incoming.harness)
            {
                Some(existing) if existing.updated_at >= incoming.updated_at => {}
                Some(existing) => *existing = incoming,
                None => guard.push(incoming),
            }
        }
        sort_summaries(&mut guard);
    }
}

pub(crate) fn parse_session_summary(harness: HarnessKind, path: &Path) -> Option<SessionSummary> {
    crate::adapters::parse_summary_fast(harness, path).ok()
}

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

fn enrich_summaries(store: &Store, summaries: &mut [SessionSummary]) {
    enrich_summaries_with_roots(store, summaries, None, None, None, None);
}

pub(crate) fn enrich_summaries_with_roots(
    store: &Store,
    summaries: &mut [SessionSummary],
    codex_sessions_root: Option<&Path>,
    antigravity_brain_root: Option<&Path>,
    antigravity_cli_brain_root: Option<&Path>,
    cursor_user_dir: Option<&Path>,
) {
    let codex_titles = if summaries.iter().any(|s| s.harness == HarnessKind::Codex) {
        codex_sessions_root
            .map(codex::load_codex_metadata_titles)
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let agy_meta = if summaries
        .iter()
        .any(|s| s.harness == HarnessKind::Antigravity)
    {
        let mut roots = Vec::new();
        if let Some(root) = antigravity_brain_root {
            roots.push(root);
        }
        if let Some(root) = antigravity_cli_brain_root {
            roots.push(root);
        }
        antigravity::load_antigravity_metadata_for_brains(&roots)
    } else {
        HashMap::new()
    };

    let cursor_meta = if summaries.iter().any(|s| s.harness == HarnessKind::Cursor) {
        cursor_user_dir
            .map(cursor::load_cursor_metadata)
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let edge_map: HashMap<String, BranchEdge> = store
        .list_branch_edges()
        .unwrap_or_default()
        .into_iter()
        .map(|edge| (edge.child_session_id.clone(), edge))
        .collect();

    let worktree_map: HashMap<String, String> = store
        .list_worktrees()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|wt| wt.session_id.map(|sid| (sid, wt.path)))
        .collect();

    let dismissed_branches = store.list_dismissed_branch_ids().unwrap_or_default();

    for summary in summaries {
        if dismissed_branches.contains(&summary.id) {
            summary.branch_parent_id = None;
            summary.branch_label = None;
        }
        if summary.harness == HarnessKind::Codex {
            if let Some(meta_title) = codex_titles.get(&summary.id) {
                if !meta_title.is_empty() {
                    summary.title = meta_title.clone();
                }
            }
        } else if summary.harness == HarnessKind::Antigravity {
            if let Some(meta) = agy_meta.get(&summary.id) {
                if let Some(ref title) = meta.title {
                    if !title.is_empty() {
                        summary.title = title.clone();
                    }
                }
                if summary.cwd.is_empty() {
                    if let Some(ref cwd) = meta.cwd {
                        summary.cwd = cwd.clone();
                    }
                }
            }
        } else if summary.harness == HarnessKind::Cursor {
            if let Some(meta) = cursor_meta.get(&summary.id) {
                if let Some(ref title) = meta.title {
                    if !title.is_empty() {
                        summary.title = title.clone();
                    }
                }
                if summary.cwd.is_empty() {
                    if let Some(ref cwd) = meta.cwd {
                        summary.cwd = cwd.clone();
                    }
                }
                if let Some(ref ts) = meta.updated_at {
                    if ts.as_str() > summary.updated_at.as_str() {
                        summary.updated_at = ts.clone();
                    }
                }
            }
        }
        if let Some(edge) = edge_map.get(&summary.id) {
            summary.branch_parent_id = Some(edge.parent_session_id.clone());
            summary.branch_label = Some(edge.label.clone());
            if edge.worktree_path.is_some() {
                summary.worktree_path = edge.worktree_path.clone();
            }
        }
        if summary.worktree_path.is_none() {
            if let Some(wt_path) = worktree_map.get(&summary.id) {
                summary.worktree_path = Some(wt_path.clone());
            }
        }
    }
}

pub(crate) fn execute_dispatch_feedback(
    store: &Store,
    driver: &dyn PlatformDriver,
    req: DispatchRequest,
    annotation_ids: &[String],
    on_before_switch: impl FnOnce(),
) -> Result<DispatchResult, String> {
    let mut result = macos::dispatch_feedback_with_hook(driver, req, on_before_switch);
    if result.status == DispatchStatus::Sent {
        let batch_id = Uuid::new_v4().to_string();
        let sent_at = Utc::now().to_rfc3339();
        store
            .mark_annotations_sent(annotation_ids, &batch_id, &sent_at)
            .map_err(|e| e.to_string())?;
        result.batch_id = Some(batch_id);
    }
    Ok(result)
}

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

pub(crate) fn ensure_initial_scan(
    watch_roots: &WatchRoots,
    sessions_cache: &Mutex<Vec<SessionSummary>>,
    initial_scan_done: &Mutex<bool>,
) {
    let mut done = initial_scan_done
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !*done {
        let scanned = SessionIndexer::scan_all(watch_roots);
        merge_sessions_cache(sessions_cache, scanned);
        *done = true;
    }
}

pub(crate) fn list_sessions_from_cache(
    store: &Store,
    watch_roots: &WatchRoots,
    sessions_cache: &Mutex<Vec<SessionSummary>>,
    initial_scan_done: &Mutex<bool>,
) -> Vec<SessionSummary> {
    ensure_initial_scan(watch_roots, sessions_cache, initial_scan_done);
    let dismissed_ids = store.list_dismissed_branch_ids().unwrap_or_default();
    let mut summaries = sessions_cache
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();
    if !dismissed_ids.is_empty() {
        summaries.retain(|s| !dismissed_ids.contains(&s.id));
    }
    enrich_summaries_with_roots(
        store,
        &mut summaries,
        Some(&watch_roots.codex_sessions),
        Some(&watch_roots.antigravity_brain),
        Some(&watch_roots.antigravity_cli_brain),
        Some(&watch_roots.cursor_user_dir),
    );
    summaries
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
pub async fn list_sessions(state: State<'_, AppState>) -> Result<Vec<SessionSummary>, String> {
    let store = Arc::clone(&state.store);
    let watch_roots = state.watch_roots.clone();
    let sessions_cache = Arc::clone(&state.sessions_cache);
    let initial_scan_done = Arc::clone(&state.initial_scan_done);
    tauri::async_runtime::spawn_blocking(move || {
        list_sessions_from_cache(&store, &watch_roots, &sessions_cache, &initial_scan_done)
    })
    .await
    .map_err(|e| format!("list_sessions task failed: {e}"))
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn list_sessions_page(
    harness: Option<HarnessKind>,
    offset: usize,
    limit: usize,
    search: Option<String>,
    state: State<'_, AppState>,
) -> Result<SessionPage, String> {
    let store = Arc::clone(&state.store);
    let watch_roots = state.watch_roots.clone();
    let sessions_cache = Arc::clone(&state.sessions_cache);
    let summary_by_path = Arc::clone(&state.summary_by_path);
    tauri::async_runtime::spawn_blocking(move || {
        let dismissed_ids = store.list_dismissed_branch_ids().unwrap_or_default();
        let mut path_cache = summary_by_path
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut page = SessionIndexer::scan_page_excluding(
            &watch_roots,
            harness,
            offset,
            limit,
            search.as_deref(),
            &dismissed_ids,
            &mut path_cache,
        );
        drop(path_cache);
        enrich_summaries_with_roots(
            &store,
            &mut page.sessions,
            Some(&watch_roots.codex_sessions),
            Some(&watch_roots.antigravity_brain),
            Some(&watch_roots.antigravity_cli_brain),
            Some(&watch_roots.cursor_user_dir),
        );
        if !page.sessions.is_empty() {
            merge_sessions_cache(&sessions_cache, page.sessions.clone());
        }
        page
    })
    .await
    .map_err(|e| format!("list_sessions_page task failed: {e}"))
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn get_session_detail(
    harness: HarnessKind,
    file_path: String,
    state: State<'_, AppState>,
) -> Result<SessionDetail, String> {
    let store = Arc::clone(&state.store);
    let detail_cache = Arc::clone(&state.detail_cache);
    let watch_roots_codex = state.watch_roots.codex_sessions.clone();
    let watch_roots_agy = state.watch_roots.antigravity_brain.clone();
    let watch_roots_agy_cli = state.watch_roots.antigravity_cli_brain.clone();
    let watch_roots_cursor = state.watch_roots.cursor_user_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = Path::new(&file_path);
        let mut cache = detail_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (mut summary, turns) = {
            let entry = cache.load_or_refresh(harness, path)?;
            (entry.summary.clone(), entry.turns.clone())
        };
        enrich_summaries_with_roots(
            &store,
            std::slice::from_mut(&mut summary),
            Some(&watch_roots_codex),
            Some(&watch_roots_agy),
            Some(&watch_roots_agy_cli),
            Some(&watch_roots_cursor),
        );
        if summary.harness == HarnessKind::Cursor && summary.last_context_tokens.is_none() {
            summary.last_context_tokens =
                cursor::load_cursor_context_tokens(&watch_roots_cursor, &summary.id);
        }
        let git_repo_root = cache.cached_git_root(&summary.cwd);
        drop(cache);

        Ok(SessionDetail {
            summary,
            turns,
            is_git_repo: git_repo_root.is_some(),
            git_repo_root,
        })
    })
    .await
    .map_err(|e| format!("get_session_detail task failed: {e}"))?
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn get_session_window(
    harness: HarnessKind,
    file_path: String,
    end_exclusive: Option<usize>,
    limit: usize,
    focus_turn_index: Option<usize>,
    state: State<'_, AppState>,
) -> Result<SessionWindow, String> {
    let store = Arc::clone(&state.store);
    let detail_cache = Arc::clone(&state.detail_cache);
    let watch_roots_codex = state.watch_roots.codex_sessions.clone();
    let watch_roots_agy = state.watch_roots.antigravity_brain.clone();
    let watch_roots_agy_cli = state.watch_roots.antigravity_cli_brain.clone();
    let watch_roots_cursor = state.watch_roots.cursor_user_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = Path::new(&file_path);
        let mut cache = detail_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut win = build_session_window(
            &mut cache,
            &store,
            harness,
            path,
            end_exclusive,
            limit,
            focus_turn_index,
        )?;
        enrich_summaries_with_roots(
            &store,
            std::slice::from_mut(&mut win.summary),
            Some(&watch_roots_codex),
            Some(&watch_roots_agy),
            Some(&watch_roots_agy_cli),
            Some(&watch_roots_cursor),
        );
        if win.summary.harness == HarnessKind::Cursor && win.summary.last_context_tokens.is_none() {
            win.summary.last_context_tokens =
                cursor::load_cursor_context_tokens(&watch_roots_cursor, &win.summary.id);
        }
        if win.git_repo_root.is_none() && !win.summary.cwd.is_empty() {
            win.git_repo_root = cache.cached_git_root(&win.summary.cwd);
            win.is_git_repo = win.git_repo_root.is_some();
        }
        Ok(win)
    })
    .await
    .map_err(|e| format!("get_session_window task failed: {e}"))?
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn get_turn_steps(
    harness: HarnessKind,
    file_path: String,
    turn_id: String,
    state: State<'_, AppState>,
) -> Result<TurnStepsPayload, String> {
    let detail_cache = Arc::clone(&state.detail_cache);
    tauri::async_runtime::spawn_blocking(move || {
        let path = Path::new(&file_path);
        let mut cache = detail_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        load_turn_steps_cached(&mut cache, harness, path, &turn_id)
    })
    .await
    .map_err(|e| format!("get_turn_steps task failed: {e}"))?
}

const MAX_LOCAL_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub(crate) fn read_local_image_sync(raw_path: &str) -> Result<Option<String>, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.starts_with("data:image/") {
        return Ok(Some(trimmed.to_string()));
    }
    let clean_path = trimmed
        .strip_prefix("file://")
        .unwrap_or(trimmed)
        .replace("%20", " ");
    let path = Path::new(&clean_path);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let mime = match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("svg") => "image/svg+xml",
        _ => return Err("Unsupported image file type.".to_string()),
    };

    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(None);
    };
    if !meta.is_file() {
        return Ok(None);
    }
    if meta.len() > MAX_LOCAL_IMAGE_BYTES {
        return Err("Image exceeds 10 MiB limit.".to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Failed to read image: {e}"))?;
    let encoded = encode_base64(&bytes);
    Ok(Some(format!("data:{mime};base64,{encoded}")))
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn read_local_image(path: String) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || read_local_image_sync(&path))
        .await
        .map_err(|e| format!("read_local_image task failed: {e}"))?
}

const MAX_LOCAL_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn detect_language_from_path(path: &Path) -> (&'static str, bool) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("md" | "markdown" | "mdx") => ("markdown", true),
        Some("ts") => ("typescript", false),
        Some("tsx") => ("tsx", false),
        Some("js" | "mjs" | "cjs") => ("javascript", false),
        Some("jsx") => ("jsx", false),
        Some("rs") => ("rust", false),
        Some("py") => ("python", false),
        Some("go") => ("go", false),
        Some("json" | "jsonc") => ("json", false),
        Some("yaml" | "yml") => ("yaml", false),
        Some("toml") => ("toml", false),
        Some("css" | "scss" | "less") => ("css", false),
        Some("html" | "htm" | "xml" | "svg") => ("xml", false),
        Some("sh" | "bash" | "zsh") => ("bash", false),
        Some("sql") => ("sql", false),
        Some("java") => ("java", false),
        Some("kt" | "kts") => ("kotlin", false),
        Some("swift") => ("swift", false),
        Some("c" | "h") => ("c", false),
        Some("cc" | "cpp" | "cxx" | "hpp") => ("cpp", false),
        Some("rb") => ("ruby", false),
        Some("php") => ("php", false),
        _ => ("plaintext", false),
    }
}

pub(crate) fn read_local_file_sync(
    raw_path: &str,
    workspace_root: Option<&str>,
) -> Result<LocalFileContent, String> {
    let trimmed = raw_path.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return Err("File path is empty.".to_string());
    }
    // Strip optional `#L10-L20` fragment and `file://` scheme
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let without_scheme = without_fragment
        .strip_prefix("file://")
        .unwrap_or(without_fragment);
    let decoded = percent_decode_path(without_scheme);

    let candidate = PathBuf::from(&decoded);
    let resolved = if candidate.is_absolute() {
        candidate
    } else if let Some(root) = workspace_root.filter(|r| !r.trim().is_empty()) {
        Path::new(root).join(&candidate)
    } else {
        candidate
    };

    let meta = std::fs::metadata(&resolved)
        .map_err(|_| format!("File not found: {}", resolved.display()))?;
    if !meta.is_file() {
        return Err(format!("Path is not a file: {}", resolved.display()));
    }
    if meta.len() > MAX_LOCAL_FILE_BYTES {
        return Err("File exceeds 2 MiB preview limit.".to_string());
    }

    let bytes = std::fs::read(&resolved).map_err(|e| format!("Failed to read file: {e}"))?;
    if bytes.iter().take(8192).any(|&b| b == 0) {
        return Err("Binary files cannot be previewed in text editor.".to_string());
    }
    let content = String::from_utf8_lossy(&bytes).into_owned();
    let line_count = if content.is_empty() {
        0
    } else {
        content.lines().count()
    };

    let canonical_str = std::fs::canonicalize(&resolved)
        .unwrap_or(resolved.clone())
        .to_string_lossy()
        .into_owned();
    let cwd_str = workspace_root.unwrap_or("");
    let display_path = crate::adapters::make_display_path(&canonical_str, cwd_str);
    let file_name = resolved
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&display_path)
        .to_string();
    let (language, is_markdown) = detect_language_from_path(&resolved);

    // Best-effort git diff against HEAD for quick inline review
    let git_diff = resolved.parent().and_then(|parent| {
        let repo_root = git::detect_repo_root(parent)?;
        let out = std::process::Command::new("git")
            .args(["-C", &repo_root.to_string_lossy(), "diff", "HEAD", "--"])
            .arg(&resolved)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        if text.trim().is_empty() || text.len() > 512 * 1024 {
            None
        } else {
            Some(text)
        }
    });

    Ok(LocalFileContent {
        path: canonical_str,
        display_path,
        file_name,
        language: language.to_string(),
        is_markdown,
        content,
        line_count,
        git_diff,
    })
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn read_local_file_cmd(
    path: String,
    workspace_root: Option<String>,
) -> Result<LocalFileContent, String> {
    tauri::async_runtime::spawn_blocking(move || {
        read_local_file_sync(&path, workspace_root.as_deref())
    })
    .await
    .map_err(|e| format!("read_local_file task failed: {e}"))?
}

pub(crate) fn validate_external_http_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    let lc = trimmed.to_ascii_lowercase();
    if !(lc.starts_with("http://") || lc.starts_with("https://")) {
        return Err("Only http:// and https:// URLs can be opened in external browser.".to_string());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Invalid control character in URL.".to_string());
    }
    Ok(trimmed.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn open_external_url_cmd(url: String) -> Result<(), String> {
    let safe_url = validate_external_http_url(&url)?;
    let status = std::process::Command::new("open")
        .arg(&safe_url)
        .status()
        .map_err(|e| format!("Failed to open browser: {e}"))?;
    if !status.success() {
        return Err(format!("open exited with status {status}"));
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn list_annotations(
    session_id: String,
    include_sent: bool,
    state: State<'_, AppState>,
) -> Result<Vec<Annotation>, String> {
    state
        .store
        .list_annotations(&session_id, include_sent)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn save_annotation(ann: Annotation, state: State<'_, AppState>) -> Result<(), String> {
    state
        .store
        .upsert_annotation(&ann)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn delete_annotation(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.store.delete_annotation(&id).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn list_bookmarks(
    session_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<Bookmark>, String> {
    state
        .store
        .list_bookmarks(&session_id)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn save_bookmark(bookmark: Bookmark, state: State<'_, AppState>) -> Result<(), String> {
    state
        .store
        .upsert_bookmark(&bookmark)
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn delete_bookmark(id: String, state: State<'_, AppState>) -> Result<(), String> {
    state.store.delete_bookmark(&id).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn set_locked_session_cmd(
    session_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .store
        .set_locked_session_id(session_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn start_window_drag_cmd(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let draggable = state
        .store
        .get_preferences()
        .map(|p| p.window_draggable)
        .unwrap_or(true);
    if !draggable {
        return Ok(());
    }
    window.start_dragging().map_err(|e| e.to_string())
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn dispatch_feedback_cmd(
    session_id: String,
    annotation_ids: Vec<String>,
    formatted_text: String,
    auto_enter: bool,
    force_paste: bool,
    harness: Option<HarnessKind>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DispatchResult, String> {
    let (raw_summoned_app, raw_summoned_session_id) = {
        let overlay = state.overlay.lock().map_err(|_| "overlay mutex poisoned")?;
        (
            overlay.summoned_app.clone(),
            overlay.summoned_session_id.clone(),
        )
    };

    let viewed_harness = harness.or_else(|| {
        state
            .sessions_cache
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .iter()
                    .find(|s| s.id == session_id)
                    .map(|s| s.harness)
            })
    });

    let default_terminal = state
        .store
        .get_preferences()
        .map(|p| TerminalApp::from_pref(&p.default_terminal))
        .unwrap_or(TerminalApp::Ghostty);

    let (summoned_app, summoned_session_id) = macos::resolve_dispatch_target_with_terminal(
        viewed_harness,
        raw_summoned_app,
        raw_summoned_session_id,
        &session_id,
        default_terminal,
    );

    let req = DispatchRequest {
        viewed_session_id: session_id,
        summoned_session_id,
        summoned_app,
        formatted_text,
        auto_enter,
        force_paste,
    };

    let store = Arc::clone(&state.store);
    let driver = Arc::clone(&state.driver);
    tauri::async_runtime::spawn_blocking(move || {
        execute_dispatch_feedback(&store, driver.as_ref(), req, &annotation_ids, || {
            hide_main_window(&app);
        })
    })
    .await
    .map_err(|e| format!("dispatch_feedback_cmd task failed: {e}"))?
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

#[tauri::command(rename_all = "snake_case")]
pub fn get_preferences_cmd(state: State<'_, AppState>) -> Result<UserPreferences, String> {
    state.store.get_preferences().map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn save_preferences_cmd(
    prefs: UserPreferences,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let previous_hotkey = {
        let overlay = state.overlay.lock().map_err(|_| "overlay mutex poisoned")?;
        overlay.current_hotkey.clone()
    };

    if previous_hotkey.as_deref() != Some(prefs.hotkey.as_str()) {
        let new_shortcut = normalize_shortcut(&prefs.hotkey)?;
        let old_shortcut = previous_hotkey
            .as_deref()
            .and_then(|hk| normalize_shortcut(hk).ok());

        let manager = app.global_shortcut();
        if old_shortcut.as_ref() != Some(&new_shortcut) {
            manager
                .register(new_shortcut)
                .map_err(|e| format!("Failed to register hotkey '{}': {e}", prefs.hotkey))?;
            if let Some(old) = old_shortcut {
                let _ = manager.unregister(old);
            }
        }
    }

    state
        .store
        .save_preferences(&prefs)
        .map_err(|e| e.to_string())?;

    {
        let mut overlay = state.overlay.lock().map_err(|_| "overlay mutex poisoned")?;
        overlay.current_hotkey = Some(prefs.hotkey.clone());
    }

    #[cfg(target_os = "macos")]
    {
        let policy = if prefs.hide_dock_icon {
            tauri::ActivationPolicy::Accessory
        } else {
            tauri::ActivationPolicy::Regular
        };
        let _ = app.set_activation_policy(policy);
    }

    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_overlay_context(state: State<'_, AppState>) -> Result<OverlayContext, String> {
    let overlay = state.overlay.lock().map_err(|_| "overlay mutex poisoned")?;
    Ok(OverlayContext {
        summoned_app: overlay.summoned_app.clone(),
        summoned_session_id: overlay.summoned_session_id.clone(),
        summoned_session: overlay.summoned_session.clone(),
        session_match_exact: overlay.session_match_exact,
        accessibility_trusted: state.driver.is_accessibility_trusted(),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn hide_overlay_cmd(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let summoned_app = {
        let overlay = state.overlay.lock().map_err(|_| "overlay mutex poisoned")?;
        overlay.summoned_app.clone()
    };
    hide_main_window(&app);
    if let Some(target) = summoned_app {
        let _ = state.driver.activate_app(&target.bundle_id);
    }
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn open_accessibility_settings_cmd(state: State<'_, AppState>) -> Result<(), String> {
    state
        .driver
        .open_accessibility_settings()
        .map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn copy_to_clipboard_cmd(text: String, state: State<'_, AppState>) -> Result<(), String> {
    state.driver.set_clipboard(&text).map_err(|e| e.to_string())
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_app_version_cmd() -> String {
    updater::current_app_version().to_string()
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn check_for_update_cmd() -> Result<UpdateCheckResult, String> {
    tauri::async_runtime::spawn_blocking(updater::check_for_update)
        .await
        .map_err(|e| format!("check_for_update task failed: {e}"))?
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn download_update_cmd(
    version: String,
    asset_name: String,
    asset_url: String,
    checksums_url: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UpdateDownloadResult, String> {
    let staged_slot = Arc::clone(&state.staged_update);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let verified_sha256 = checksums_url.is_some();
        let staged = updater::download_and_stage_update(
            &version,
            &asset_name,
            &asset_url,
            checksums_url.as_deref(),
        )?;
        let result = UpdateDownloadResult {
            version: staged.version.clone(),
            staged_app_path: staged.staged_app_path.to_string_lossy().into_owned(),
            target_app_path: staged.target_app_path.to_string_lossy().into_owned(),
            verified_sha256,
        };
        if let Ok(mut guard) = staged_slot.lock() {
            *guard = Some(staged);
        }
        Ok::<UpdateDownloadResult, String>(result)
    })
    .await
    .map_err(|e| format!("download_update task failed: {e}"))??;

    crate::set_tray_update_item_ready(&app, true);
    Ok(result)
}

#[tauri::command(rename_all = "snake_case")]
pub fn apply_update_and_restart_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let staged = state
        .staged_update
        .lock()
        .map_err(|_| "staged_update mutex poisoned".to_string())?
        .take()
        .ok_or_else(|| "No downloaded update is staged. Download an update first.".to_string())?;
    if let Err(err) = updater::spawn_apply_update_helper(&staged) {
        crate::set_tray_update_item_ready(&app, false);
        return Err(err);
    }
    app.exit(0);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub fn open_release_url_cmd(url: String) -> Result<(), String> {
    updater::open_release_url(&url)
}

#[tauri::command(async, rename_all = "snake_case")]
pub async fn run_update_in_terminal_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let driver = Arc::clone(&state.driver);
    let default_terminal = state
        .store
        .get_preferences()
        .map(|p| TerminalApp::from_pref(&p.default_terminal))
        .unwrap_or(TerminalApp::Ghostty);
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".to_string());
    tauri::async_runtime::spawn_blocking(move || {
        hide_main_window(&app);
        driver
            .spawn_terminal(default_terminal, &home, updater::INSTALL_COMMAND)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("run_update_in_terminal task failed: {e}"))?
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Mutex;

    use serde_json::json;
    use tempfile::tempdir;

    use super::*;
    use crate::macos::GHOSTTY_BUNDLE_ID;
    use crate::models::AnnotationStatus;

    #[derive(Default)]
    struct StubDriverState {
        trusted: bool,
        fail_clipboard: bool,
        clipboard: Vec<String>,
        activated: Vec<String>,
        pastes: Vec<bool>,
        cmd_n: usize,
        cmdlines: Vec<String>,
        ghostty_spawns: Vec<(String, String)>,
    }

    struct StubDriver {
        state: Mutex<StubDriverState>,
    }

    impl StubDriver {
        fn new(trusted: bool) -> Self {
            Self {
                state: Mutex::new(StubDriverState {
                    trusted,
                    ..StubDriverState::default()
                }),
            }
        }
    }

    impl PlatformDriver for StubDriver {
        fn frontmost_app(&self) -> Option<FrontmostApp> {
            None
        }
        fn is_accessibility_trusted(&self) -> bool {
            self.state.lock().unwrap().trusted
        }
        fn set_clipboard(&self, text: &str) -> macos::Result<()> {
            let mut st = self.state.lock().unwrap();
            if st.fail_clipboard {
                return Err(macos::MacOsError::CommandFailed {
                    program: "pbcopy".to_string(),
                    stderr: "simulated clipboard failure".to_string(),
                });
            }
            st.clipboard.push(text.to_string());
            Ok(())
        }
        fn activate_app(&self, bundle_id: &str) -> macos::Result<()> {
            self.state
                .lock()
                .unwrap()
                .activated
                .push(bundle_id.to_string());
            Ok(())
        }
        fn send_paste(&self, auto_enter: bool) -> macos::Result<()> {
            self.state.lock().unwrap().pastes.push(auto_enter);
            Ok(())
        }
        fn send_cmd_n(&self) -> macos::Result<()> {
            self.state.lock().unwrap().cmd_n += 1;
            Ok(())
        }
        fn list_running_cmdlines(&self) -> macos::Result<Vec<String>> {
            Ok(self.state.lock().unwrap().cmdlines.clone())
        }
        fn spawn_ghostty(&self, cwd: &str, command: &str) -> macos::Result<()> {
            self.state
                .lock()
                .unwrap()
                .ghostty_spawns
                .push((cwd.to_string(), command.to_string()));
            Ok(())
        }
        fn open_accessibility_settings(&self) -> macos::Result<()> {
            Ok(())
        }
        fn reveal_in_finder(&self, _path: &str) -> macos::Result<()> {
            Ok(())
        }
    }

    fn seed_annotation(store: &Store, id: &str, session_id: &str) {
        store
            .upsert_annotation(&Annotation {
                id: id.to_string(),
                session_id: session_id.to_string(),
                turn_id: "t1".to_string(),
                quote: "quoted".to_string(),
                prefix: "".to_string(),
                suffix: "".to_string(),
                start_offset: 0,
                end_offset: 6,
                body: "comment".to_string(),
                status: AnnotationStatus::Draft,
                batch_id: None,
                created_at: "2026-12-22T01:00:00Z".to_string(),
                sent_at: None,
            })
            .unwrap();
    }

    #[test]
    fn dispatch_keeps_draft_on_accessibility_missing_and_marks_sent_on_success() {
        let store = Store::open_in_memory().unwrap();
        seed_annotation(&store, "a1", "s1");

        let untrusted = StubDriver::new(false);
        let mut hid = false;
        let res = execute_dispatch_feedback(
            &store,
            &untrusted,
            DispatchRequest {
                viewed_session_id: "s1".to_string(),
                summoned_session_id: Some("s1".to_string()),
                summoned_app: Some(FrontmostApp {
                    bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                    pid: 1,
                    name: "Ghostty".to_string(),
                }),
                formatted_text: "feedback".to_string(),
                auto_enter: false,
                force_paste: false,
            },
            &["a1".to_string()],
            || hid = true,
        )
        .unwrap();
        assert!(!hid);
        assert!(untrusted.state.lock().unwrap().activated.is_empty());
        assert_eq!(res.status, DispatchStatus::AccessibilityMissing);
        assert!(res.copied_to_clipboard);
        assert!(res.batch_id.is_none());
        assert_eq!(store.list_annotations("s1", false).unwrap().len(), 1);

        let trusted = StubDriver::new(true);
        let mut hid_mismatch = false;
        let mismatch = execute_dispatch_feedback(
            &store,
            &trusted,
            DispatchRequest {
                viewed_session_id: "s2".to_string(),
                summoned_session_id: Some("s1".to_string()),
                summoned_app: Some(FrontmostApp {
                    bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                    pid: 1,
                    name: "Ghostty".to_string(),
                }),
                formatted_text: "feedback".to_string(),
                auto_enter: false,
                force_paste: false,
            },
            &["a1".to_string()],
            || hid_mismatch = true,
        )
        .unwrap();
        assert!(!hid_mismatch);
        assert_eq!(mismatch.status, DispatchStatus::SessionMismatch);
        assert_eq!(store.list_annotations("s1", false).unwrap().len(), 1);

        let mut hid_sent = false;
        let sent = execute_dispatch_feedback(
            &store,
            &trusted,
            DispatchRequest {
                viewed_session_id: "s1".to_string(),
                summoned_session_id: Some("s1".to_string()),
                summoned_app: Some(FrontmostApp {
                    bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                    pid: 1,
                    name: "Ghostty".to_string(),
                }),
                formatted_text: "feedback".to_string(),
                auto_enter: false,
                force_paste: false,
            },
            &["a1".to_string()],
            || hid_sent = true,
        )
        .unwrap();
        assert!(hid_sent);
        assert_eq!(sent.status, DispatchStatus::Sent);
        assert!(sent.batch_id.is_some());
        assert!(store.list_annotations("s1", false).unwrap().is_empty());
    }

    #[test]
    fn return_to_branch_guards_duplicate_writers_and_handles_antigravity() {
        let driver = StubDriver::new(true);
        driver
            .state
            .lock()
            .unwrap()
            .cmdlines
            .push("/opt/homebrew/bin/claude --resume sess-live".to_string());

        let running = execute_return_to_branch(
            &driver,
            HarnessKind::Claude,
            "sess-live".to_string(),
            "/tmp/repo".to_string(),
            "Live".to_string(),
            || {},
        )
        .unwrap();
        assert!(running.already_running);
        assert_eq!(running.activated_app, "Ghostty");
        assert!(driver.state.lock().unwrap().ghostty_spawns.is_empty());
        assert_eq!(driver.state.lock().unwrap().activated, vec![GHOSTTY_BUNDLE_ID]);

        let launched = execute_return_to_branch(
            &driver,
            HarnessKind::Codex,
            "sess-idle".to_string(),
            "/tmp/repo".to_string(),
            "Idle".to_string(),
            || {},
        )
        .unwrap();
        assert!(!launched.already_running);
        assert_eq!(
            driver.state.lock().unwrap().ghostty_spawns,
            vec![("/tmp/repo".to_string(), "codex resume 'sess-idle'".to_string())]
        );

        let ag = execute_return_to_branch(
            &driver,
            HarnessKind::Antigravity,
            "conv-42".to_string(),
            "".to_string(),
            "Auth Plan".to_string(),
            || {},
        )
        .unwrap();
        assert!(!ag.already_running);
        assert_eq!(ag.activated_app, "Antigravity");
        assert_eq!(ag.copied_identifier.as_deref(), Some("Auth Plan (conv-42)"));
        assert_eq!(
            driver.state.lock().unwrap().clipboard,
            vec!["Auth Plan (conv-42)"]
        );
    }

    #[test]
    fn branch_session_copies_opening_prompt_and_enforces_antigravity_boundary() {
        let dir = tempdir().unwrap();
        let watch_roots = WatchRoots {
            claude_projects: dir.path().join("claude"),
            codex_sessions: dir.path().join("codex"),
            antigravity_brain: dir.path().join("agy"),
            ..WatchRoots::default()
        };
        let worktrees_root = dir.path().join("wt");
        let store = Store::open_in_memory().unwrap();
        let driver = StubDriver::new(true);

        // Seed a minimal Claude session JSONL.
        let claude_file = watch_roots.claude_projects.join("-tmp-r").join("orig.jsonl");
        fs::create_dir_all(claude_file.parent().unwrap()).unwrap();
        let claude_lines = [
            json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": null,
                "sessionId": "orig",
                "cwd": "/tmp/r",
                "timestamp": "2026-12-22T01:00:00Z",
                "message": { "role": "user", "content": "hi" }
            }),
            json!({
                "type": "assistant",
                "uuid": "a1",
                "parentUuid": "u1",
                "sessionId": "orig",
                "cwd": "/tmp/r",
                "timestamp": "2026-12-22T01:00:05Z",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": "hello" }] }
            }),
        ];
        fs::write(
            &claude_file,
            claude_lines
                .iter()
                .map(|v| serde_json::to_string(v).unwrap())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let launched = execute_branch_session(
            &store,
            &watch_roots,
            &worktrees_root,
            &driver,
            BranchRequest {
                harness: HarnessKind::Claude,
                source_session_id: "orig".to_string(),
                source_file_path: claude_file.to_string_lossy().into_owned(),
                source_cwd: "/tmp/r".to_string(),
                target_turn_id: "u1".to_string(),
                target_turn_index: 1,
                target_anchor_id: "a1".to_string(),
                label: "try-alt".to_string(),
                notes: "test branch".to_string(),
                excluded_turn_ids: Vec::new(),
                selected_turn_ids: Vec::new(),
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: Some("Explore option B".to_string()),
                is_latest_turn: true,
                open_in_new_window: true,
            },
            || {},
        )
        .unwrap();

        assert!(launched.opening_prompt_copied);
        assert!(launched.new_session_id.is_some());
        assert_eq!(store.list_branch_edges().unwrap().len(), 1);
        {
            let st = driver.state.lock().unwrap();
            assert_eq!(st.clipboard, vec!["Explore option B"]);
            assert!(st.pastes.is_empty(), "must never inject keystrokes into Ghostty");
            assert_eq!(st.ghostty_spawns.len(), 1);
        }

        // Antigravity must reject worktree isolation.
        let ag_file = watch_roots
            .antigravity_brain
            .join("conv-1")
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        fs::create_dir_all(ag_file.parent().unwrap()).unwrap();
        fs::write(
            &ag_file,
            [
                json!({"type": "USER_INPUT", "step_index": 0, "created_at": "2026-12-22T01:00:00Z", "content": "Q1"}),
                json!({"type": "PLANNER_RESPONSE", "step_index": 1, "created_at": "2026-12-22T01:00:01Z", "content": "A1"}),
                json!({"type": "USER_INPUT", "step_index": 2, "created_at": "2026-12-22T01:01:00Z", "content": "Q2"}),
                json!({"type": "PLANNER_RESPONSE", "step_index": 3, "created_at": "2026-12-22T01:01:01Z", "content": "A2"}),
            ]
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
                + "\n",
        )
        .unwrap();

        assert!(execute_branch_session(
            &store,
            &watch_roots,
            &worktrees_root,
            &driver,
            BranchRequest {
                harness: HarnessKind::Antigravity,
                source_session_id: "conv-1".to_string(),
                source_file_path: ag_file.to_string_lossy().into_owned(),
                source_cwd: "".to_string(),
                target_turn_id: "step-0".to_string(),
                target_turn_index: 1,
                target_anchor_id: "step-1".to_string(),
                label: "bad-wt".to_string(),
                notes: "".to_string(),
                excluded_turn_ids: Vec::new(),
                selected_turn_ids: vec!["step-0".to_string()],
                isolate_worktree: true,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: false,
                open_in_new_window: false,
            },
            || {},
        )
        .is_err());

        // Antigravity (even on latest turn) uses Context Handoff (same as Cursor, no /fork),
        // creates a pending link, and calls Cmd+N + Cmd+V (no auto-enter).
        let ag_handoff = execute_branch_session(
            &store,
            &watch_roots,
            &worktrees_root,
            &driver,
            BranchRequest {
                harness: HarnessKind::Antigravity,
                source_session_id: "conv-1".to_string(),
                source_file_path: ag_file.to_string_lossy().into_owned(),
                source_cwd: "".to_string(),
                target_turn_id: "step-2".to_string(),
                target_turn_index: 2,
                target_anchor_id: "step-3".to_string(),
                label: "agy-branch".to_string(),
                notes: "from latest turn".to_string(),
                excluded_turn_ids: Vec::new(),
                selected_turn_ids: vec!["step-0".to_string(), "step-2".to_string()],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: false,
            },
            || {},
        )
        .unwrap();
        assert!(ag_handoff.pending_link.is_some());
        assert!(ag_handoff.handoff_markdown.is_some());
        assert_eq!(store.list_pending_links().unwrap().len(), 1);
        let st = driver.state.lock().unwrap();
        assert_eq!(st.cmd_n, 1);
        assert_eq!(st.pastes, vec![false]);
    }

    #[test]
    fn branch_session_still_spawns_ghostty_when_opening_prompt_clipboard_fails() {
        let dir = tempdir().unwrap();
        let watch_roots = WatchRoots {
            claude_projects: dir.path().join("claude"),
            codex_sessions: dir.path().join("codex"),
            antigravity_brain: dir.path().join("agy"),
            ..WatchRoots::default()
        };
        let worktrees_root = dir.path().join("wt");
        let store = Store::open_in_memory().unwrap();
        let driver = StubDriver::new(true);
        driver.state.lock().unwrap().fail_clipboard = true;

        let claude_file = watch_roots.claude_projects.join("-tmp-r").join("orig.jsonl");
        fs::create_dir_all(claude_file.parent().unwrap()).unwrap();
        let lines = [
            json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": null,
                "sessionId": "orig",
                "cwd": "/tmp/r",
                "timestamp": "2026-12-22T01:00:00Z",
                "message": { "role": "user", "content": "hi" }
            }),
            json!({
                "type": "assistant",
                "uuid": "a1",
                "parentUuid": "u1",
                "sessionId": "orig",
                "cwd": "/tmp/r",
                "timestamp": "2026-12-22T01:00:05Z",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": "hello" }] }
            }),
        ];
        fs::write(
            &claude_file,
            lines
                .iter()
                .map(|v| serde_json::to_string(v).unwrap())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let launched = execute_branch_session(
            &store,
            &watch_roots,
            &worktrees_root,
            &driver,
            BranchRequest {
                harness: HarnessKind::Claude,
                source_session_id: "orig".to_string(),
                source_file_path: claude_file.to_string_lossy().into_owned(),
                source_cwd: "/tmp/r".to_string(),
                target_turn_id: "u1".to_string(),
                target_turn_index: 1,
                target_anchor_id: "a1".to_string(),
                label: "pbcopy-fail".to_string(),
                notes: "".to_string(),
                excluded_turn_ids: Vec::new(),
                selected_turn_ids: Vec::new(),
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: Some("Explore option C".to_string()),
                is_latest_turn: true,
                open_in_new_window: true,
            },
            || {},
        )
        .unwrap();

        assert!(!launched.opening_prompt_copied);
        assert!(launched.message.contains("failed to copy"));
        assert!(launched.new_session_id.is_some());
        assert_eq!(store.list_branch_edges().unwrap().len(), 1);
        assert_eq!(driver.state.lock().unwrap().ghostty_spawns.len(), 1);
    }

    #[test]
    fn sessions_cache_upsert_and_merge_keep_newest_first_without_clobbering() {
        let make = |id: &str, harness: HarnessKind, updated_at: &str| SessionSummary {
            id: id.to_string(),
            harness,
            title: format!("title-{updated_at}"),
            cwd: "/tmp".to_string(),
            file_path: format!("/tmp/{id}.jsonl"),
            updated_at: updated_at.to_string(),
            turn_count: 1,
            last_context_tokens: None,
            last_cache_read_tokens: None,
            branch_parent_id: None,
            branch_label: None,
            worktree_path: None,
        };

        let cache = Mutex::new(Vec::new());
        // Simulate watcher updating s1 before initial scan finishes.
        upsert_session_cache_entry(&cache, make("s1", HarnessKind::Claude, "2026-12-22T03:00:00Z"));
        merge_sessions_cache(
            &cache,
            vec![
                make("s1", HarnessKind::Claude, "2026-12-22T01:00:00Z"),
                make("s2", HarnessKind::Antigravity, "2026-12-22T02:00:00Z"),
            ],
        );

        let guard = cache.lock().unwrap();
        assert_eq!(guard.len(), 2);
        assert_eq!(guard[0].id, "s1");
        assert_eq!(guard[0].updated_at, "2026-12-22T03:00:00Z");
        assert_eq!(guard[1].id, "s2");
    }

    #[test]
    fn normalize_shortcut_parses_macos_modifier_names() {
        assert!(normalize_shortcut("Option+Space").is_ok());
        assert!(normalize_shortcut("Cmd+Shift+K").is_ok());
        assert!(normalize_shortcut("Ctrl+Alt+Space").is_ok());
        assert!(normalize_shortcut("").is_err());
        assert!(normalize_shortcut("Option++Space").is_err());
    }

    #[test]
    fn dispatch_and_antigravity_report_clipboard_failure_honestly_without_premature_hide() {
        let store = Store::open_in_memory().unwrap();
        seed_annotation(&store, "a-fail", "s1");

        let driver = StubDriver::new(true);
        driver.state.lock().unwrap().fail_clipboard = true;

        let mut hid_trusted = false;
        let dispatch_res = execute_dispatch_feedback(
            &store,
            &driver,
            DispatchRequest {
                viewed_session_id: "s1".to_string(),
                summoned_session_id: Some("s1".to_string()),
                summoned_app: Some(FrontmostApp {
                    bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                    pid: 1,
                    name: "Ghostty".to_string(),
                }),
                formatted_text: "feedback".to_string(),
                auto_enter: false,
                force_paste: false,
            },
            &["a-fail".to_string()],
            || hid_trusted = true,
        )
        .unwrap();
        assert!(!hid_trusted, "must not hide overlay when clipboard copy fails");
        assert_eq!(dispatch_res.status, DispatchStatus::CopiedOnly);
        assert!(!dispatch_res.copied_to_clipboard);
        assert!(dispatch_res.message.to_ascii_lowercase().contains("failed to copy"));
        assert_eq!(store.list_annotations("s1", false).unwrap().len(), 1);
        assert!(driver.state.lock().unwrap().activated.is_empty());

        let untrusted = StubDriver::new(false);
        untrusted.state.lock().unwrap().fail_clipboard = true;
        let mut hid_untrusted = false;
        let untrusted_res = execute_dispatch_feedback(
            &store,
            &untrusted,
            DispatchRequest {
                viewed_session_id: "s1".to_string(),
                summoned_session_id: Some("s1".to_string()),
                summoned_app: Some(FrontmostApp {
                    bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                    pid: 1,
                    name: "Ghostty".to_string(),
                }),
                formatted_text: "feedback".to_string(),
                auto_enter: false,
                force_paste: false,
            },
            &["a-fail".to_string()],
            || hid_untrusted = true,
        )
        .unwrap();
        assert!(!hid_untrusted, "must not hide overlay when untrusted clipboard copy fails");
        assert_eq!(untrusted_res.status, DispatchStatus::AccessibilityMissing);
        assert!(!untrusted_res.copied_to_clipboard);
        assert!(untrusted_res.message.to_ascii_lowercase().contains("failed to copy"));

        // Antigravity return_to_branch
        let return_res = execute_return_to_branch(
            &driver,
            HarnessKind::Antigravity,
            "conv-99".to_string(),
            "".to_string(),
            "Plan".to_string(),
            || {},
        )
        .unwrap();
        assert!(return_res.copied_identifier.is_none());
        assert!(return_res.message.to_ascii_lowercase().contains("failed to copy"));

        // Antigravity /fork and historical handoff
        let dir = tempdir().unwrap();
        let watch_roots = WatchRoots {
            claude_projects: dir.path().join("claude"),
            codex_sessions: dir.path().join("codex"),
            antigravity_brain: dir.path().join("agy"),
            ..WatchRoots::default()
        };
        let worktrees_root = dir.path().join("wt");
        let ag_file = watch_roots
            .antigravity_brain
            .join("conv-99")
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        fs::create_dir_all(ag_file.parent().unwrap()).unwrap();
        fs::write(
            &ag_file,
            [
                json!({"type": "USER_INPUT", "step_index": 0, "created_at": "2026-12-22T01:00:00Z", "content": "Q1"}),
                json!({"type": "PLANNER_RESPONSE", "step_index": 1, "created_at": "2026-12-22T01:00:01Z", "content": "A1"}),
            ]
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
                + "\n",
        )
        .unwrap();

        let fork_res = execute_branch_session(
            &store,
            &watch_roots,
            &worktrees_root,
            &driver,
            BranchRequest {
                harness: HarnessKind::Antigravity,
                source_session_id: "conv-99".to_string(),
                source_file_path: ag_file.to_string_lossy().into_owned(),
                source_cwd: "".to_string(),
                target_turn_id: "step-0".to_string(),
                target_turn_index: 1,
                target_anchor_id: "step-1".to_string(),
                label: "fork-fail".to_string(),
                notes: "".to_string(),
                excluded_turn_ids: Vec::new(),
                selected_turn_ids: vec!["step-0".to_string()],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: false,
            },
            || {},
        )
        .unwrap();
        assert!(!fork_res.opening_prompt_copied);
        assert!(fork_res.message.to_ascii_lowercase().contains("failed to copy"));

        let handoff_res = execute_branch_session(
            &store,
            &watch_roots,
            &worktrees_root,
            &driver,
            BranchRequest {
                harness: HarnessKind::Antigravity,
                source_session_id: "conv-99".to_string(),
                source_file_path: ag_file.to_string_lossy().into_owned(),
                source_cwd: "".to_string(),
                target_turn_id: "step-0".to_string(),
                target_turn_index: 1,
                target_anchor_id: "step-1".to_string(),
                label: "handoff-fail".to_string(),
                notes: "".to_string(),
                excluded_turn_ids: Vec::new(),
                selected_turn_ids: vec!["step-0".to_string()],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: Some("Start".to_string()),
                is_latest_turn: false,
                open_in_new_window: false,
            },
            || {},
        )
        .unwrap();
        assert!(!handoff_res.opening_prompt_copied);
        assert!(handoff_res.message.to_ascii_lowercase().contains("failed to copy"));
    }

    #[test]
    fn remove_worktree_clears_branch_edge_worktree_path_and_preserves_others() {
        let dir = tempdir().unwrap();
        let repo_root = dir.path().join("repo");
        let wt_root = dir.path().join("worktrees");
        fs::create_dir_all(&repo_root).unwrap();

        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo_root)
                .args(args)
                .output()
                .expect("run git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(&["init"]);
        run_git(&["config", "user.email", "test@example.com"]);
        run_git(&["config", "user.name", "Test"]);
        fs::write(repo_root.join("README.md"), "hello\n").unwrap();
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "init"]);

        let wt = git::create_isolated_worktree(
            &repo_root,
            &wt_root,
            "cleanup-test",
            WorktreeBase::CurrentWorkingTree,
        )
        .unwrap();

        let store = Store::open_in_memory().unwrap();
        store.upsert_worktree(&wt).unwrap();
        store
            .insert_branch_edge(&BranchEdge {
                child_session_id: "child-removed".to_string(),
                parent_session_id: "parent".to_string(),
                parent_turn_id: "t1".to_string(),
                parent_turn_index: 1,
                harness: HarnessKind::Claude,
                branch_kind: BranchKind::NativeFork,
                label: "cleanup-test".to_string(),
                notes: "".to_string(),
                worktree_path: Some(wt.path.clone()),
                git_base_ref: Some(wt.base_ref.clone()),
                created_at: "2026-12-22T01:00:00Z".to_string(),
            })
            .unwrap();
        store
            .insert_branch_edge(&BranchEdge {
                child_session_id: "child-other".to_string(),
                parent_session_id: "parent".to_string(),
                parent_turn_id: "t1".to_string(),
                parent_turn_index: 1,
                harness: HarnessKind::Claude,
                branch_kind: BranchKind::NativeFork,
                label: "other-wt".to_string(),
                notes: "".to_string(),
                worktree_path: Some("/tmp/other-wt".to_string()),
                git_base_ref: Some(wt.base_ref.clone()),
                created_at: "2026-12-22T01:01:00Z".to_string(),
            })
            .unwrap();

        execute_remove_worktree(&store, &repo_root, &wt.path, false).unwrap();

        assert!(store.list_worktrees().unwrap().is_empty());
        let edges = store.list_branch_edges().unwrap();
        let removed_edge = edges.iter().find(|e| e.child_session_id == "child-removed").unwrap();
        let other_edge = edges.iter().find(|e| e.child_session_id == "child-other").unwrap();
        assert!(removed_edge.worktree_path.is_none());
        assert_eq!(other_edge.worktree_path.as_deref(), Some("/tmp/other-wt"));
    }

    #[test]
    fn list_sessions_from_cache_scans_once_then_serves_enriched_cache() {
        let dir = tempdir().unwrap();
        let watch_roots = WatchRoots {
            claude_projects: dir.path().join("claude"),
            codex_sessions: dir.path().join("codex"),
            antigravity_brain: dir.path().join("agy"),
            ..WatchRoots::default()
        };
        let store = Store::open_in_memory().unwrap();
        let cache = Mutex::new(Vec::new());
        let initial_scan_done = Mutex::new(false);

        let claude_file = watch_roots.claude_projects.join("-tmp-r").join("s1.jsonl");
        fs::create_dir_all(claude_file.parent().unwrap()).unwrap();
        fs::write(
            &claude_file,
            [
                json!({
                    "type": "user",
                    "uuid": "u1",
                    "parentUuid": null,
                    "sessionId": "s1",
                    "cwd": "/tmp/r",
                    "timestamp": "2026-12-22T01:00:00Z",
                    "message": { "role": "user", "content": "hi" }
                }),
            ]
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
                + "\n",
        )
        .unwrap();

        let first = list_sessions_from_cache(&store, &watch_roots, &cache, &initial_scan_done);
        assert!(*initial_scan_done.lock().unwrap());
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, "s1");

        // Remove the file from disk; subsequent call should serve directly from cache.
        fs::remove_file(&claude_file).unwrap();
        store
            .insert_branch_edge(&BranchEdge {
                child_session_id: "s1".to_string(),
                parent_session_id: "parent".to_string(),
                parent_turn_id: "t1".to_string(),
                parent_turn_index: 1,
                harness: HarnessKind::Claude,
                branch_kind: BranchKind::NativeFork,
                label: "cached-label".to_string(),
                notes: "".to_string(),
                worktree_path: Some("/tmp/wt-1".to_string()),
                git_base_ref: None,
                created_at: "2026-12-22T01:01:00Z".to_string(),
            })
            .unwrap();

        let second = list_sessions_from_cache(&store, &watch_roots, &cache, &initial_scan_done);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].id, "s1");
        assert_eq!(second[0].branch_label.as_deref(), Some("cached-label"));
        assert_eq!(second[0].worktree_path.as_deref(), Some("/tmp/wt-1"));
    }

    #[test]
    fn session_window_defaults_to_latest_turns_supports_earlier_focus_incremental_and_lazy_steps() {
        let dir = tempdir().unwrap();
        let store = Store::open(&dir.path().join("state.db")).unwrap();
        let rollout_path = dir.path().join("rollout-large.jsonl");

        // Build a >1 MiB Codex rollout (25 turns) with large encrypted reasoning & tool outputs
        // to trigger lazy_steps mode, byte-range seek step loading, and incremental tail append.
        let mut content = String::new();
        content.push_str(
            &serde_json::to_string(&json!({
                "timestamp": "2026-12-22T00:00:00Z",
                "type": "session_meta",
                "payload": { "id": "codex-big", "cwd": "/tmp/codex-big" }
            }))
            .unwrap(),
        );
        content.push('\n');

        let huge_encrypted = "E".repeat(45_000);
        let huge_output = "O".repeat(20_000);
        for i in 1..=25usize {
            let ts = format!("2026-12-22T00:{:02}:00Z", i);
            for rec in [
                json!({
                    "timestamp": ts,
                    "type": "turn_context",
                    "payload": { "turn_id": format!("t-{i}"), "cwd": "/tmp/codex-big" }
                }),
                json!({
                    "timestamp": ts,
                    "type": "response_item",
                    "payload": {
                        "type": "message",
                        "role": "user",
                        "content": [{ "type": "input_text", "text": format!("User question #{i}") }]
                    }
                }),
                json!({
                    "timestamp": ts,
                    "type": "response_item",
                    "payload": {
                        "type": "reasoning",
                        "summary": [{ "type": "summary_text", "text": format!("Thinking for turn {i}") }],
                        "encrypted_content": huge_encrypted
                    }
                }),
                json!({
                    "timestamp": ts,
                    "type": "response_item",
                    "payload": {
                        "type": "custom_tool_call",
                        "call_id": format!("call-{i}"),
                        "name": "shell",
                        "input": { "command": format!("echo turn-{i}") }
                    }
                }),
                json!({
                    "timestamp": ts,
                    "type": "response_item",
                    "payload": {
                        "type": "custom_tool_call_output",
                        "call_id": format!("call-{i}"),
                        "output": { "output": format!("ok-{i} {huge_output}"), "metadata": { "exit_code": 0 } }
                    }
                }),
                json!({
                    "timestamp": ts,
                    "type": "response_item",
                    "payload": {
                        "type": "message",
                        "role": "assistant",
                        "content": [{ "type": "output_text", "text": format!("## Answer #{i}\n\nFinal reply for turn {i}.") }]
                    }
                }),
                json!({
                    "timestamp": ts,
                    "type": "event_msg",
                    "payload": { "type": "task_complete", "turn_id": format!("t-{i}") }
                }),
            ] {
                content.push_str(&serde_json::to_string(&rec).unwrap());
                content.push('\n');
            }
        }
        assert!(content.len() as u64 > codex::LAZY_STEPS_THRESHOLD_BYTES);
        fs::write(&rollout_path, &content).unwrap();

        let mut cache = SessionDetailCache::default();

        // 1. Default window returns latest 15 turns (#11..=#25) with full 25-turn outline & lazy steps
        let latest = build_session_window(
            &mut cache,
            &store,
            HarnessKind::Codex,
            &rollout_path,
            None,
            15,
            None,
        )
        .unwrap();
        assert_eq!(latest.total_turns, 25);
        assert_eq!(latest.outline.len(), 25);
        assert_eq!(latest.window_start, 10);
        assert_eq!(latest.window_end, 25);
        assert!(latest.has_earlier);
        assert!(!latest.has_later);
        assert_eq!(latest.turns.len(), 15);
        assert_eq!(latest.turns.first().unwrap().index, 11);
        assert_eq!(latest.turns.last().unwrap().index, 25);
        let turn25 = latest.turns.last().unwrap();
        assert!(turn25.steps_lazy);
        assert_eq!(turn25.thinking_count, 1);
        assert_eq!(turn25.tool_call_count, 1);
        assert!(turn25.tool_calls.is_empty());

        // 2. Load earlier page (end_exclusive = 10 -> turns #1..=#10)
        let earlier = build_session_window(
            &mut cache,
            &store,
            HarnessKind::Codex,
            &rollout_path,
            Some(10),
            15,
            None,
        )
        .unwrap();
        assert_eq!(earlier.window_start, 0);
        assert_eq!(earlier.window_end, 10);
        assert!(!earlier.has_earlier);
        assert!(earlier.has_later);
        assert_eq!(earlier.turns.first().unwrap().index, 1);
        assert_eq!(earlier.turns.last().unwrap().index, 10);

        // 3. Focus a historical turn (#3)
        let focused = build_session_window(
            &mut cache,
            &store,
            HarnessKind::Codex,
            &rollout_path,
            None,
            15,
            Some(3),
        )
        .unwrap();
        assert!(focused.turns.iter().any(|t| t.index == 3));
        assert!(focused.has_later);

        // 4. Lazy step expansion seeks ONLY Turn #25's byte range and returns exact thinking + tool output
        let steps = load_turn_steps_cached(&mut cache, HarnessKind::Codex, &rollout_path, "t-25")
            .unwrap();
        assert_eq!(steps.turn_id, "t-25");
        assert_eq!(steps.thinkings, vec!["Thinking for turn 25"]);
        assert_eq!(steps.tool_calls.len(), 1);
        assert_eq!(steps.tool_calls[0].name, "shell");
        assert!(steps.tool_calls[0]
            .output_summary
            .as_deref()
            .unwrap_or("")
            .starts_with("ok-25"));

        // 5. Append Turn #26 and confirm incremental tail refresh updates total_turns to 26
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&rollout_path)
            .unwrap();
        use std::io::Write as _;
        for rec in [
            json!({
                "timestamp": "2026-12-22T00:26:00Z",
                "type": "turn_context",
                "payload": { "turn_id": "t-26", "cwd": "/tmp/codex-big" }
            }),
            json!({
                "timestamp": "2026-12-22T00:26:01Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "Appended question #26" }]
                }
            }),
            json!({
                "timestamp": "2026-12-22T00:26:02Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": "Appended reply #26" }]
                }
            }),
        ] {
            writeln!(file, "{}", serde_json::to_string(&rec).unwrap()).unwrap();
        }
        drop(file);

        let after_append = build_session_window(
            &mut cache,
            &store,
            HarnessKind::Codex,
            &rollout_path,
            None,
            15,
            None,
        )
        .unwrap();
        assert_eq!(after_append.total_turns, 26);
        assert_eq!(after_append.turns.last().unwrap().id, "t-26");
        assert_eq!(
            after_append.turns.last().unwrap().assistant_markdown,
            "Appended reply #26"
        );
    }

    #[test]
    #[ignore]
    fn bench_real_codex_rollout_window_and_cache() {
        let home = std::env::var("HOME").unwrap();
        let path = PathBuf::from(&home).join(
            ".codex/sessions/2026/12/15/rollout-2026-12-15T00-57-17-01a278eb-95d3-7ee2-af0a-805ac2ad95b1.jsonl",
        );
        if !path.exists() {
            return;
        }
        let dir = tempdir().unwrap();
        let store = Store::open(&dir.path().join("bench.db")).unwrap();
        let mut cache = SessionDetailCache::default();

        let t0 = std::time::Instant::now();
        let win1 = build_session_window(&mut cache, &store, HarnessKind::Codex, &path, None, 15, None).unwrap();
        let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = std::time::Instant::now();
        let win2 = build_session_window(&mut cache, &store, HarnessKind::Codex, &path, None, 15, None).unwrap();
        let hot_ms = t1.elapsed().as_secs_f64() * 1000.0;

        let ipc_bytes = serde_json::to_vec(&win1).unwrap().len();
        let last_with_steps = win1
            .turns
            .iter()
            .rev()
            .find(|t| t.tool_call_count > 0)
            .map(|t| t.id.clone());
        let step_ms = if let Some(tid) = last_with_steps {
            let t2 = std::time::Instant::now();
            let steps = load_turn_steps_cached(&mut cache, HarnessKind::Codex, &path, &tid).unwrap();
            let ms = t2.elapsed().as_secs_f64() * 1000.0;
            println!(
                "BENCH lazy_steps turn={tid}: thinkings={} tool_calls={} elapsed={ms:.2}ms",
                steps.thinkings.len(),
                steps.tool_calls.len()
            );
            ms
        } else {
            0.0
        };

        println!(
            "BENCH 274MB Codex: total_turns={} window_turns={} cold={cold_ms:.1}ms hot={hot_ms:.2}ms ipc_kb={:.1}KB lazy_step={step_ms:.2}ms",
            win1.total_turns,
            win1.turns.len(),
            ipc_bytes as f64 / 1024.0
        );
        assert_eq!(win1.total_turns, win2.total_turns);
    }

    #[test]
    fn read_local_image_encodes_png_handles_missing_and_rejects_non_images() {
        let dir = tempdir().unwrap();
        let png_path = dir.path().join("sample.png");
        fs::write(&png_path, b"\x89PNG\r\n\x1a\nhello").unwrap();

        let encoded = read_local_image_sync(png_path.to_str().unwrap())
            .unwrap()
            .unwrap();
        assert!(encoded.starts_with("data:image/png;base64,"));

        // Data URL passthrough
        let passthrough = read_local_image_sync("data:image/jpeg;base64,AAAA")
            .unwrap()
            .unwrap();
        assert_eq!(passthrough, "data:image/jpeg;base64,AAAA");

        // Missing image file gracefully returns None (e.g. expired macOS temp screenshot)
        let missing = dir.path().join("expired.png");
        assert_eq!(read_local_image_sync(missing.to_str().unwrap()).unwrap(), None);

        // Non-image files are rejected
        let secret = dir.path().join("notes.txt");
        fs::write(&secret, b"secret").unwrap();
        assert!(read_local_image_sync(secret.to_str().unwrap()).is_err());
    }

    #[test]
    fn antigravity_cli_branch_and_return_use_agy_cli_in_terminal() {
        let dir = tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let cli_file = dir
            .path()
            .join(".gemini/antigravity-cli/brain/conv-cli/.system_generated/logs/transcript.jsonl");
        fs::create_dir_all(cli_file.parent().unwrap()).unwrap();
        let lines = [
            json!({
                "step_index": 0,
                "type": "USER_INPUT",
                "created_at": "2026-12-24T07:00:00Z",
                "content": "<USER_REQUEST>\nInspect branch\n</USER_REQUEST>"
            }),
            json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "created_at": "2026-12-24T07:01:00Z",
                "content": "Current branch is main."
            }),
        ];
        fs::write(
            &cli_file,
            lines
                .iter()
                .map(|v| serde_json::to_string(v).unwrap())
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();

        let watch_roots = WatchRoots {
            antigravity_cli_brain: dir.path().join(".gemini/antigravity-cli/brain"),
            ..WatchRoots::default()
        };
        let driver = StubDriver::new(true);
        let mut hid = false;
        let res = execute_branch_session(
            &store,
            &watch_roots,
            dir.path(),
            &driver,
            BranchRequest {
                harness: HarnessKind::Antigravity,
                source_session_id: "conv-cli".into(),
                source_file_path: cli_file.to_string_lossy().to_string(),
                source_cwd: dir.path().to_string_lossy().to_string(),
                target_turn_id: "step-0".into(),
                target_turn_index: 1,
                target_anchor_id: "step-0".into(),
                label: "CLI branch".into(),
                notes: "".into(),
                excluded_turn_ids: vec![],
                selected_turn_ids: vec!["step-0".into()],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: false,
            },
            || hid = true,
        )
        .unwrap();

        assert!(hid);
        assert!(res.pending_link.is_some());
        assert!(res.message.contains("agy CLI"));
        {
            let state = driver.state.lock().unwrap();
            assert_eq!(state.ghostty_spawns.len(), 1);
            assert_eq!(state.ghostty_spawns[0].1, "agy");
            assert!(state.activated.is_empty());
            assert_eq!(state.cmd_n, 0);
            assert!(state.pastes.is_empty());
            assert!(!state.clipboard.is_empty());
        }

        // Return to branch launches the conversation in a terminal via agy CLI.
        let mut hid_return = false;
        driver.state.lock().unwrap().ghostty_spawns.clear();
        let ret = execute_return_to_branch_with_source(
            &driver,
            HarnessKind::Antigravity,
            "conv-cli".into(),
            dir.path().to_string_lossy().to_string(),
            "CLI branch".into(),
            Some(cli_file.to_str().unwrap()),
            None,
            TerminalApp::Ghostty,
            || hid_return = true,
        )
        .unwrap();
        assert!(hid_return);
        assert!(!ret.already_running);
        assert!(ret.message.contains("agy CLI"));
        {
            let state = driver.state.lock().unwrap();
            assert_eq!(state.ghostty_spawns.len(), 1);
            assert_eq!(state.ghostty_spawns[0].1, "agy --conversation 'conv-cli'");
        }

        // If the CLI conversation is already running, switch to that terminal instead.
        {
            let mut state = driver.state.lock().unwrap();
            state.ghostty_spawns.clear();
            state.activated.clear();
            state.cmdlines = vec!["/Users/u/.local/bin/agy --conversation=conv-cli".into()];
        }
        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 1,
            name: "Ghostty".to_string(),
        };
        let ret_running = execute_return_to_branch_with_source(
            &driver,
            HarnessKind::Antigravity,
            "conv-cli".into(),
            dir.path().to_string_lossy().to_string(),
            "CLI branch".into(),
            Some(cli_file.to_str().unwrap()),
            Some(&ghostty),
            TerminalApp::Ghostty,
            || {},
        )
        .unwrap();
        assert!(ret_running.already_running);
        let state = driver.state.lock().unwrap();
        assert!(state.ghostty_spawns.is_empty());
        assert_eq!(state.activated, vec![GHOSTTY_BUNDLE_ID.to_string()]);
    }

    #[test]
    fn cursor_handoff_keeps_window_open_when_accessibility_missing_and_delete_hides_synthetic_branch(
    ) {
        let dir = tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let cursor_file = dir.path().join("cursor-parent.jsonl");
        let lines = [
            json!({
                "role": "user",
                "message": { "content": [{ "type": "text", "text": "<user_query>Inspect branch</user_query>" }] }
            }),
            json!({
                "role": "assistant",
                "message": { "content": [{ "type": "text", "text": "Current branch is main." }] }
            }),
        ];
        fs::write(
            &cursor_file,
            lines
                .iter()
                .map(|v| serde_json::to_string(v).unwrap())
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();

        let watch_roots = WatchRoots {
            claude_projects: dir.path().join("claude"),
            codex_sessions: dir.path().join("codex"),
            antigravity_brain: dir.path().join("agy"),
            antigravity_cli_brain: dir.path().join("agy-cli"),
            cursor_projects: dir.path().join("cursor"),
            cursor_user_dir: dir.path().join("cursor-user"),
        };
        let untrusted = StubDriver::new(false);
        let mut hid = false;
        let res = execute_branch_session(
            &store,
            &watch_roots,
            dir.path(),
            &untrusted,
            BranchRequest {
                harness: HarnessKind::Cursor,
                source_session_id: "cursor-parent".into(),
                source_file_path: cursor_file.to_string_lossy().to_string(),
                source_cwd: dir.path().to_string_lossy().to_string(),
                target_turn_id: "turn-1".into(),
                target_turn_index: 1,
                target_anchor_id: "turn-1".into(),
                label: "测试分支".into(),
                notes: "".into(),
                excluded_turn_ids: vec![],
                selected_turn_ids: vec!["turn-1".into()],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: false,
            },
            || hid = true,
        )
        .unwrap();

        assert!(!hid, "window must stay visible when Accessibility is missing");
        assert!(untrusted.state.lock().unwrap().activated.is_empty());
        assert!(!untrusted.state.lock().unwrap().clipboard.is_empty());
        assert!(res.accessibility_missing);
        assert!(res.handoff_markdown.is_some());
        assert!(res.pending_link.is_some());

        // Dismissing a branch suppresses synthetic branch_parent_id during enrichment
        store.delete_branch_edge("codex-child").unwrap();
        let mut summaries = vec![SessionSummary {
            id: "codex-child".into(),
            harness: HarnessKind::Codex,
            title: "Child".into(),
            cwd: "/tmp".into(),
            file_path: "/tmp/codex-child.jsonl".into(),
            updated_at: "2026-12-22T12:00:00Z".into(),
            turn_count: 1,
            last_context_tokens: None,
            last_cache_read_tokens: None,
            branch_parent_id: Some("codex-root".into()),
            branch_label: Some("old-fork".into()),
            worktree_path: None,
        }];
        enrich_summaries_with_roots(&store, &mut summaries, None, None, None, None);
        assert!(summaries[0].branch_parent_id.is_none());
        assert!(summaries[0].branch_label.is_none());
    }

    #[test]
    fn enrich_summaries_reads_antigravity_cli_metadata_db() {
        let dir = tempdir().unwrap();
        let app_home = dir.path().join(".gemini/antigravity");
        let app_brain = app_home.join("brain");
        let cli_home = dir.path().join(".gemini/antigravity-cli");
        let cli_brain = cli_home.join("brain");
        fs::create_dir_all(&app_brain).unwrap();
        fs::create_dir_all(&cli_brain).unwrap();

        let conn = rusqlite::Connection::open(cli_home.join("conversation_summaries.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                preview TEXT NOT NULL DEFAULT '',
                workspace_uris TEXT NOT NULL DEFAULT '',
                parent_conversation_id TEXT NOT NULL DEFAULT '',
                nesting_depth INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO conversation_summaries VALUES (
                'cli-conv-1',
                'CLI Session Title',
                'CLI Session Title',
                '[\"file:///Users/dev/workspace/notefork\"]',
                '',
                0
            );",
        )
        .unwrap();

        let store = Store::open_in_memory().unwrap();
        let mut summaries = vec![SessionSummary {
            id: "cli-conv-1".into(),
            harness: HarnessKind::Antigravity,
            title: "cli-conv-1".into(),
            cwd: String::new(),
            file_path: "/tmp/transcript.jsonl".into(),
            updated_at: "2026-12-24T07:00:00Z".into(),
            turn_count: 1,
            last_context_tokens: None,
            last_cache_read_tokens: None,
            branch_parent_id: None,
            branch_label: None,
            worktree_path: None,
        }];
        enrich_summaries_with_roots(
            &store,
            &mut summaries,
            None,
            Some(&app_brain),
            Some(&cli_brain),
            None,
        );
        assert_eq!(summaries[0].title, "CLI Session Title");
        assert_eq!(summaries[0].cwd, "/Users/dev/workspace/notefork");
    }

    #[test]
    fn deleting_codex_branch_hides_it_from_cache_list_and_overlay() {
        let store = Store::open_in_memory().unwrap();
        let parent = SessionSummary {
            id: "019d0000-2222-7000-8000-000000000001".into(),
            harness: HarnessKind::Codex,
            title: "Parent Codex".into(),
            cwd: "/Users/dev/repo".into(),
            file_path: "/tmp/rollout-2026-12-23T01-00-00-019d0000-2222-7000-8000-000000000001.jsonl"
                .into(),
            updated_at: "2026-12-23T01:00:00Z".into(),
            turn_count: 2,
            last_context_tokens: None,
            last_cache_read_tokens: None,
            branch_parent_id: None,
            branch_label: None,
            worktree_path: None,
        };
        let child = SessionSummary {
            id: "019d0000-2222-7000-8000-000000000002".into(),
            harness: HarnessKind::Codex,
            title: "Deleted Fork".into(),
            cwd: "/Users/dev/repo".into(),
            file_path: "/tmp/rollout-2026-12-23T02-00-00-019d0000-2222-7000-8000-000000000002.jsonl"
                .into(),
            updated_at: "2026-12-23T02:00:00Z".into(),
            turn_count: 2,
            last_context_tokens: None,
            last_cache_read_tokens: None,
            branch_parent_id: Some(parent.id.clone()),
            branch_label: Some("fork-1".into()),
            worktree_path: None,
        };
        store
            .insert_branch_edge(&BranchEdge {
                child_session_id: child.id.clone(),
                parent_session_id: parent.id.clone(),
                parent_turn_id: "turn-2".into(),
                parent_turn_index: 2,
                harness: HarnessKind::Codex,
                branch_kind: BranchKind::NativeFork,
                label: "fork-1".into(),
                notes: "".into(),
                worktree_path: None,
                git_base_ref: None,
                created_at: "2026-12-23T02:00:00Z".into(),
            })
            .unwrap();

        let sessions_cache = Mutex::new(vec![child.clone(), parent.clone()]);
        let initial_scan_done = Mutex::new(true);
        let overlay = Mutex::new(OverlayState {
            summoned_app: None,
            summoned_session_id: Some(child.id.clone()),
            summoned_session: Some(child.clone()),
            session_match_exact: true,
            current_hotkey: None,
            ..OverlayState::default()
        });

        execute_delete_branch_edge(
            &store,
            &WatchRoots::default(),
            &sessions_cache,
            None,
            None,
            &overlay,
            &child.id,
            false,
            None,
            None,
        )
        .unwrap();

        let visible = list_sessions_from_cache(
            &store,
            &WatchRoots::default(),
            &sessions_cache,
            &initial_scan_done,
        );
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, parent.id);

        let ov = overlay.lock().unwrap();
        assert!(ov.summoned_session_id.is_none());
        assert!(ov.summoned_session.is_none());
        assert!(!ov.session_match_exact);
    }

    #[test]
    fn delete_branch_optionally_removes_codex_jsonl_and_blocks_outside_or_external_files() {
        let dir = tempdir().unwrap();
        let codex_dir = dir.path().join(".codex/sessions/2026/12/23");
        let agy_dir = dir.path().join(".gemini/antigravity/brain/conv-1");
        fs::create_dir_all(&codex_dir).unwrap();
        fs::create_dir_all(&agy_dir).unwrap();

        let keep_file = codex_dir.join("rollout-2026-12-23T01-00-00-keep.jsonl");
        let remove_file = codex_dir.join("rollout-2026-12-23T02-00-00-remove.jsonl");
        let outside_file = dir.path().join("outside.jsonl");
        let agy_file = agy_dir.join("transcript.jsonl");
        fs::write(&keep_file, "{}\n").unwrap();
        fs::write(&remove_file, "{}\n").unwrap();
        fs::write(&outside_file, "{}\n").unwrap();
        fs::write(&agy_file, "{}\n").unwrap();

        let roots = WatchRoots {
            codex_sessions: dir.path().join(".codex/sessions"),
            antigravity_brain: dir.path().join(".gemini/antigravity/brain"),
            ..WatchRoots::default()
        };
        let store = Store::open_in_memory().unwrap();
        let sessions_cache = Mutex::new(Vec::new());
        let overlay = Mutex::new(OverlayState::default());

        // delete_local_file = false keeps the Codex file intact
        execute_delete_branch_edge(
            &store,
            &roots,
            &sessions_cache,
            None,
            None,
            &overlay,
            "keep-id",
            false,
            Some(keep_file.to_str().unwrap()),
            Some(HarnessKind::Codex),
        )
        .unwrap();
        assert!(keep_file.exists());

        // delete_local_file = true removes a Codex JSONL inside codex_sessions
        execute_delete_branch_edge(
            &store,
            &roots,
            &sessions_cache,
            None,
            None,
            &overlay,
            "remove-id",
            true,
            Some(remove_file.to_str().unwrap()),
            Some(HarnessKind::Codex),
        )
        .unwrap();
        assert!(!remove_file.exists());

        // Antigravity/Cursor files are never deleted even if delete_local_file = true
        execute_delete_branch_edge(
            &store,
            &roots,
            &sessions_cache,
            None,
            None,
            &overlay,
            "conv-1",
            true,
            Some(agy_file.to_str().unwrap()),
            Some(HarnessKind::Antigravity),
        )
        .unwrap();
        assert!(agy_file.exists());

        // Refuses to delete files outside the allowed Codex/Claude watch root
        let err = execute_delete_branch_edge(
            &store,
            &roots,
            &sessions_cache,
            None,
            None,
            &overlay,
            "evil-id",
            true,
            Some(outside_file.to_str().unwrap()),
            Some(HarnessKind::Codex),
        );
        assert!(err.is_err());
        assert!(outside_file.exists());
    }

    #[test]
    fn codex_fork_pastes_slash_resume_by_default_and_spawns_window_when_requested() {
        let dir = tempdir().unwrap();
        let codex_dir = dir.path().join(".codex/sessions/2026/12/23");
        fs::create_dir_all(&codex_dir).unwrap();
        let src_id = "019d0000-3333-7000-8000-000000000001";
        let src_file = codex_dir.join(format!("rollout-2026-12-23T01-00-00-{src_id}.jsonl"));
        let lines = [
            json!({
                "timestamp": "2026-12-23T01:00:00Z",
                "type": "session_meta",
                "payload": { "id": src_id, "cwd": "/tmp/repo" }
            }),
            json!({
                "timestamp": "2026-12-23T01:00:01Z",
                "type": "event_msg",
                "payload": { "type": "task_started", "turn_id": "t-1" }
            }),
            json!({
                "timestamp": "2026-12-23T01:00:02Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": "Inspect PR" }]
                }
            }),
            json!({
                "timestamp": "2026-12-23T01:00:03Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": "PR looks good." }]
                }
            }),
            json!({
                "timestamp": "2026-12-23T01:00:04Z",
                "type": "event_msg",
                "payload": { "type": "task_complete", "turn_id": "t-1" }
            }),
        ];
        fs::write(
            &src_file,
            lines
                .iter()
                .map(|v| serde_json::to_string(v).unwrap())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();

        let roots = WatchRoots {
            codex_sessions: dir.path().join(".codex/sessions"),
            ..WatchRoots::default()
        };
        let store = Store::open_in_memory().unwrap();

        // 1. Default (open_in_new_window = false): pastes `/resume <new_id>` in Ghostty without spawning a new window.
        let driver = StubDriver::new(true);
        let mut hid = false;
        let inline_res = execute_branch_session(
            &store,
            &roots,
            dir.path(),
            &driver,
            BranchRequest {
                harness: HarnessKind::Codex,
                source_session_id: src_id.into(),
                source_file_path: src_file.to_string_lossy().into_owned(),
                source_cwd: "/tmp/repo".into(),
                target_turn_id: "t-1".into(),
                target_turn_index: 1,
                target_anchor_id: "t-1".into(),
                label: "inline-resume".into(),
                notes: "".into(),
                excluded_turn_ids: vec![],
                selected_turn_ids: vec![],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: false,
            },
            || hid = true,
        )
        .unwrap();
        let new_id = inline_res.new_session_id.expect("new codex session id");
        assert!(hid);
        assert!(!inline_res.accessibility_missing);
        {
            let st = driver.state.lock().unwrap();
            assert!(st.ghostty_spawns.is_empty(), "must not spawn new Ghostty window");
            assert_eq!(st.clipboard, vec![format!("/resume {new_id}")]);
            assert_eq!(st.activated, vec![GHOSTTY_BUNDLE_ID.to_string()]);
            assert_eq!(st.pastes, vec![false]);
        }

        // 2. Explicit new window (open_in_new_window = true): spawns Ghostty with `codex resume`.
        let driver_new_win = StubDriver::new(true);
        let new_win_res = execute_branch_session(
            &store,
            &roots,
            dir.path(),
            &driver_new_win,
            BranchRequest {
                harness: HarnessKind::Codex,
                source_session_id: src_id.into(),
                source_file_path: src_file.to_string_lossy().into_owned(),
                source_cwd: "/tmp/repo".into(),
                target_turn_id: "t-1".into(),
                target_turn_index: 1,
                target_anchor_id: "t-1".into(),
                label: "new-win-fork".into(),
                notes: "".into(),
                excluded_turn_ids: vec![],
                selected_turn_ids: vec![],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: true,
            },
            || {},
        )
        .unwrap();
        let new_win_id = new_win_res.new_session_id.expect("new window session id");
        {
            let st = driver_new_win.state.lock().unwrap();
            assert_eq!(st.ghostty_spawns.len(), 1);
            assert!(st.ghostty_spawns[0].1.contains(&new_win_id));
            assert!(st.pastes.is_empty());
        }

        // 3. Inline mode with missing Accessibility keeps NoteFork open and copies `/resume <id>`.
        let untrusted = StubDriver::new(false);
        let mut hid_untrusted = false;
        let untrusted_res = execute_branch_session(
            &store,
            &roots,
            dir.path(),
            &untrusted,
            BranchRequest {
                harness: HarnessKind::Codex,
                source_session_id: src_id.into(),
                source_file_path: src_file.to_string_lossy().into_owned(),
                source_cwd: "/tmp/repo".into(),
                target_turn_id: "t-1".into(),
                target_turn_index: 1,
                target_anchor_id: "t-1".into(),
                label: "untrusted-inline".into(),
                notes: "".into(),
                excluded_turn_ids: vec![],
                selected_turn_ids: vec![],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: false,
            },
            || hid_untrusted = true,
        )
        .unwrap();
        let untrusted_id = untrusted_res.new_session_id.unwrap();
        assert!(!hid_untrusted);
        assert!(untrusted_res.accessibility_missing);
        assert_eq!(
            untrusted.state.lock().unwrap().clipboard,
            vec![format!("/resume {untrusted_id}")]
        );

        // 4. Claude Code also defaults to pasting `/resume <new_id>` when open_in_new_window = false.
        let claude_dir = dir.path().join(".claude/projects/-tmp-repo");
        fs::create_dir_all(&claude_dir).unwrap();
        let claude_file = claude_dir.join("claude-orig.jsonl");
        fs::write(
            &claude_file,
            [
                json!({
                    "type": "user",
                    "uuid": "u1",
                    "parentUuid": null,
                    "sessionId": "claude-orig",
                    "cwd": "/tmp/repo",
                    "timestamp": "2026-12-23T01:00:00Z",
                    "message": { "role": "user", "content": "Inspect PR" }
                }),
                json!({
                    "type": "assistant",
                    "uuid": "a1",
                    "parentUuid": "u1",
                    "sessionId": "claude-orig",
                    "cwd": "/tmp/repo",
                    "timestamp": "2026-12-23T01:00:02Z",
                    "message": { "role": "assistant", "content": [{ "type": "text", "text": "Looks good." }] }
                }),
            ]
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
                + "\n",
        )
        .unwrap();
        let claude_roots = WatchRoots {
            claude_projects: dir.path().join(".claude/projects"),
            ..WatchRoots::default()
        };
        let claude_driver = StubDriver::new(true);
        let claude_res = execute_branch_session(
            &store,
            &claude_roots,
            dir.path(),
            &claude_driver,
            BranchRequest {
                harness: HarnessKind::Claude,
                source_session_id: "claude-orig".into(),
                source_file_path: claude_file.to_string_lossy().into_owned(),
                source_cwd: "/tmp/repo".into(),
                target_turn_id: "u1".into(),
                target_turn_index: 1,
                target_anchor_id: "a1".into(),
                label: "claude-inline".into(),
                notes: "".into(),
                excluded_turn_ids: vec![],
                selected_turn_ids: vec![],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: false,
            },
            || {},
        )
        .unwrap();
        let claude_new_id = claude_res.new_session_id.expect("new claude session id");
        assert!(claude_res.message.contains("Claude Code"));
        {
            let st = claude_driver.state.lock().unwrap();
            assert!(st.ghostty_spawns.is_empty());
            assert_eq!(st.clipboard, vec![format!("/resume {claude_new_id}")]);
            assert_eq!(st.activated, vec![crate::macos::GHOSTTY_BUNDLE_ID.to_string()]);
            assert_eq!(st.pastes, vec![false]);
        }

        // 5. Summoned from iTerm2 -> inline `/resume` activates iTerm2 (not Ghostty).
        let iterm2 = FrontmostApp {
            bundle_id: crate::macos::ITERM2_BUNDLE_ID.to_string(),
            pid: 700,
            name: "iTerm2".to_string(),
        };
        let iterm_driver = StubDriver::new(true);
        let iterm_res = execute_branch_session_with_host(
            &store,
            &roots,
            dir.path(),
            &iterm_driver,
            BranchRequest {
                harness: HarnessKind::Codex,
                source_session_id: src_id.into(),
                source_file_path: src_file.to_string_lossy().into_owned(),
                source_cwd: "/tmp/repo".into(),
                target_turn_id: "t-1".into(),
                target_turn_index: 1,
                target_anchor_id: "t-1".into(),
                label: "iterm-inline".into(),
                notes: "".into(),
                excluded_turn_ids: vec![],
                selected_turn_ids: vec![],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: false,
            },
            Some(&iterm2),
            TerminalApp::Ghostty,
            || {},
        )
        .unwrap();
        let iterm_new_id = iterm_res.new_session_id.unwrap();
        {
            let st = iterm_driver.state.lock().unwrap();
            assert_eq!(st.activated, vec![crate::macos::ITERM2_BUNDLE_ID.to_string()]);
            assert_eq!(st.clipboard, vec![format!("/resume {iterm_new_id}")]);
            assert_eq!(st.pastes, vec![false]);
        }

        // 6. Summoned from Codex Desktop -> copies session ID and activates Codex Desktop
        // without pasting CLI `/resume`.
        let codex_desktop = FrontmostApp {
            bundle_id: crate::macos::CODEX_DESKTOP_BUNDLE_ID.to_string(),
            pid: 701,
            name: "Codex".to_string(),
        };
        let desktop_driver = StubDriver::new(true);
        let desktop_res = execute_branch_session_with_host(
            &store,
            &roots,
            dir.path(),
            &desktop_driver,
            BranchRequest {
                harness: HarnessKind::Codex,
                source_session_id: src_id.into(),
                source_file_path: src_file.to_string_lossy().into_owned(),
                source_cwd: "/tmp/repo".into(),
                target_turn_id: "t-1".into(),
                target_turn_index: 1,
                target_anchor_id: "t-1".into(),
                label: "desktop-fork".into(),
                notes: "".into(),
                excluded_turn_ids: vec![],
                selected_turn_ids: vec![],
                isolate_worktree: false,
                worktree_base: None,
                opening_prompt: None,
                is_latest_turn: true,
                open_in_new_window: false,
            },
            Some(&codex_desktop),
            TerminalApp::ITerm2,
            || {},
        )
        .unwrap();
        let desktop_new_id = desktop_res.new_session_id.unwrap();
        {
            let st = desktop_driver.state.lock().unwrap();
            assert_eq!(
                st.activated,
                vec![crate::macos::CODEX_DESKTOP_BUNDLE_ID.to_string()]
            );
            assert_eq!(st.clipboard, vec![desktop_new_id]);
            assert!(st.pastes.is_empty());
            assert!(st.ghostty_spawns.is_empty());
        }
    }

    #[test]
    fn reads_local_markdown_and_code_files_and_validates_external_urls() {
        let dir = tempdir().unwrap();
        let md_path = dir.path().join("notes.md");
        fs::write(&md_path, "# Title\n\nBody line\n").unwrap();
        let rs_path = dir.path().join("main.rs");
        fs::write(&rs_path, "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
        let bin_path = dir.path().join("blob.bin");
        fs::write(&bin_path, b"\x00\x01\x02binary").unwrap();

        let md_uri = format!("file://{}#L1-L3", md_path.to_string_lossy());
        let md = read_local_file_sync(&md_uri, Some(&dir.path().to_string_lossy())).unwrap();
        assert!(md.is_markdown);
        assert_eq!(md.language, "markdown");
        assert_eq!(md.file_name, "notes.md");
        assert_eq!(md.line_count, 3);

        let rs = read_local_file_sync("main.rs", Some(&dir.path().to_string_lossy())).unwrap();
        assert!(!rs.is_markdown);
        assert_eq!(rs.language, "rust");
        assert_eq!(rs.line_count, 3);

        assert!(read_local_file_sync(&bin_path.to_string_lossy(), None).is_err());

        assert_eq!(
            validate_external_http_url("https://github.com/wenzhang1/notefork").unwrap(),
            "https://github.com/wenzhang1/notefork"
        );
        assert!(validate_external_http_url("javascript:alert(1)").is_err());
        assert!(validate_external_http_url("file:///etc/passwd").is_err());
    }
}
