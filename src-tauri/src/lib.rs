pub mod adapters;
pub mod commands;
pub mod git;
pub mod macos;
pub mod models;
pub mod store;
pub mod watcher;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::commands::{AppState, OverlayState};
use crate::macos::{MacOsDriver, NOTEFORK_BUNDLE_ID};
use crate::models::{FrontmostApp, HarnessKind, OverlayContext};
use crate::store::Store;
use crate::watcher::{SessionIndexer, SessionWatcher, WatchRoots, WatcherEvent};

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
    frontmost: Option<&FrontmostApp>,
    watch_roots: &WatchRoots,
) -> Option<String> {
    let summaries = SessionIndexer::scan_all(watch_roots);
    if summaries.is_empty() {
        return None;
    }

    if let Some(app) = frontmost {
        let bid = app.bundle_id.to_ascii_lowercase();
        let name = app.name.to_ascii_lowercase();
        if bid.contains("antigravity") || name.contains("antigravity") {
            if let Some(s) = summaries
                .iter()
                .find(|s| s.harness == HarnessKind::Antigravity)
            {
                return Some(s.id.clone());
            }
        } else if bid.contains("ghostty") || name.contains("ghostty") {
            if let Some(s) = summaries
                .iter()
                .find(|s| matches!(s.harness, HarnessKind::Claude | HarnessKind::Codex))
            {
                return Some(s.id.clone());
            }
        }
    }

    summaries.first().map(|s| s.id.clone())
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
    let captured_app = frontmost.filter(|a| a.bundle_id != NOTEFORK_BUNDLE_ID);
    let summoned_session_id =
        match_summoned_session_id(captured_app.as_ref(), &state.watch_roots);

    let (summoned_app_out, summoned_session_out) = {
        let mut overlay = match state.overlay.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        if let Some(app_info) = captured_app {
            overlay.summoned_app = Some(app_info);
        }
        overlay.summoned_session_id = summoned_session_id;
        (
            overlay.summoned_app.clone(),
            overlay.summoned_session_id.clone(),
        )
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

    let app_state = AppState {
        store,
        watch_roots: watch_roots.clone(),
        worktrees_root,
        driver,
        overlay: Mutex::new(OverlayState {
            summoned_app: None,
            summoned_session_id: None,
            current_hotkey: Some(prefs.hotkey.clone()),
        }),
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

            let watcher_handle = handle.clone();
            let watcher = SessionWatcher::start(watch_roots.clone(), move |event| match event {
                WatcherEvent::SessionUpdated {
                    harness,
                    session_id,
                    path,
                } => {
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
            commands::get_session_detail,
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
