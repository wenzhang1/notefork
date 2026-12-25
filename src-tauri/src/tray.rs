use std::sync::Mutex;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager};

use crate::macos::NOTEFORK_BUNDLE_ID;
use crate::models::{HarnessKind, OverlayContext};
use crate::state::{enrich_summaries_with_roots, merge_sessions_cache, AppState};
use crate::summon::resolve_summon_state;
use crate::watcher::SessionIndexer;

pub(crate) struct TrayMenuHandles {
    check_update_item: Mutex<Option<MenuItem<tauri::Wry>>>,
}

pub(crate) fn set_tray_update_item_ready(app: &AppHandle, ready: bool) {
    if let Some(handles) = app.try_state::<TrayMenuHandles>() {
        if let Ok(guard) = handles.check_update_item.lock() {
            if let Some(item) = guard.as_ref() {
                let label = if ready {
                    "Restart to Update"
                } else {
                    "Check for Updates"
                };
                let _ = item.set_text(label);
            }
        }
    }
}


pub(crate) fn resize_and_center_overlay(window: &tauri::WebviewWindow) {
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

pub(crate) fn toggle_overlay(app: &AppHandle) {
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
    let effective_app = frontmost
        .clone()
        .filter(|a| a.bundle_id != NOTEFORK_BUNDLE_ID)
        .or_else(|| {
            state
                .overlay
                .lock()
                .ok()
                .and_then(|o| o.summoned_app.clone())
        });

    let terminal_hint = effective_app.as_ref().and_then(|app_info| {
        if crate::macos::is_terminal_app(app_info) {
            Some(state.driver.detect_active_terminal_hint(
                app_info.pid,
                &state.watch_roots.codex_sessions,
                &state.watch_roots.claude_projects,
                &state.watch_roots.antigravity_cli_brain,
            ))
        } else {
            None
        }
    });

    // Fast fresh scan (uses stat + summary_by_path mtime cache, ~3-10ms) so newly-started chats
    // in Antigravity, Cursor, Codex/Claude Desktop, or terminals are matched accurately on hotkey summon.
    let target_harness = effective_app.as_ref().and_then(|app_info| {
        let bid = app_info.bundle_id.to_ascii_lowercase();
        let name = app_info.name.to_ascii_lowercase();
        if bid.contains("antigravity") || name.contains("antigravity") {
            Some(HarnessKind::Antigravity)
        } else if bid == crate::macos::CURSOR_BUNDLE_ID
            || bid.contains("cursor")
            || name.contains("cursor")
            || name.contains("grok build")
        {
            Some(HarnessKind::Cursor)
        } else if crate::macos::is_codex_desktop_app(app_info) {
            Some(HarnessKind::Codex)
        } else if crate::macos::is_claude_desktop_app(app_info) {
            Some(HarnessKind::Claude)
        } else if crate::macos::is_terminal_app(app_info) {
            terminal_hint.as_ref().and_then(|h| h.harness)
        } else {
            None
        }
    });

    let window_hint = effective_app
        .as_ref()
        .map(|app_info| state.driver.focused_window_hint(app_info.pid));

    let cursor_active_id = if target_harness == Some(HarnessKind::Cursor) {
        crate::adapters::cursor::detect_active_cursor_composer(
            &state.watch_roots.cursor_user_dir,
            window_hint.as_ref().and_then(|h| h.window_title.as_deref()),
        )
    } else {
        None
    };

    let dismissed_ids = state.store.list_dismissed_branch_ids().unwrap_or_default();

    let mut fresh_candidates = {
        let mut path_cache = state
            .summary_by_path
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let search_id = terminal_hint
            .as_ref()
            .and_then(|h| h.session_id.as_deref())
            .or(cursor_active_id.as_deref())
            .filter(|id| !dismissed_ids.contains(*id));
        let mut page = SessionIndexer::scan_page_excluding(
            &state.watch_roots,
            target_harness,
            0,
            25,
            search_id,
            &dismissed_ids,
            &mut path_cache,
        );
        if page.sessions.is_empty() && search_id.is_some() {
            page = SessionIndexer::scan_page_excluding(
                &state.watch_roots,
                target_harness,
                0,
                25,
                None,
                &dismissed_ids,
                &mut path_cache,
            );
        }
        page.sessions
    };
    enrich_summaries_with_roots(
        &state.store,
        &mut fresh_candidates,
        Some(&state.watch_roots.codex_sessions),
        Some(&state.watch_roots.antigravity_brain),
        Some(&state.watch_roots.antigravity_cli_brain),
        Some(&state.watch_roots.cursor_user_dir),
    );
    if !fresh_candidates.is_empty() {
        merge_sessions_cache(&state.sessions_cache, fresh_candidates.clone());
    }

    let cached_summaries = if !fresh_candidates.is_empty() {
        fresh_candidates
    } else {
        let mut cached = state
            .sessions_cache
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        if !dismissed_ids.is_empty() {
            cached.retain(|s| !dismissed_ids.contains(&s.id));
        }
        cached
    };

    let (
        summoned_app_out,
        summoned_session_id_out,
        summoned_session_out,
        session_match_exact_out,
        needs_initial_position,
    ) = {
        let mut overlay = match state.overlay.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        let needs_pos = !overlay.has_positioned;
        overlay.has_positioned = true;
        overlay.last_shown_at = Some(std::time::Instant::now());
        let (a, sid, s, exact) = resolve_summon_state(
            &mut overlay,
            frontmost,
            &cached_summaries,
            terminal_hint.as_ref(),
            window_hint.as_ref(),
            cursor_active_id.as_deref(),
        );
        (a, sid, s, exact, needs_pos)
    };

    if needs_initial_position {
        resize_and_center_overlay(&window);
    } else {
        let _ = window.set_always_on_top(true);
        let _ = window.set_visible_on_all_workspaces(true);
    }
    let _ = window.show();
    let _ = window.set_focus();

    let ctx = OverlayContext {
        summoned_app: summoned_app_out,
        summoned_session_id: summoned_session_id_out,
        summoned_session: summoned_session_out,
        session_match_exact: session_match_exact_out,
        accessibility_trusted: state.driver.is_accessibility_trusted(),
    };
    let _ = app.emit("overlay-summoned", ctx);
}

pub(crate) fn show_overlay_for_action(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let state = app.state::<AppState>();
    let needs_initial_position = match state.overlay.lock() {
        Ok(mut overlay) => {
            let needs_pos = !overlay.has_positioned;
            overlay.has_positioned = true;
            overlay.last_shown_at = Some(std::time::Instant::now());
            needs_pos
        }
        Err(_) => false,
    };
    if needs_initial_position {
        resize_and_center_overlay(&window);
    } else {
        let _ = window.set_always_on_top(true);
        let _ = window.set_visible_on_all_workspaces(true);
    }
    let _ = window.show();
    let _ = window.set_focus();
}

pub(crate) fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let about_item = MenuItem::with_id(app, "about", "About NoteFork", true, None::<&str>)?;
    let check_update_item =
        MenuItem::with_id(app, "check_update", "Check for Updates", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let open_item = MenuItem::with_id(app, "open", "Open NoteFork", true, None::<&str>)?;
    let settings_item = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit NoteFork", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &about_item,
            &check_update_item,
            &sep1,
            &open_item,
            &settings_item,
            &sep2,
            &quit_item,
        ],
    )?;

    app.manage(TrayMenuHandles {
        check_update_item: Mutex::new(Some(check_update_item)),
    });

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("NoteFork")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "about" => {
                show_overlay_for_action(app);
                let _ = app.emit("tray-open-about", ());
            }
            "check_update" => {
                let state = app.state::<AppState>();
                let staged = state
                    .staged_update
                    .lock()
                    .ok()
                    .and_then(|mut guard| guard.take());
                if let Some(staged_update) = staged {
                    if crate::updater::spawn_apply_update_helper(&staged_update).is_ok() {
                        app.exit(0);
                        return;
                    }
                    set_tray_update_item_ready(app, false);
                }
                show_overlay_for_action(app);
                let _ = app.emit("tray-check-update", ());
            }
            "open" => toggle_overlay(app),
            "settings" => {
                show_overlay_for_action(app);
                let _ = app.emit("tray-open-settings", ());
            }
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

    #[cfg(target_os = "macos")]
    {
        // Keep `icons/tray-template.png` tracked in rustc's dep-info because
        // `tauri::include_image!` decodes via a proc-macro into an OUT_DIR file.
        const _TRAY_TEMPLATE_ICON_DEP: &[u8] = include_bytes!("../icons/tray-template.png");
        builder = builder.icon_templated(tauri::include_image!("icons/tray-template.png"));
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let _tray = builder.build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn macos_tray_template_icon_is_retina_monochrome_alpha_silhouette() {
        let icon = tauri::include_image!("icons/tray-template.png");
        assert_eq!(icon.width(), 44);
        assert_eq!(icon.height(), 44);
        let rgba = icon.rgba();
        assert_eq!(rgba.len(), 44 * 44 * 4);

        let mut opaque_pixels = 0usize;
        let mut transparent_pixels = 0usize;
        for px in rgba.chunks_exact(4) {
            assert_eq!((px[0], px[1], px[2]), (0, 0, 0));
            if px[3] == 255 {
                opaque_pixels += 1;
            } else if px[3] == 0 {
                transparent_pixels += 1;
            }
        }
        assert!(opaque_pixels > 100, "template icon should contain visible glyph pixels");
        assert!(
            transparent_pixels > 500,
            "template icon should have transparent margins for macOS menu bar"
        );
    }
}

