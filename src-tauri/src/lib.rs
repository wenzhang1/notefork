pub mod adapters;
pub mod commands;
pub mod git;
pub mod macos;
pub mod models;
pub mod state;
pub mod store;
mod summon;
mod tray;
pub mod updater;
pub mod watcher;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{Emitter, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::macos::MacOsDriver;
use crate::models::HarnessKind;
use crate::state::{
    ensure_initial_scan, parse_session_summary, upsert_session_cache_entry, AppState, OverlayState,
    SessionDetailCache,
};
use crate::store::Store;
pub(crate) use crate::tray::set_tray_update_item_ready;
use crate::tray::{resize_and_center_overlay, setup_tray, toggle_overlay};
use crate::watcher::{SessionWatcher, WatchRoots, WatcherEvent};

struct WatcherGuard(#[allow(dead_code)] Mutex<Option<SessionWatcher>>);

#[derive(Debug, Clone, Serialize)]
struct SessionUpdatedEvent {
    harness: HarnessKind,
    session_id: String,
    path: String,
}

#[derive(Debug, Clone, Serialize)]
struct PendingLinkCandidateEvent {
    session_id: String,
    path: String,
}

fn default_home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn default_watch_roots(home: &PathBuf) -> WatchRoots {
    WatchRoots {
        claude_projects: home.join(".claude").join("projects"),
        codex_sessions: home.join(".codex").join("sessions"),
        antigravity_brain: home.join(".gemini").join("antigravity").join("brain"),
        antigravity_cli_brain: home
            .join(".gemini")
            .join("antigravity-cli")
            .join("brain"),
        cursor_projects: home.join(".cursor").join("projects"),
        cursor_user_dir: home
            .join("Library")
            .join("Application Support")
            .join("Cursor")
            .join("User"),
    }
}

fn default_worktrees_root(home: &PathBuf) -> PathBuf {
    home.join(".local")
        .join("share")
        .join("notefork")
        .join("worktrees")
}

fn default_db_path(home: &PathBuf) -> PathBuf {
    home.join("Library")
        .join("Application Support")
        .join("notefork")
        .join("state.db")
}


pub fn run() {
    let home = default_home_dir();
    let watch_roots = default_watch_roots(&home);
    let worktrees_root = default_worktrees_root(&home);
    let db_path = default_db_path(&home);

    let store = Arc::new(Store::open(&db_path).expect("failed to open NoteFork SQLite store"));
    let prefs = store.get_preferences().unwrap_or_default();
    let driver: Arc<dyn crate::macos::PlatformDriver> = Arc::new(MacOsDriver);

    let sessions_cache = Arc::new(Mutex::new(Vec::new()));
    let summary_by_path = Arc::new(Mutex::new(HashMap::new()));
    let detail_cache = Arc::new(Mutex::new(SessionDetailCache::default()));
    let initial_scan_done = Arc::new(Mutex::new(false));
    let app_state = AppState {
        store: Arc::clone(&store),
        watch_roots: watch_roots.clone(),
        worktrees_root,
        driver,
        overlay: Arc::new(Mutex::new(OverlayState {
            summoned_app: None,
            summoned_session_id: None,
            summoned_session: None,
            session_match_exact: false,
            current_hotkey: Some(prefs.hotkey.clone()),
            ..OverlayState::default()
        })),
        sessions_cache: Arc::clone(&sessions_cache),
        summary_by_path,
        detail_cache,
        initial_scan_done: Arc::clone(&initial_scan_done),
        staged_update: Arc::new(Mutex::new(None)),
    };

    tauri::Builder::default()
        .manage(app_state)
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        toggle_overlay(app);
                    }
                })
                .build(),
        )
        .setup(move |app| {
            let handle = app.handle().clone();

            #[cfg(target_os = "macos")]
            {
                let policy = if prefs.hide_dock_icon {
                    tauri::ActivationPolicy::Accessory
                } else {
                    tauri::ActivationPolicy::Regular
                };
                let _ = app.set_activation_policy(policy);
            }

            if let Some(window) = app.get_webview_window("main") {
                resize_and_center_overlay(&window);
                if let Ok(mut overlay) = app.state::<AppState>().overlay.lock() {
                    overlay.has_positioned = true;
                }
            }

            setup_tray(&handle)?;

            match commands::normalize_shortcut(&prefs.hotkey) {
                Ok(shortcut) => {
                    if let Err(err) = app.global_shortcut().register(shortcut) {
                        eprintln!("NoteFork: failed to register hotkey '{}': {err}", prefs.hotkey);
                    }
                }
                Err(err) => {
                    eprintln!("NoteFork: {err}");
                }
            }

            let init_roots = watch_roots.clone();
            let init_cache = Arc::clone(&sessions_cache);
            let init_done = Arc::clone(&initial_scan_done);
            let _ = std::thread::Builder::new()
                .name("notefork-initial-index".to_string())
                .spawn(move || {
                    ensure_initial_scan(&init_roots, &init_cache, &init_done);
                });

            let watcher_handle = handle.clone();
            let watcher_cache = Arc::clone(&sessions_cache);
            let watcher_store = Arc::clone(&store);
            let watcher_roots = watch_roots.clone();
            let watcher = SessionWatcher::start(watch_roots.clone(), move |event| match event {
                WatcherEvent::SessionUpdated {
                    harness,
                    session_id,
                    path,
                } => {
                    if watcher_store
                        .list_dismissed_branch_ids()
                        .unwrap_or_default()
                        .contains(&session_id)
                    {
                        return;
                    }
                    let is_subagent = match harness {
                        HarnessKind::Codex => {
                            crate::adapters::codex::load_codex_subagent_ids(
                                &watcher_roots.codex_sessions,
                            )
                            .contains(&session_id)
                        }
                        HarnessKind::Antigravity => {
                            crate::adapters::antigravity::load_antigravity_metadata_for_brains(
                                &watcher_roots.antigravity_brain_roots(),
                            )
                            .get(&session_id)
                            .is_some_and(|m| m.is_subagent)
                        }
                        HarnessKind::Cursor => {
                            crate::adapters::cursor::load_cursor_metadata(
                                &watcher_roots.cursor_user_dir,
                            )
                            .get(&session_id)
                            .is_some_and(|m| m.is_subagent)
                        }
                        HarnessKind::Claude => false,
                    };
                    if is_subagent {
                        return;
                    }
                    if let Some(summary) = parse_session_summary(harness, &path) {
                        upsert_session_cache_entry(&watcher_cache, summary);
                    }
                    let _ = watcher_handle.emit(
                        "session-updated",
                        SessionUpdatedEvent {
                            harness,
                            session_id,
                            path: path.to_string_lossy().into_owned(),
                        },
                    );
                }
                WatcherEvent::NewAntigravitySession { session_id, path } => {
                    if crate::adapters::antigravity::load_antigravity_metadata_for_brains(
                        &watcher_roots.antigravity_brain_roots(),
                    )
                    .get(&session_id)
                    .is_some_and(|m| m.is_subagent)
                    {
                        return;
                    }
                    if let Some(summary) = parse_session_summary(HarnessKind::Antigravity, &path) {
                        upsert_session_cache_entry(&watcher_cache, summary);
                    }
                    let _ = watcher_handle.emit(
                        "pending-link-candidate",
                        PendingLinkCandidateEvent {
                            session_id,
                            path: path.to_string_lossy().into_owned(),
                        },
                    );
                }
                WatcherEvent::NewCursorSession { session_id, path } => {
                    if crate::adapters::cursor::load_cursor_metadata(
                        &watcher_roots.cursor_user_dir,
                    )
                    .get(&session_id)
                    .is_some_and(|m| m.is_subagent)
                    {
                        return;
                    }
                    if let Some(summary) = parse_session_summary(HarnessKind::Cursor, &path) {
                        upsert_session_cache_entry(&watcher_cache, summary);
                    }
                    let _ = watcher_handle.emit(
                        "pending-link-candidate",
                        PendingLinkCandidateEvent {
                            session_id,
                            path: path.to_string_lossy().into_owned(),
                        },
                    );
                }
            });

            match watcher {
                Ok(w) => {
                    app.manage(WatcherGuard(Mutex::new(Some(w))));
                }
                Err(err) => {
                    eprintln!("NoteFork: failed to start session watcher: {err}");
                    app.manage(WatcherGuard(Mutex::new(None)));
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    WindowEvent::Focused(false) => {
                        let state = window.state::<AppState>();
                        let within_grace = state
                            .overlay
                            .lock()
                            .ok()
                            .and_then(|o| o.last_shown_at)
                            .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(350));
                        let hide_on_blur = state
                            .store
                            .get_preferences()
                            .map(|p| p.hide_on_blur)
                            .unwrap_or(true);
                        if hide_on_blur && !within_grace && window.is_visible().unwrap_or(false) {
                            let _ = window.hide();
                        }
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::sessions::list_sessions,
            commands::sessions::list_sessions_page,
            commands::sessions::get_session_detail,
            commands::sessions::get_session_window,
            commands::sessions::get_turn_steps,
            commands::files::read_local_image,
            commands::files::read_local_file_cmd,
            commands::files::open_external_url_cmd,
            commands::annotations::list_annotations,
            commands::annotations::save_annotation,
            commands::annotations::delete_annotation,
            commands::annotations::list_bookmarks,
            commands::annotations::save_bookmark,
            commands::annotations::delete_bookmark,
            commands::sessions::set_locked_session_cmd,
            commands::dispatch::start_window_drag_cmd,
            commands::dispatch::dispatch_feedback_cmd,
            commands::branching::branch_session_cmd,
            commands::branching::return_to_branch_cmd,
            commands::branching::list_branch_edges,
            commands::branching::update_branch_meta_cmd,
            commands::branching::delete_branch_edge_cmd,
            commands::branching::list_pending_links,
            commands::branching::confirm_pending_link,
            commands::branching::dismiss_pending_link,
            commands::branching::list_git_commits,
            commands::branching::list_worktrees_cmd,
            commands::branching::remove_worktree_cmd,
            commands::branching::reveal_worktree_cmd,
            commands::system::get_preferences_cmd,
            commands::system::save_preferences_cmd,
            commands::dispatch::get_overlay_context,
            commands::dispatch::hide_overlay_cmd,
            commands::dispatch::open_accessibility_settings_cmd,
            commands::dispatch::copy_to_clipboard_cmd,
            commands::system::get_app_version_cmd,
            commands::system::check_for_update_cmd,
            commands::system::download_update_cmd,
            commands::system::apply_update_and_restart_cmd,
            commands::system::open_release_url_cmd,
            commands::system::run_update_in_terminal_cmd,
        ])
        .run(tauri::generate_context!())
        .expect("error while running NoteFork");
}

