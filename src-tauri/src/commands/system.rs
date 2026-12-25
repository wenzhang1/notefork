use std::sync::Arc;

use tauri::{AppHandle, State};
use tauri_plugin_global_shortcut::GlobalShortcutExt;

use crate::commands::{hide_main_window, normalize_shortcut};
use crate::macos::TerminalApp;
use crate::models::UserPreferences;
use crate::state::AppState;
use crate::updater::{self, UpdateCheckResult, UpdateDownloadResult};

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
