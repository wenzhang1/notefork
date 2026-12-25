use std::path::{Path, PathBuf};
use std::time::SystemTime;

use thiserror::Error;

use crate::models::HarnessKind;

mod debounce;
mod discovery;
mod indexer;
mod tailer;

#[cfg(test)]
mod tests;

pub use debounce::SessionWatcher;
pub use indexer::SessionIndexer;
pub use tailer::IncrementalTailer;

pub const MAX_SESSIONS_PER_HARNESS: usize = 20;

#[derive(Debug, Clone)]
pub struct CatalogEntry {
    pub mtime: SystemTime,
    pub harness: HarnessKind,
    pub path: PathBuf,
}

#[derive(Debug, Error)]
pub enum WatcherError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("notify error: {0}")]
    Notify(#[from] notify::Error),
}

pub type Result<T> = std::result::Result<T, WatcherError>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WatchRoots {
    pub claude_projects: PathBuf,
    pub codex_sessions: PathBuf,
    pub antigravity_brain: PathBuf,
    /// `agy` CLI transcripts live under `~/.gemini/antigravity-cli/brain`.
    pub antigravity_cli_brain: PathBuf,
    pub cursor_projects: PathBuf,
    pub cursor_user_dir: PathBuf,
}

impl WatchRoots {
    pub fn antigravity_brain_roots(&self) -> Vec<&Path> {
        let mut roots = Vec::new();
        if !self.antigravity_brain.as_os_str().is_empty() {
            roots.push(self.antigravity_brain.as_path());
        }
        if !self.antigravity_cli_brain.as_os_str().is_empty() {
            roots.push(self.antigravity_cli_brain.as_path());
        }
        roots
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatcherEvent {
    SessionUpdated {
        harness: HarnessKind,
        session_id: String,
        path: PathBuf,
    },
    NewAntigravitySession {
        session_id: String,
        path: PathBuf,
    },
    NewCursorSession {
        session_id: String,
        path: PathBuf,
    },
}

