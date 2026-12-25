use std::path::Path;
use std::sync::Arc;

use tauri::State;

use crate::adapters::cursor;
use crate::models::{
    HarnessKind, SessionDetail, SessionPage, SessionSummary, SessionWindow, TurnStepsPayload,
};
use crate::state::{
    build_session_window, enrich_summaries_with_roots, list_sessions_from_cache,
    load_turn_steps_cached, merge_sessions_cache, AppState,
};
use crate::watcher::SessionIndexer;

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
