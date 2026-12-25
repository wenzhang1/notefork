use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::adapters::{antigravity, claude, codex, cursor, truncate_chars};
use crate::git;
use crate::macos::PlatformDriver;
use crate::models::{
    AssistantBlock, BranchEdge, FrontmostApp, HarnessKind, SessionSummary, SessionWindow, Turn,
    TurnOutlineItem, TurnStepsPayload,
};
use crate::store::Store;
use crate::updater::StagedUpdate;
use crate::watcher::{SessionIndexer, WatchRoots};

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

pub(crate) fn enrich_summaries(store: &Store, summaries: &mut [SessionSummary]) {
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
