pub mod adapters;
pub mod commands;
pub mod git;
pub mod macos;
pub mod models;
pub mod state;
pub mod store;
pub mod updater;
pub mod watcher;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::commands::{
    enrich_summaries_with_roots, ensure_initial_scan, parse_session_summary,
    upsert_session_cache_entry, AppState, OverlayState, SessionDetailCache,
};
use crate::macos::{ActiveTerminalHint, MacOsDriver, WindowFocusHint, NOTEFORK_BUNDLE_ID};
use crate::models::{FrontmostApp, HarnessKind, OverlayContext, SessionSummary};
use crate::store::Store;
use crate::watcher::{SessionIndexer, SessionWatcher, WatchRoots, WatcherEvent};

struct WatcherGuard(#[allow(dead_code)] Mutex<Option<SessionWatcher>>);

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

#[derive(Debug, Clone)]
struct SummonMatch {
    session: SessionSummary,
    is_exact: bool,
}

fn normalize_title_for_match(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        let mapped = match ch {
            '（' => '(',
            '）' => ')',
            '：' => ':',
            '—' | '–' => '-',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        if mapped == ' ' {
            if !prev_space && !out.ends_with('(') {
                out.push(' ');
                prev_space = true;
            }
        } else {
            // Normalize spacing around parens so `Discussion（copied）` and `Discussion (copied)` match equally.
            if (mapped == '(' || mapped == ')') && out.ends_with(' ') {
                out.pop();
            }
            for lc in mapped.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn score_texts_against_sessions(
    summaries: &[SessionSummary],
    harness: HarnessKind,
    texts: &[String],
    require_unique: bool,
) -> Option<SessionSummary> {
    if texts.is_empty() {
        return None;
    }

    let mut matched_ids: Vec<((u8, usize), &SessionSummary)> = Vec::new();
    for summary in summaries.iter().filter(|s| s.harness == harness) {
        let norm_title = normalize_title_for_match(&summary.title);
        let title_chars = norm_title.chars().count();
        if title_chars < 4 {
            continue;
        }
        let mut best_tier = 0u8;
        for text in texts {
            let tier = if *text == norm_title {
                3
            } else if text.contains(&norm_title) {
                2
            } else if let Some(prefix) = text
                .strip_suffix('…')
                .or_else(|| text.strip_suffix("..."))
                .map(str::trim)
            {
                if prefix.chars().count() >= 10 && norm_title.starts_with(prefix) {
                    1
                } else {
                    0
                }
            } else {
                0
            };
            if tier > best_tier {
                best_tier = tier;
            }
        }
        if best_tier > 0 {
            matched_ids.push(((best_tier, title_chars), summary));
        }
    }

    if matched_ids.is_empty() {
        return None;
    }
    if require_unique && matched_ids.len() > 1 {
        return None;
    }
    matched_ids
        .into_iter()
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, s)| s.clone())
}

fn match_session_by_window_hint(
    summaries: &[SessionSummary],
    harness: HarnessKind,
    hint: &WindowFocusHint,
) -> Option<SessionSummary> {
    // 1. Focused window title (highest confidence; skip generic app names).
    if let Some(ref wt) = hint.window_title {
        let norm = normalize_title_for_match(wt);
        if norm.chars().count() >= 4
            && !matches!(
                norm.as_str(),
                "antigravity"
                    | "cursor"
                    | "grok build"
                    | "codex"
                    | "openai codex"
                    | "claude"
                    | "claude desktop"
            )
        {
            if let Some(hit) = score_texts_against_sessions(summaries, harness, &[norm], false) {
                return Some(hit);
            }
        }
    }

    // 2. High-signal active-pane / selected-item texts (excludes unselected sidebar list items).
    let primary_norm: Vec<String> = hint
        .primary_texts
        .iter()
        .map(|t| normalize_title_for_match(t))
        .filter(|t| t.chars().count() >= 4)
        .collect();
    if let Some(hit) = score_texts_against_sessions(summaries, harness, &primary_norm, false) {
        return Some(hit);
    }

    // 3. Fallback to general visible texts ONLY when a single unique session matches
    //    (prevents unselected sidebar lists containing multiple chats from hijacking the match).
    let visible_norm: Vec<String> = hint
        .visible_texts
        .iter()
        .map(|t| normalize_title_for_match(t))
        .filter(|t| t.chars().count() >= 4)
        .collect();
    score_texts_against_sessions(summaries, harness, &visible_norm, true)
}

fn match_summoned_session(
    effective_app: Option<&FrontmostApp>,
    summaries: &[SessionSummary],
    terminal_hint: Option<&ActiveTerminalHint>,
    window_hint: Option<&WindowFocusHint>,
    cursor_active_id: Option<&str>,
) -> Option<SummonMatch> {
    let app = effective_app?;
    if summaries.is_empty() {
        return None;
    }

    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    if bid.contains("antigravity") || name.contains("antigravity") {
        if let Some(wh) = window_hint {
            if let Some(exact) = match_session_by_window_hint(summaries, HarnessKind::Antigravity, wh)
            {
                return Some(SummonMatch {
                    session: exact,
                    is_exact: true,
                });
            }
        }
        return summaries
            .iter()
            .find(|s| s.harness == HarnessKind::Antigravity)
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }
    if bid == crate::macos::CURSOR_BUNDLE_ID
        || bid.contains("cursor")
        || name.contains("cursor")
        || name.contains("grok build")
    {
        if let Some(cid) = cursor_active_id {
            if let Some(exact) = summaries
                .iter()
                .find(|s| s.harness == HarnessKind::Cursor && s.id == cid)
            {
                return Some(SummonMatch {
                    session: exact.clone(),
                    is_exact: true,
                });
            }
        }
        if let Some(wh) = window_hint {
            if let Some(exact) = match_session_by_window_hint(summaries, HarnessKind::Cursor, wh) {
                return Some(SummonMatch {
                    session: exact,
                    is_exact: true,
                });
            }
        }
        return summaries
            .iter()
            .find(|s| s.harness == HarnessKind::Cursor)
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }
    if crate::macos::is_codex_desktop_app(app) {
        if let Some(wh) = window_hint {
            if let Some(exact) = match_session_by_window_hint(summaries, HarnessKind::Codex, wh) {
                return Some(SummonMatch {
                    session: exact,
                    is_exact: true,
                });
            }
        }
        return summaries
            .iter()
            .find(|s| s.harness == HarnessKind::Codex)
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }
    if crate::macos::is_claude_desktop_app(app) {
        if let Some(wh) = window_hint {
            if let Some(exact) = match_session_by_window_hint(summaries, HarnessKind::Claude, wh) {
                return Some(SummonMatch {
                    session: exact,
                    is_exact: true,
                });
            }
        }
        return summaries
            .iter()
            .find(|s| s.harness == HarnessKind::Claude)
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }
    if crate::macos::is_terminal_app(app) {
        if let Some(hint) = terminal_hint {
            // 1. Exact session UUID from `codex resume <uuid>`, `claude --resume <id>`, or writer lock
            if let Some(sid) = hint.session_id.as_deref() {
                if let Some(exact) = summaries
                    .iter()
                    .find(|s| s.id == sid && hint.harness.is_none_or(|h| s.harness == h))
                {
                    return Some(SummonMatch {
                        session: exact.clone(),
                        is_exact: true,
                    });
                }
            }
            // 2. Exact harness + cwd match
            if let (Some(h), Some(cwd)) = (hint.harness, hint.cwd.as_deref()) {
                if let Some(by_cwd) = summaries
                    .iter()
                    .find(|s| s.harness == h && s.cwd == cwd)
                {
                    return Some(SummonMatch {
                        session: by_cwd.clone(),
                        is_exact: true,
                    });
                }
            }
            // 3. Newest session for the detected harness (Codex vs Claude)
            if let Some(h) = hint.harness {
                if let Some(by_harness) = summaries.iter().find(|s| s.harness == h) {
                    return Some(SummonMatch {
                        session: by_harness.clone(),
                        is_exact: true,
                    });
                }
            }
        }
        if let Some(wh) = window_hint {
            if let Some(ref wt) = wh.window_title {
                let wt_lc = wt.to_ascii_lowercase();
                if let Some(by_title) = summaries.iter().find(|s| {
                    matches!(s.harness, HarnessKind::Claude | HarnessKind::Codex)
                        && !s.cwd.is_empty()
                        && std::path::Path::new(&s.cwd)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_ascii_lowercase())
                            .is_some_and(|base| base.len() >= 3 && wt_lc.contains(&base))
                }) {
                    return Some(SummonMatch {
                        session: by_title.clone(),
                        is_exact: true,
                    });
                }
            }
        }
        return summaries
            .iter()
            .find(|s| matches!(s.harness, HarnessKind::Claude | HarnessKind::Codex))
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }

    None
}

#[allow(dead_code)]
fn match_summoned_session_id(
    effective_app: Option<&FrontmostApp>,
    summaries: &[SessionSummary],
) -> Option<String> {
    match_summoned_session(effective_app, summaries, None, None, None).map(|m| m.session.id)
}

fn resolve_summon_state(
    overlay: &mut OverlayState,
    frontmost: Option<FrontmostApp>,
    cached_summaries: &[SessionSummary],
    terminal_hint: Option<&ActiveTerminalHint>,
    window_hint: Option<&WindowFocusHint>,
    cursor_active_id: Option<&str>,
) -> (Option<FrontmostApp>, Option<String>, Option<SessionSummary>, bool) {
    if let Some(app_info) = frontmost.filter(|a| a.bundle_id != NOTEFORK_BUNDLE_ID) {
        overlay.summoned_app = Some(app_info);
    }
    let matched = match_summoned_session(
        overlay.summoned_app.as_ref(),
        cached_summaries,
        terminal_hint,
        window_hint,
        cursor_active_id,
    );
    let is_exact = matched.as_ref().is_some_and(|m| m.is_exact);
    overlay.session_match_exact = is_exact;
    overlay.summoned_session_id = matched
        .as_ref()
        .filter(|m| m.is_exact)
        .map(|m| m.session.id.clone());
    overlay.summoned_session = matched.map(|m| m.session);
    (
        overlay.summoned_app.clone(),
        overlay.summoned_session_id.clone(),
        overlay.summoned_session.clone(),
        overlay.session_match_exact,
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
        crate::commands::merge_sessions_cache(&state.sessions_cache, fresh_candidates.clone());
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

fn show_overlay_for_action(app: &AppHandle) {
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

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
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
        let mut agy_orig = summary("agy-orig", HarnessKind::Antigravity, "2026-12-22T03:00:00Z");
        agy_orig.title = "AI Coding Tools Feature Discussion".to_string();
        let mut agy_copy = summary("agy-copy", HarnessKind::Antigravity, "2026-12-22T01:00:00Z");
        agy_copy.title = "AI Coding Tools Feature Discussion（copied）".to_string();

        let cached = vec![
            summary("ghostty-codex", HarnessKind::Codex, "2026-12-22T02:00:00Z"),
            agy_orig,
            agy_copy,
        ];

        let mut overlay = OverlayState {
            summoned_app: Some(FrontmostApp {
                bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
                pid: 100,
                name: "Antigravity".to_string(),
            }),
            summoned_session_id: None,
            summoned_session: None,
            session_match_exact: false,
            current_hotkey: Some("Option+Space".to_string()),
            ..OverlayState::default()
        };

        // Without window hint: mtime fallback does NOT falsely lock summoned_session_id
        let (app_out, sid_out, sess_out, exact_out) = resolve_summon_state(
            &mut overlay,
            Some(FrontmostApp {
                bundle_id: NOTEFORK_BUNDLE_ID.to_string(),
                pid: 200,
                name: "NoteFork".to_string(),
            }),
            &cached,
            None,
            None,
            None,
        );
        assert_eq!(app_out.as_ref().map(|a| a.bundle_id.as_str()), Some(ANTIGRAVITY_BUNDLE_ID));
        assert_eq!(sid_out, None);
        assert!(!exact_out);
        assert_eq!(sess_out.as_ref().map(|s| s.id.as_str()), Some("agy-orig"));

        // With window hint showing the copied chat title: longest match wins ("(copied)" beats base title!)
        let copy_hint = WindowFocusHint {
            window_title: Some("AI Coding Tools Feature Discussion (copied) - Antigravity".to_string()),
            primary_texts: vec![],
            visible_texts: vec![],
        };
        let (_app_c, sid_c, sess_c, exact_c) = resolve_summon_state(
            &mut overlay,
            None,
            &cached,
            None,
            Some(&copy_hint),
            None,
        );
        assert!(exact_c);
        assert_eq!(sid_c.as_deref(), Some("agy-copy"));
        assert_eq!(sess_c.as_ref().map(|s| s.id.as_str()), Some("agy-copy"));

        // When main pane header shows original title while unselected sidebar lists BOTH original and copied,
        // primary_texts wins cleanly and does NOT let unselected sidebar "(copied)" hijack the match!
        let orig_active_hint = WindowFocusHint {
            window_title: Some("Antigravity".to_string()),
            primary_texts: vec!["AI Coding Tools Feature Discussion".to_string()],
            visible_texts: vec![
                "AI Coding Tools Feature Discussion".to_string(),
                "AI Coding Tools Feature Discussion (copied)".to_string(),
            ],
        };
        let (_app_o, sid_o, sess_o, exact_o) = resolve_summon_state(
            &mut overlay,
            None,
            &cached,
            None,
            Some(&orig_active_hint),
            None,
        );
        assert!(exact_o);
        assert_eq!(sid_o.as_deref(), Some("agy-orig"));
        assert_eq!(sess_o.as_ref().map(|s| s.id.as_str()), Some("agy-orig"));

        // Switching frontmost to Ghostty updates both app and matched session.
        let (app_out2, sid_out2, sess_out2, exact_out2) = resolve_summon_state(
            &mut overlay,
            Some(FrontmostApp {
                bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                pid: 300,
                name: "Ghostty".to_string(),
            }),
            &cached,
            Some(&ActiveTerminalHint {
                harness: Some(HarnessKind::Codex),
                session_id: Some("ghostty-codex".to_string()),
                cwd: None,
            }),
            None,
            None,
        );
        assert_eq!(app_out2.as_ref().map(|a| a.bundle_id.as_str()), Some(GHOSTTY_BUNDLE_ID));
        assert!(exact_out2);
        assert_eq!(sid_out2.as_deref(), Some("ghostty-codex"));
        assert_eq!(sess_out2.as_ref().map(|s| s.id.as_str()), Some("ghostty-codex"));
    }

    #[test]
    fn match_summoned_session_prefers_exact_ghostty_codex_resume_uuid_and_harness_hint() {
        let mut s_claude = summary("claude-newest", HarnessKind::Claude, "2026-12-22T05:00:00Z");
        s_claude.cwd = "/workspace/app".to_string();
        let mut s_codex_a = summary(
            "01a278eb-95d3-7ee2-af0a-805ac2ad95b1",
            HarnessKind::Codex,
            "2026-12-22T03:00:00Z",
        );
        s_codex_a.cwd = "/workspace/sports".to_string();
        let mut s_codex_b = summary(
            "01a29999-95d3-7ee2-af0a-805ac2ad95b1",
            HarnessKind::Codex,
            "2026-12-22T04:00:00Z",
        );
        s_codex_b.cwd = "/workspace/other".to_string();

        let list = vec![s_claude, s_codex_b, s_codex_a];
        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 99,
            name: "Ghostty".to_string(),
        };

        // Even though Claude is newer, exact Codex UUID hint picks the exact Codex session!
        let exact_hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Codex),
            session_id: Some("01a278eb-95d3-7ee2-af0a-805ac2ad95b1".to_string()),
            cwd: None,
        };
        let matched =
            match_summoned_session(Some(&ghostty), &list, Some(&exact_hint), None, None).unwrap();
        assert!(matched.is_exact);
        assert_eq!(matched.session.id, "01a278eb-95d3-7ee2-af0a-805ac2ad95b1");

        // Without UUID, Codex + cwd hint picks the matching Codex session by cwd!
        let cwd_hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Codex),
            session_id: None,
            cwd: Some("/workspace/sports".to_string()),
        };
        let matched_cwd =
            match_summoned_session(Some(&ghostty), &list, Some(&cwd_hint), None, None).unwrap();
        assert!(matched_cwd.is_exact);
        assert_eq!(matched_cwd.session.id, "01a278eb-95d3-7ee2-af0a-805ac2ad95b1");

        // Cursor active composer ID picks older open chat instead of newest Cursor chat!
        let cursor_list = vec![
            summary("cur-newest", HarnessKind::Cursor, "2026-12-22T06:00:00Z"),
            summary("cur-active", HarnessKind::Cursor, "2026-12-22T04:00:00Z"),
        ];
        let cursor_app = FrontmostApp {
            bundle_id: crate::macos::CURSOR_BUNDLE_ID.to_string(),
            pid: 101,
            name: "Grok Build".to_string(),
        };
        let matched_cur = match_summoned_session(
            Some(&cursor_app),
            &cursor_list,
            None,
            None,
            Some("cur-active"),
        )
        .unwrap();
        assert!(matched_cur.is_exact);
        assert_eq!(matched_cur.session.id, "cur-active");
    }

    #[test]
    fn match_summoned_session_uses_exact_claude_session_id_over_newer_same_cwd_session() {
        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 99,
            name: "Ghostty".to_string(),
        };
        // Newer session2 sorts first; session1 is the conversation the user switched back to.
        let mut session2 = summary("session2", HarnessKind::Claude, "2026-12-24T06:00:00Z");
        session2.cwd = "/workspace/notefork".to_string();
        let mut session1 = summary("session1", HarnessKind::Claude, "2026-12-24T05:00:00Z");
        session1.cwd = "/workspace/notefork".to_string();
        let list = vec![session2, session1];

        let hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Claude),
            session_id: Some("session1".to_string()),
            cwd: Some("/workspace/notefork".to_string()),
        };
        let matched =
            match_summoned_session(Some(&ghostty), &list, Some(&hint), None, None).unwrap();
        assert!(matched.is_exact);
        assert_eq!(matched.session.id, "session1");
    }

    #[test]
    fn match_summoned_session_exact_antigravity_hint_selects_cli_session_in_ghostty() {
        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 99,
            name: "Ghostty".to_string(),
        };
        let mut app_session =
            summary("app-session", HarnessKind::Antigravity, "2026-12-24T06:00:00Z");
        app_session.cwd = "/workspace/notefork".to_string();
        let mut cli_session =
            summary("cli-session", HarnessKind::Antigravity, "2026-12-24T05:00:00Z");
        cli_session.cwd = "/workspace/notefork".to_string();
        let list = vec![app_session, cli_session];

        let hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Antigravity),
            session_id: Some("cli-session".to_string()),
            cwd: Some("/workspace/notefork".to_string()),
        };
        let matched =
            match_summoned_session(Some(&ghostty), &list, Some(&hint), None, None).unwrap();
        assert!(matched.is_exact);
        assert_eq!(matched.session.id, "cli-session");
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
        let iterm2 = FrontmostApp {
            bundle_id: crate::macos::ITERM2_BUNDLE_ID.to_string(),
            pid: 7,
            name: "iTerm2".to_string(),
        };

        assert_eq!(match_summoned_session_id(Some(&ghostty), &only_agy), None);
        assert_eq!(match_summoned_session_id(Some(&agy), &only_claude), None);
        assert_eq!(match_summoned_session_id(Some(&finder), &both), None);
        assert_eq!(match_summoned_session_id(Some(&chrome), &both), None);
        assert_eq!(
            match_summoned_session_id(Some(&vscode), &both).as_deref(),
            Some("c-1")
        );
        assert_eq!(
            match_summoned_session_id(Some(&iterm2), &both).as_deref(),
            Some("c-1")
        );
        assert_eq!(match_summoned_session_id(None, &both), None);

        // Codex Desktop & Claude Desktop match their own harness by window title
        let mut codex_a = summary("cx-a", HarnessKind::Codex, "2026-12-22T02:00:00Z");
        codex_a.title = "Refactor payment service".to_string();
        let mut codex_b = summary("cx-b", HarnessKind::Codex, "2026-12-22T01:00:00Z");
        codex_b.title = "Fix auth token refresh".to_string();
        let mut claude_a = summary("cl-a", HarnessKind::Claude, "2026-12-22T02:00:00Z");
        claude_a.title = "Design GraphQL schema".to_string();
        let desktop_sessions = vec![codex_a, codex_b, claude_a];

        let codex_desktop = FrontmostApp {
            bundle_id: crate::macos::CODEX_DESKTOP_BUNDLE_ID.to_string(),
            pid: 8,
            name: "Codex".to_string(),
        };
        let codex_wh = crate::macos::WindowFocusHint {
            window_title: Some("Fix auth token refresh".to_string()),
            ..Default::default()
        };
        let codex_hit = match_summoned_session(
            Some(&codex_desktop),
            &desktop_sessions,
            None,
            Some(&codex_wh),
            None,
        )
        .expect("matches Codex Desktop by window title");
        assert_eq!(codex_hit.session.id, "cx-b");
        assert!(codex_hit.is_exact);

        let claude_desktop = FrontmostApp {
            bundle_id: crate::macos::CLAUDE_DESKTOP_BUNDLE_ID.to_string(),
            pid: 9,
            name: "Claude".to_string(),
        };
        let claude_wh = crate::macos::WindowFocusHint {
            window_title: Some("Design GraphQL schema".to_string()),
            ..Default::default()
        };
        let claude_hit = match_summoned_session(
            Some(&claude_desktop),
            &desktop_sessions,
            None,
            Some(&claude_wh),
            None,
        )
        .expect("matches Claude Desktop by window title");
        assert_eq!(claude_hit.session.id, "cl-a");
        assert!(claude_hit.is_exact);

        let with_cursor = vec![
            summary("c-1", HarnessKind::Claude, "2026-12-22T02:00:00Z"),
            summary("cur-1", HarnessKind::Cursor, "2026-12-22T01:00:00Z"),
        ];
        let grok_build = FrontmostApp {
            bundle_id: crate::macos::CURSOR_BUNDLE_ID.to_string(),
            pid: 6,
            name: "Grok Build".to_string(),
        };
        assert_eq!(
            match_summoned_session_id(Some(&grok_build), &with_cursor).as_deref(),
            Some("cur-1")
        );
    }
}
