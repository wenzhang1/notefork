use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::Value;

use super::discovery::{
    discover_antigravity_transcripts_for_roots, discover_cursor_transcripts,
    extract_antigravity_session_id, extract_json_session_id, NormalizedRoots,
};
use super::{IncrementalTailer, Result, WatchRoots, WatcherEvent};
use crate::adapters::cursor;
use crate::models::HarnessKind;

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(150);

pub struct SessionWatcher {
    _watcher: RecommendedWatcher,
    stop_tx: mpsc::Sender<WatcherMsg>,
    worker: Option<JoinHandle<()>>,
}

enum WatcherMsg {
    FsEvent(notify::Result<notify::Event>),
    Stop,
}

impl SessionWatcher {
    pub fn start(
        roots: WatchRoots,
        on_event: impl Fn(WatcherEvent) + Send + 'static,
    ) -> Result<SessionWatcher> {
        let known_antigravity_ids: HashSet<String> =
            discover_antigravity_transcripts_for_roots(&roots.antigravity_brain_roots())
                .into_iter()
                .map(|(id, _path)| id)
                .collect();
        let mut known_cursor_ids: HashSet<String> =
            discover_cursor_transcripts(&roots.cursor_projects)
                .into_iter()
                .map(|(id, _path)| id)
                .collect();
        for (id, _path, _mtime) in cursor::discover_molten_sessions(&roots.cursor_user_dir) {
            known_cursor_ids.insert(id);
        }

        let normalized_roots = NormalizedRoots::from_watch_roots(&roots);

        let (tx, rx) = mpsc::channel();
        let event_tx = tx.clone();
        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = event_tx.send(WatcherMsg::FsEvent(res));
        })?;

        for dir in [
            &roots.claude_projects,
            &roots.codex_sessions,
            &roots.antigravity_brain,
            &roots.antigravity_cli_brain,
            &roots.cursor_projects,
        ] {
            if dir.is_dir() {
                watcher.watch(dir, RecursiveMode::Recursive)?;
            }
        }
        if let Some(molten_dir) = cursor::molten_dir_from_user_dir(&roots.cursor_user_dir) {
            if molten_dir.is_dir() {
                let _ = watcher.watch(&molten_dir, RecursiveMode::NonRecursive);
            }
        }

        let worker = thread::Builder::new()
            .name("notefork-session-watcher".to_string())
            .spawn(move || {
                run_debounce_loop(
                    rx,
                    normalized_roots,
                    known_antigravity_ids,
                    known_cursor_ids,
                    on_event,
                );
            })?;

        Ok(SessionWatcher {
            _watcher: watcher,
            stop_tx: tx,
            worker: Some(worker),
        })
    }
}

impl Drop for SessionWatcher {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(WatcherMsg::Stop);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_debounce_loop(
    rx: mpsc::Receiver<WatcherMsg>,
    roots: NormalizedRoots,
    mut known_antigravity_ids: HashSet<String>,
    mut known_cursor_ids: HashSet<String>,
    on_event: impl Fn(WatcherEvent) + Send + 'static,
) {
    let mut pending: HashMap<PathBuf, Instant> = HashMap::new();
    let mut tailer = IncrementalTailer::new();

    loop {
        let msg = if let Some(&earliest) = pending.values().min() {
            let now = Instant::now();
            if earliest <= now {
                flush_ready_paths(
                    &mut pending,
                    now,
                    &roots,
                    &mut known_antigravity_ids,
                    &mut known_cursor_ids,
                    &mut tailer,
                    &on_event,
                );
                continue;
            }
            match rx.recv_timeout(earliest - now) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    flush_ready_paths(
                        &mut pending,
                        Instant::now(),
                        &roots,
                        &mut known_antigravity_ids,
                        &mut known_cursor_ids,
                        &mut tailer,
                        &on_event,
                    );
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(msg) => msg,
                Err(_) => break,
            }
        };

        match msg {
            WatcherMsg::Stop => break,
            WatcherMsg::FsEvent(Ok(event)) => {
                if matches!(event.kind, EventKind::Access(_)) {
                    continue;
                }
                let deadline = Instant::now() + DEBOUNCE_WINDOW;
                for raw_path in event.paths {
                    if let Some((_harness, normalized_path)) = roots.classify(&raw_path) {
                        pending.insert(normalized_path, deadline);
                    }
                }
            }
            WatcherMsg::FsEvent(Err(_err)) => {}
        }
    }
}

fn flush_ready_paths(
    pending: &mut HashMap<PathBuf, Instant>,
    now: Instant,
    roots: &NormalizedRoots,
    known_antigravity_ids: &mut HashSet<String>,
    known_cursor_ids: &mut HashSet<String>,
    tailer: &mut IncrementalTailer,
    on_event: &impl Fn(WatcherEvent),
) {
    let ready_paths: Vec<PathBuf> = pending
        .iter()
        .filter_map(|(path, &deadline)| (deadline <= now).then(|| path.clone()))
        .collect();

    for path in ready_paths {
        pending.remove(&path);
        if !path.is_file() {
            continue;
        }
        let Some((harness, normalized_path)) = roots.classify(&path) else {
            continue;
        };

        match harness {
            HarnessKind::Antigravity => {
                let Some(session_id) = extract_antigravity_session_id(&normalized_path) else {
                    continue;
                };
                if known_antigravity_ids.insert(session_id.clone()) {
                    on_event(WatcherEvent::NewAntigravitySession {
                        session_id: session_id.clone(),
                        path: normalized_path.clone(),
                    });
                }
                if let Ok(lines) = tailer.read_new_complete_lines(&normalized_path) {
                    if !lines.is_empty() {
                        on_event(WatcherEvent::SessionUpdated {
                            harness,
                            session_id,
                            path: normalized_path,
                        });
                    }
                }
            }
            HarnessKind::Cursor => {
                if roots.is_molten_index_path(&normalized_path) {
                    let molten_sessions = cursor::discover_molten_sessions(&roots.cursor_user_dir);
                    let mut emitted_any = false;
                    for (session_id, molten_path, _mtime) in &molten_sessions {
                        if known_cursor_ids.insert(session_id.clone()) {
                            on_event(WatcherEvent::NewCursorSession {
                                session_id: session_id.clone(),
                                path: molten_path.clone(),
                            });
                            on_event(WatcherEvent::SessionUpdated {
                                harness,
                                session_id: session_id.clone(),
                                path: molten_path.clone(),
                            });
                            emitted_any = true;
                        }
                    }
                    if !emitted_any {
                        if let Some((session_id, molten_path, _mtime)) = molten_sessions.first() {
                            on_event(WatcherEvent::SessionUpdated {
                                harness,
                                session_id: session_id.clone(),
                                path: molten_path.clone(),
                            });
                        }
                    }
                    continue;
                }
                let Some(session_id) = normalized_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                else {
                    continue;
                };
                if known_cursor_ids.insert(session_id.clone()) {
                    on_event(WatcherEvent::NewCursorSession {
                        session_id: session_id.clone(),
                        path: normalized_path.clone(),
                    });
                }
                if let Ok(lines) = tailer.read_new_complete_lines(&normalized_path) {
                    if !lines.is_empty() {
                        on_event(WatcherEvent::SessionUpdated {
                            harness,
                            session_id,
                            path: normalized_path,
                        });
                    }
                }
            }
            HarnessKind::Claude | HarnessKind::Codex => {
                if let Ok(lines) = tailer.read_new_complete_lines(&normalized_path) {
                    if !lines.is_empty() {
                        let session_id = match harness {
                            HarnessKind::Claude => extract_json_session_id(&normalized_path, |val| {
                                val.get("sessionId").and_then(Value::as_str)
                            }),
                            HarnessKind::Codex => extract_json_session_id(&normalized_path, |val| {
                                (val.get("type").and_then(Value::as_str) == Some("session_meta"))
                                    .then(|| val.get("payload"))
                                    .flatten()
                                    .and_then(|p| p.get("id").or_else(|| p.get("session_id")))
                                    .and_then(Value::as_str)
                            }),
                            HarnessKind::Antigravity | HarnessKind::Cursor => unreachable!(),
                        };
                        on_event(WatcherEvent::SessionUpdated {
                            harness,
                            session_id,
                            path: normalized_path,
                        });
                    }
                }
            }
        }
    }
}
