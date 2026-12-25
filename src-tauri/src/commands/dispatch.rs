use std::sync::Arc;

use chrono::Utc;
use tauri::{AppHandle, State};
use uuid::Uuid;

use crate::commands::hide_main_window;
use crate::macos::{self, DispatchRequest, PlatformDriver, TerminalApp};
use crate::models::{DispatchResult, DispatchStatus, HarnessKind, OverlayContext};
use crate::state::AppState;
use crate::store::Store;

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
