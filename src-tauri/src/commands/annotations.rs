use tauri::State;

use crate::models::{Annotation, Bookmark};
use crate::state::AppState;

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
