pub mod adapters;
pub mod git;
pub mod models;
pub mod store;
pub mod watcher;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .run(tauri::generate_context!())
        .expect("error while running NoteFork");
}
