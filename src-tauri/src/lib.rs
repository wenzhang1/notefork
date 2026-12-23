pub mod adapters;
pub mod commands;
pub mod git;
pub mod macos;
pub mod models;
pub mod store;
pub mod watcher;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::commands::{
    ensure_initial_scan, parse_session_summary, upsert_session_cache_entry, AppState, OverlayState,
    SessionDetailCache,
};
use crate::macos::{MacOsDriver, NOTEFORK_BUNDLE_ID};
use crate::models::{FrontmostApp, HarnessKind, OverlayContext, SessionSummary};
use crate::store::Store;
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

fn match_summoned_session_id(
    effective_app: Option<&FrontmostApp>,
    summaries: &[SessionSummary],
) -> Option<String> {
    let app = effective_app?;
    if summaries.is_empty() {
        return None;
    }

    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    if bid.contains("antigravity") || name.contains("antigravity") {
        return summaries
            .iter()
            .find(|s| s.harness == HarnessKind::Antigravity)
            .map(|s| s.id.clone());
    }
    if bid.contains("ghostty") || name.contains("ghostty") {
        return summaries
            .iter()
            .find(|s| matches!(s.harness, HarnessKind::Claude | HarnessKind::Codex))
            .map(|s| s.id.clone());
    }

    None
}

fn resolve_summon_state(
    overlay: &mut OverlayState,
    frontmost: Option<FrontmostApp>,
    cached_summaries: &[SessionSummary],
) -> (Option<FrontmostApp>, Option<String>) {
    if let Some(app_info) = frontmost.filter(|a| a.bundle_id != NOTEFORK_BUNDLE_ID) {
        overlay.summoned_app = Some(app_info);
    }
    overlay.summoned_session_id =
        match_summoned_session_id(overlay.summoned_app.as_ref(), cached_summaries);
    (
        overlay.summoned_app.clone(),
        overlay.summoned_session_id.clone(),
    )
}

fn resize_and_center_overlay(window: &tauri::WebviewWindow) {
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let scale = monitor.scale_factor();
        let logical = monitor.size().to_logical::<f64>(scale);
        let width = (logical.width * 0.85).round().max(960.0);
        let height = (logical.height * 0.82).round().max(640.0);
        let _ = window.set_size(LogicalSize::new(width, height));
    }
    let _ = window.center();
    let _ = window.set_always_on_top(true);
    let _ = window.set_visible_on_all_workspaces(true);
}

fn toggle_overlay(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let state = app.state::<AppState>();

    if window.is_visible().unwrap_or(false) {
        let summoned_app = state
            .overlay
            .lock()
            .ok()
            .and_then(|o| o.summoned_app.clone());
        let _ = window.hide();
        if let Some(target) = summoned_app {
            let _ = state.driver.activate_app(&target.bundle_id);
        }
        return;
    }

    let frontmost = state.driver.frontmost_app();
    let cached_summaries = state
        .sessions_cache
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();

    let (summoned_app_out, summoned_session_out) = {
        let mut overlay = match state.overlay.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        resolve_summon_state(&mut overlay, frontmost, &cached_summaries)
    };

    resize_and_center_overlay(&window);
    let _ = window.show();
    let _ = window.set_focus();

    let ctx = OverlayContext {
        summoned_app: summoned_app_out,
        summoned_session_id: summoned_session_out,
        accessibility_trusted: state.driver.is_accessibility_trusted(),
    };
    let _ = app.emit("overlay-summoned", ctx);
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "open", "Open NoteFork", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit NoteFork", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open_item, &quit_item])?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("NoteFork")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => toggle_overlay(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_overlay(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let _tray = builder.build(app)?;
    Ok(())
}

pub fn run() {
    let home = default_home_dir();
    let watch_roots = default_watch_roots(&home);
    let worktrees_root = default_worktrees_root(&home);
    let db_path = default_db_path(&home);

    let store = Store::open(&db_path).expect("failed to open NoteFork SQLite store");
    let prefs = store.get_preferences().unwrap_or_default();
    let driver: Arc<dyn crate::macos::PlatformDriver> = Arc::new(MacOsDriver);

    let sessions_cache = Arc::new(Mutex::new(Vec::new()));
    let summary_by_path = Arc::new(Mutex::new(HashMap::new()));
    let detail_cache = Arc::new(Mutex::new(SessionDetailCache::default()));
    let initial_scan_done = Arc::new(Mutex::new(false));
    let app_state = AppState {
        store: Arc::new(store),
        watch_roots: watch_roots.clone(),
        worktrees_root,
        driver,
        overlay: Arc::new(Mutex::new(OverlayState {
            summoned_app: None,
            summoned_session_id: None,
            current_hotkey: Some(prefs.hotkey.clone()),
        })),
        sessions_cache: Arc::clone(&sessions_cache),
        summary_by_path,
        detail_cache,
        initial_scan_done: Arc::clone(&initial_scan_done),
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
            let watcher = SessionWatcher::start(watch_roots.clone(), move |event| match event {
                WatcherEvent::SessionUpdated {
                    harness,
                    session_id,
                    path,
                } => {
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
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_sessions,
            commands::list_sessions_page,
            commands::get_session_detail,
            commands::get_session_window,
            commands::get_turn_steps,
            commands::list_annotations,
            commands::save_annotation,
            commands::delete_annotation,
            commands::dispatch_feedback_cmd,
            commands::branch_session_cmd,
            commands::return_to_branch_cmd,
            commands::list_branch_edges,
            commands::update_branch_meta_cmd,
            commands::list_pending_links,
            commands::confirm_pending_link,
            commands::dismiss_pending_link,
            commands::list_git_commits,
            commands::list_worktrees_cmd,
            commands::remove_worktree_cmd,
            commands::reveal_worktree_cmd,
            commands::get_preferences_cmd,
            commands::save_preferences_cmd,
            commands::get_overlay_context,
            commands::hide_overlay_cmd,
            commands::open_accessibility_settings_cmd,
        ])
        .run(tauri::generate_context!())
        .expect("error while running NoteFork");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macos::{ANTIGRAVITY_BUNDLE_ID, GHOSTTY_BUNDLE_ID};

    fn summary(id: &str, harness: HarnessKind, updated_at: &str) -> SessionSummary {
        SessionSummary {
            id: id.to_string(),
            harness,
            title: id.to_string(),
            cwd: "/tmp".to_string(),
            file_path: format!("/tmp/{id}.jsonl"),
            updated_at: updated_at.to_string(),
            turn_count: 1,
            last_context_tokens: None,
            last_cache_read_tokens: None,
            branch_parent_id: None,
            branch_label: None,
            worktree_path: None,
        }
    }

    #[test]
    fn resolve_summon_state_preserves_app_and_matches_its_harness() {
        let cached = vec![
            summary("ghostty-codex", HarnessKind::Codex, "2026-12-22T02:00:00Z"),
            summary("agy-1", HarnessKind::Antigravity, "2026-12-22T01:00:00Z"),
        ];

        let mut overlay = OverlayState {
            summoned_app: Some(FrontmostApp {
                bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
                pid: 100,
                name: "Antigravity".to_string(),
            }),
            summoned_session_id: None,
            current_hotkey: Some("Option+Space".to_string()),
        };

        // Frontmost is NoteFork itself: keep preserved Antigravity app and match its session.
        let (app_out, sid_out) = resolve_summon_state(
            &mut overlay,
            Some(FrontmostApp {
                bundle_id: NOTEFORK_BUNDLE_ID.to_string(),
                pid: 200,
                name: "NoteFork".to_string(),
            }),
            &cached,
        );
        assert_eq!(app_out.as_ref().map(|a| a.bundle_id.as_str()), Some(ANTIGRAVITY_BUNDLE_ID));
        assert_eq!(sid_out.as_deref(), Some("agy-1"));

        // Switching frontmost to Ghostty updates both app and matched session.
        let (app_out2, sid_out2) = resolve_summon_state(
            &mut overlay,
            Some(FrontmostApp {
                bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                pid: 300,
                name: "Ghostty".to_string(),
            }),
            &cached,
        );
        assert_eq!(app_out2.as_ref().map(|a| a.bundle_id.as_str()), Some(GHOSTTY_BUNDLE_ID));
        assert_eq!(sid_out2.as_deref(), Some("ghostty-codex"));
    }

    #[test]
    fn match_summoned_session_id_returns_none_on_cross_harness_or_unrecognized_host() {
        let only_claude = vec![summary("c-1", HarnessKind::Claude, "2026-12-22T02:00:00Z")];
        let only_agy = vec![summary("a-1", HarnessKind::Antigravity, "2026-12-22T02:00:00Z")];
        let both = vec![
            summary("c-1", HarnessKind::Claude, "2026-12-22T02:00:00Z"),
            summary("a-1", HarnessKind::Antigravity, "2026-12-22T01:00:00Z"),
        ];

        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 1,
            name: "Ghostty".to_string(),
        };
        let agy = FrontmostApp {
            bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
            pid: 2,
            name: "Antigravity".to_string(),
        };
        let finder = FrontmostApp {
            bundle_id: "com.apple.finder".to_string(),
            pid: 3,
            name: "Finder".to_string(),
        };
        let chrome = FrontmostApp {
            bundle_id: "com.google.Chrome".to_string(),
            pid: 4,
            name: "Google Chrome".to_string(),
        };
        let vscode = FrontmostApp {
            bundle_id: "com.microsoft.VSCode".to_string(),
            pid: 5,
            name: "Visual Studio Code".to_string(),
        };

        assert_eq!(match_summoned_session_id(Some(&ghostty), &only_agy), None);
        assert_eq!(match_summoned_session_id(Some(&agy), &only_claude), None);
        assert_eq!(match_summoned_session_id(Some(&finder), &both), None);
        assert_eq!(match_summoned_session_id(Some(&chrome), &both), None);
        assert_eq!(match_summoned_session_id(Some(&vscode), &both), None);
        assert_eq!(match_summoned_session_id(None, &both), None);
    }
}
