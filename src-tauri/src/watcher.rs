use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::Value;
use thiserror::Error;

use crate::adapters::{antigravity, codex, cursor, parse_complete_lines, parse_summary_fast};
use crate::models::{HarnessKind, SessionPage, SessionSummary};

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(150);
const SESSION_ID_SCAN_LINES: usize = 32;
pub const MAX_SESSIONS_PER_HARNESS: usize = 20;
const MAX_SEARCH_SCAN_ENTRIES: usize = 250;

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

/// Tracks per-file byte offsets so JSONL logs can be tailed incrementally without
/// splitting multi-byte UTF-8 sequences or partial trailing JSON lines.
#[derive(Debug, Default)]
pub struct IncrementalTailer {
    offsets: HashMap<PathBuf, u64>,
}

impl IncrementalTailer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read_new_complete_lines(&mut self, path: &Path) -> Result<Vec<Vec<u8>>> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();

        let mut offset = self.offsets.get(path).copied().unwrap_or(0);
        if file_len < offset {
            offset = 0;
        }

        if file_len == offset {
            self.offsets.insert(path.to_path_buf(), offset);
            return Ok(Vec::new());
        }

        file.seek(SeekFrom::Start(offset))?;
        let mut buf = Vec::with_capacity((file_len - offset) as usize);
        file.read_to_end(&mut buf)?;

        let (lines, consumed) = parse_complete_lines(&buf);
        self.offsets
            .insert(path.to_path_buf(), offset + consumed as u64);

        Ok(lines.into_iter().map(|line| line.to_vec()).collect())
    }
}

pub struct SessionIndexer;

impl SessionIndexer {
    /// Scans all existing harness root directories and returns discovered sessions
    /// sorted newest-first by `updated_at`. Missing roots and unreadable/corrupt files
    /// are skipped gracefully. Uses bounded fast summary scanning capped at
    /// `MAX_SESSIONS_PER_HARNESS` newest files per harness by mtime so multi-GB
    /// histories index in milliseconds instead of minutes.
    pub fn scan_all(roots: &WatchRoots) -> Vec<SessionSummary> {
        Self::scan_all_with_limit(roots, MAX_SESSIONS_PER_HARNESS)
    }

    pub fn scan_all_with_limit(roots: &WatchRoots, max_per_harness: usize) -> Vec<SessionSummary> {
        let mut summaries = Vec::new();

        let mut claude_files = Vec::new();
        collect_jsonl_files(&roots.claude_projects, true, &mut claude_files);
        for path in newest_by_mtime(claude_files, max_per_harness) {
            if let Ok(summary) = parse_summary_fast(HarnessKind::Claude, &path) {
                summaries.push(summary);
            }
        }

        let mut codex_files = Vec::new();
        collect_jsonl_files(&roots.codex_sessions, false, &mut codex_files);
        let codex_subagent_ids = codex::load_codex_subagent_ids(&roots.codex_sessions);
        codex_files.retain(|path| {
            codex::extract_codex_uuid_from_path(path)
                .is_none_or(|uid| !codex_subagent_ids.contains(uid))
        });
        for path in newest_by_mtime(codex_files, max_per_harness) {
            if let Ok(summary) = parse_summary_fast(HarnessKind::Codex, &path) {
                summaries.push(summary);
            }
        }

        let agy_roots = roots.antigravity_brain_roots();
        let agy_meta = antigravity::load_antigravity_metadata_for_brains(&agy_roots);
        let agy_files: Vec<PathBuf> =
            discover_antigravity_transcripts_for_roots(&agy_roots)
                .into_iter()
                .filter(|(id, _path)| !agy_meta.get(id).is_some_and(|m| m.is_subagent))
                .map(|(_id, path)| path)
                .collect();
        for path in newest_by_mtime(agy_files, max_per_harness) {
            if let Ok(summary) = parse_summary_fast(HarnessKind::Antigravity, &path) {
                summaries.push(summary);
            }
        }

        let cursor_meta = cursor::load_cursor_metadata(&roots.cursor_user_dir);
        let cursor_archived = cursor::load_molten_archived_ids(&roots.cursor_user_dir);
        let mut cursor_candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
        let mut seen_cursor_ids = HashSet::new();
        for (id, path) in discover_cursor_transcripts(&roots.cursor_projects) {
            if cursor_meta.get(&id).is_some_and(|m| m.is_subagent)
                || cursor_archived.contains(&id)
            {
                continue;
            }
            seen_cursor_ids.insert(id);
            let mtime = fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            cursor_candidates.push((mtime, path));
        }
        for (id, molten_path, mtime) in cursor::discover_molten_sessions(&roots.cursor_user_dir) {
            if !cursor_archived.contains(&id) && seen_cursor_ids.insert(id) {
                cursor_candidates.push((mtime, molten_path));
            }
        }
        cursor_candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        for (_mtime, path) in cursor_candidates.into_iter().take(max_per_harness) {
            if let Ok(summary) = parse_summary_fast(HarnessKind::Cursor, &path) {
                summaries.push(summary);
            }
        }

        summaries.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });

        summaries
    }

    /// Lightweight filesystem discovery (`read_dir` + `stat` mtime only — zero JSONL
    /// bytes read). Sorted newest-first by `mtime`.
    pub fn discover_catalog(
        roots: &WatchRoots,
        harness_filter: Option<HarnessKind>,
    ) -> Vec<CatalogEntry> {
        let empty = HashSet::new();
        Self::discover_catalog_excluding(roots, harness_filter, &empty)
    }

    pub fn discover_catalog_excluding(
        roots: &WatchRoots,
        harness_filter: Option<HarnessKind>,
        excluded_ids: &HashSet<String>,
    ) -> Vec<CatalogEntry> {
        let mut entries = Vec::new();
        let include = |h: HarnessKind| harness_filter.is_none() || harness_filter == Some(h);

        if include(HarnessKind::Claude) {
            let mut claude_files = Vec::new();
            collect_jsonl_files(&roots.claude_projects, true, &mut claude_files);
            for path in claude_files {
                if !excluded_ids.is_empty()
                    && path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|id| excluded_ids.contains(id))
                {
                    continue;
                }
                let mtime = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                entries.push(CatalogEntry {
                    mtime,
                    harness: HarnessKind::Claude,
                    path,
                });
            }
        }

        if include(HarnessKind::Codex) {
            let mut codex_files = Vec::new();
            collect_jsonl_files(&roots.codex_sessions, false, &mut codex_files);
            let codex_subagent_ids = codex::load_codex_subagent_ids(&roots.codex_sessions);
            for path in codex_files {
                if codex::extract_codex_uuid_from_path(&path).is_some_and(|uid| {
                    codex_subagent_ids.contains(uid) || excluded_ids.contains(uid)
                }) {
                    continue;
                }
                let mtime = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                entries.push(CatalogEntry {
                    mtime,
                    harness: HarnessKind::Codex,
                    path,
                });
            }
        }

        if include(HarnessKind::Antigravity) {
            let agy_roots = roots.antigravity_brain_roots();
            let agy_meta = antigravity::load_antigravity_metadata_for_brains(&agy_roots);
            for (conv_id, path) in discover_antigravity_transcripts_for_roots(&agy_roots) {
                if agy_meta.get(&conv_id).is_some_and(|m| m.is_subagent)
                    || excluded_ids.contains(&conv_id)
                {
                    continue;
                }
                let mtime = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                entries.push(CatalogEntry {
                    mtime,
                    harness: HarnessKind::Antigravity,
                    path,
                });
            }
        }

        if include(HarnessKind::Cursor) {
            let cursor_meta = cursor::load_cursor_metadata(&roots.cursor_user_dir);
            let cursor_archived = cursor::load_molten_archived_ids(&roots.cursor_user_dir);
            let mut seen_cursor_ids = HashSet::new();
            for (composer_id, path) in discover_cursor_transcripts(&roots.cursor_projects) {
                if cursor_meta.get(&composer_id).is_some_and(|m| m.is_subagent)
                    || cursor_archived.contains(&composer_id)
                    || excluded_ids.contains(&composer_id)
                {
                    continue;
                }
                seen_cursor_ids.insert(composer_id);
                let mtime = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                entries.push(CatalogEntry {
                    mtime,
                    harness: HarnessKind::Cursor,
                    path,
                });
            }
            for (session_id, molten_path, mtime) in
                cursor::discover_molten_sessions(&roots.cursor_user_dir)
            {
                if !cursor_archived.contains(&session_id)
                    && !excluded_ids.contains(&session_id)
                    && seen_cursor_ids.insert(session_id)
                {
                    entries.push(CatalogEntry {
                        mtime,
                        harness: HarnessKind::Cursor,
                        path: molten_path,
                    });
                }
            }
        }

        entries.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| b.path.cmp(&a.path)));
        entries
    }

    /// Lazily scans a single page of sessions (`limit` items starting from `offset`)
    /// using `summary_cache` keyed by `(path, mtime)` so only newly visible files are read.
    pub fn scan_page(
        roots: &WatchRoots,
        harness_filter: Option<HarnessKind>,
        offset: usize,
        limit: usize,
        search: Option<&str>,
        summary_cache: &mut HashMap<PathBuf, (SystemTime, SessionSummary)>,
    ) -> SessionPage {
        let empty = HashSet::new();
        Self::scan_page_excluding(
            roots,
            harness_filter,
            offset,
            limit,
            search,
            &empty,
            summary_cache,
        )
    }

    pub fn scan_page_excluding(
        roots: &WatchRoots,
        harness_filter: Option<HarnessKind>,
        offset: usize,
        limit: usize,
        search: Option<&str>,
        excluded_ids: &HashSet<String>,
        summary_cache: &mut HashMap<PathBuf, (SystemTime, SessionSummary)>,
    ) -> SessionPage {
        let catalog = Self::discover_catalog_excluding(roots, harness_filter, excluded_ids);
        let limit = limit.max(1);
        let query = search
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_ascii_lowercase);

        if let Some(q) = query {
            let codex_titles = codex::load_codex_metadata_titles(&roots.codex_sessions);
            let agy_meta = antigravity::load_antigravity_metadata_for_brains(
                &roots.antigravity_brain_roots(),
            );
            let cursor_meta = cursor::load_cursor_metadata(&roots.cursor_user_dir);
            let mut matched = Vec::new();
            let mut skipped = 0usize;
            let mut has_more = false;
            let mut total_scanned_matches = 0usize;

            for entry in catalog.iter().take(MAX_SEARCH_SCAN_ENTRIES) {
                let Some(summary) = get_or_parse_cached(entry, summary_cache) else {
                    continue;
                };
                if excluded_ids.contains(&summary.id) {
                    continue;
                }
                let effective_title = match summary.harness {
                    HarnessKind::Codex => codex_titles
                        .get(&summary.id)
                        .map(String::as_str)
                        .unwrap_or(summary.title.as_str()),
                    HarnessKind::Antigravity => agy_meta
                        .get(&summary.id)
                        .and_then(|m| m.title.as_deref())
                        .unwrap_or(summary.title.as_str()),
                    HarnessKind::Cursor => cursor_meta
                        .get(&summary.id)
                        .and_then(|m| m.title.as_deref())
                        .unwrap_or(summary.title.as_str()),
                    HarnessKind::Claude => summary.title.as_str(),
                };
                let effective_cwd = if summary.harness == HarnessKind::Antigravity
                    && summary.cwd.is_empty()
                {
                    agy_meta
                        .get(&summary.id)
                        .and_then(|m| m.cwd.as_deref())
                        .unwrap_or("")
                } else if summary.harness == HarnessKind::Cursor && summary.cwd.is_empty() {
                    cursor_meta
                        .get(&summary.id)
                        .and_then(|m| m.cwd.as_deref())
                        .unwrap_or("")
                } else {
                    summary.cwd.as_str()
                };
                let matches = effective_title.to_ascii_lowercase().contains(&q)
                    || effective_cwd.to_ascii_lowercase().contains(&q)
                    || summary.id.to_ascii_lowercase().contains(&q)
                    || summary
                        .branch_label
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&q);
                if !matches {
                    continue;
                }
                total_scanned_matches += 1;
                if skipped < offset {
                    skipped += 1;
                    continue;
                }
                if matched.len() < limit {
                    matched.push(summary);
                } else {
                    has_more = true;
                }
            }

            return SessionPage {
                sessions: matched,
                total: total_scanned_matches,
                has_more,
            };
        }

        let catalog_len = catalog.len();
        let mut total = catalog_len;
        if offset >= catalog_len {
            return SessionPage {
                sessions: Vec::new(),
                total,
                has_more: false,
            };
        }

        let mut sessions = Vec::with_capacity(limit);
        let mut cursor = offset;
        while cursor < catalog_len && sessions.len() < limit {
            let entry = &catalog[cursor];
            cursor += 1;
            let Some(summary) = get_or_parse_cached(entry, summary_cache) else {
                total = total.saturating_sub(1);
                continue;
            };
            if excluded_ids.contains(&summary.id) {
                total = total.saturating_sub(1);
                continue;
            }
            sessions.push(summary);
        }

        let has_more = cursor < catalog_len;
        SessionPage {
            sessions,
            total,
            has_more,
        }
    }
}

fn get_or_parse_cached(
    entry: &CatalogEntry,
    summary_cache: &mut HashMap<PathBuf, (SystemTime, SessionSummary)>,
) -> Option<SessionSummary> {
    if let Some((cached_mtime, cached_summary)) = summary_cache.get(&entry.path) {
        if *cached_mtime == entry.mtime {
            return Some(cached_summary.clone());
        }
    }
    let summary = parse_summary_fast(entry.harness, &entry.path).ok()?;
    summary_cache.insert(entry.path.clone(), (entry.mtime, summary.clone()));
    Some(summary)
}

fn newest_by_mtime(paths: Vec<PathBuf>, limit: usize) -> Vec<PathBuf> {
    let mut with_mtime: Vec<(SystemTime, PathBuf)> = paths
        .into_iter()
        .map(|p| {
            let mtime = fs::metadata(&p)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (mtime, p)
        })
        .collect();
    with_mtime.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    with_mtime
        .into_iter()
        .take(limit)
        .map(|(_mtime, p)| p)
        .collect()
}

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

struct WatchedRoot {
    raw: PathBuf,
    canonical: Option<PathBuf>,
}

impl WatchedRoot {
    fn new(raw: PathBuf) -> Self {
        let canonical = fs::canonicalize(&raw).ok();
        Self { raw, canonical }
    }

    fn normalize_relative<'a>(&self, path: &'a Path) -> Option<(PathBuf, &'a Path)> {
        if self.raw.as_os_str().is_empty() {
            return None;
        }
        if let Ok(rel) = path.strip_prefix(&self.raw) {
            return Some((path.to_path_buf(), rel));
        }
        if let Some(canon) = &self.canonical {
            if let Ok(rel) = path.strip_prefix(canon) {
                return Some((self.raw.join(rel), rel));
            }
        }
        None
    }
}

struct NormalizedRoots {
    claude_projects: WatchedRoot,
    codex_sessions: WatchedRoot,
    antigravity_brain: WatchedRoot,
    antigravity_cli_brain: WatchedRoot,
    cursor_projects: WatchedRoot,
    cursor_molten: Option<WatchedRoot>,
    cursor_user_dir: PathBuf,
}

impl NormalizedRoots {
    fn from_watch_roots(roots: &WatchRoots) -> Self {
        let cursor_molten =
            cursor::molten_dir_from_user_dir(&roots.cursor_user_dir).map(WatchedRoot::new);
        Self {
            claude_projects: WatchedRoot::new(roots.claude_projects.clone()),
            codex_sessions: WatchedRoot::new(roots.codex_sessions.clone()),
            antigravity_brain: WatchedRoot::new(roots.antigravity_brain.clone()),
            antigravity_cli_brain: WatchedRoot::new(roots.antigravity_cli_brain.clone()),
            cursor_projects: WatchedRoot::new(roots.cursor_projects.clone()),
            cursor_molten,
            cursor_user_dir: roots.cursor_user_dir.clone(),
        }
    }

    fn is_molten_index_path(&self, path: &Path) -> bool {
        let Some(ref molten) = self.cursor_molten else {
            return false;
        };
        molten
            .normalize_relative(path)
            .and_then(|(_, rel)| rel.file_name().and_then(|s| s.to_str()))
            .is_some_and(|name| {
                name == "molten-search-index.sqlite"
                    || name == "molten-search-index.sqlite-wal"
                    || name == "sidebar-state.json"
            })
    }

    fn classify(&self, path: &Path) -> Option<(HarnessKind, PathBuf)> {
        if let Some((normalized, rel)) = self.claude_projects.normalize_relative(path) {
            if is_valid_claude_rel(rel) {
                return Some((HarnessKind::Claude, normalized));
            }
        }
        if let Some((normalized, rel)) = self.codex_sessions.normalize_relative(path) {
            if is_valid_jsonl_rel(rel) {
                return Some((HarnessKind::Codex, normalized));
            }
        }
        if let Some((normalized, rel)) = self.antigravity_brain.normalize_relative(path) {
            if is_valid_antigravity_rel(rel) {
                return Some((HarnessKind::Antigravity, normalized));
            }
        }
        if let Some((normalized, rel)) = self.antigravity_cli_brain.normalize_relative(path) {
            if is_valid_antigravity_rel(rel) {
                return Some((HarnessKind::Antigravity, normalized));
            }
        }
        if let Some((normalized, rel)) = self.cursor_projects.normalize_relative(path) {
            if is_valid_cursor_rel(rel) {
                return Some((HarnessKind::Cursor, normalized));
            }
        }
        if let Some(ref molten) = self.cursor_molten {
            if let Some((normalized, rel)) = molten.normalize_relative(path) {
                if rel
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|name| {
                        name == "molten-search-index.sqlite"
                            || name == "molten-search-index.sqlite-wal"
                            || name == "sidebar-state.json"
                    })
                {
                    return Some((HarnessKind::Cursor, normalized));
                }
            }
        }
        None
    }
}

fn is_valid_jsonl_file_name(name: &str) -> bool {
    !name.starts_with('.') && !name.contains(".tmp.") && name.ends_with(".jsonl")
}

fn is_valid_jsonl_rel(rel: &Path) -> bool {
    let mut has_normal = false;
    for comp in rel.components() {
        let Component::Normal(part) = comp else {
            return false;
        };
        if part.to_string_lossy().starts_with('.') {
            return false;
        }
        has_normal = true;
    }
    has_normal
        && rel
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(is_valid_jsonl_file_name)
}

fn is_valid_claude_rel(rel: &Path) -> bool {
    if !is_valid_jsonl_rel(rel) {
        return false;
    }
    if rel
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|name| name.starts_with("agent-"))
    {
        return false;
    }
    !rel.components()
        .any(|c| matches!(c, Component::Normal(p) if p.to_str() == Some("subagents")))
}

fn is_valid_antigravity_rel(rel: &Path) -> bool {
    let parts: Vec<&str> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    parts.len() == 4
        && !parts[0].is_empty()
        && !parts[0].starts_with('.')
        && parts[1] == ".system_generated"
        && parts[2] == "logs"
        && parts[3] == "transcript.jsonl"
}

fn is_valid_cursor_rel(rel: &Path) -> bool {
    if !is_valid_jsonl_rel(rel) {
        return false;
    }
    let parts: Vec<&str> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    // Matches `<project>/agent-transcripts/<id>/<id>.jsonl` or `<project>/agent-transcripts/<id>.jsonl`
    // while excluding any `subagents` subdirectory.
    (parts.len() == 3 || parts.len() == 4)
        && parts[1] == "agent-transcripts"
        && !parts.contains(&"subagents")
}

fn discover_cursor_transcripts(projects_root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(project_entries) = fs::read_dir(projects_root) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for proj in project_entries.flatten() {
        let Ok(ft) = proj.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let Some(proj_name) = proj.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if proj_name.starts_with('.') {
            continue;
        }
        let transcripts_dir = proj.path().join("agent-transcripts");
        let Ok(entries) = fs::read_dir(&transcripts_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(eft) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.') || name_str == "subagents" {
                continue;
            }
            let path = entry.path();
            if eft.is_dir() {
                let nested = path.join(format!("{name_str}.jsonl"));
                if nested.is_file() {
                    results.push((name_str.to_string(), nested));
                }
            } else if eft.is_file() && is_valid_jsonl_file_name(name_str) {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    results.push((stem.to_string(), path));
                }
            }
        }
    }
    results
}

fn collect_jsonl_files(dir: &Path, skip_subagents: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            if skip_subagents && name_str == "subagents" {
                continue;
            }
            collect_jsonl_files(&path, skip_subagents, out);
        } else if file_type.is_file() && is_valid_jsonl_file_name(name_str) {
            if skip_subagents && name_str.starts_with("agent-") {
                continue;
            }
            out.push(path);
        }
    }
}

fn discover_antigravity_transcripts(brain_root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(brain_root) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(conv_id) = name.to_str() else {
            continue;
        };
        if conv_id.is_empty() || conv_id.starts_with('.') {
            continue;
        }
        let transcript_path = entry
            .path()
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        if transcript_path.is_file() {
            results.push((conv_id.to_string(), transcript_path));
        }
    }
    results
}

fn discover_antigravity_transcripts_for_roots(
    brain_roots: &[&Path],
) -> Vec<(String, PathBuf)> {
    let mut seen = HashSet::new();
    let mut results = Vec::new();
    for root in brain_roots {
        for (conv_id, path) in discover_antigravity_transcripts(root) {
            if seen.insert(conv_id.clone()) {
                results.push((conv_id, path));
            }
        }
    }
    results
}

fn extract_antigravity_session_id(transcript_path: &Path) -> Option<String> {
    let logs = transcript_path.parent()?;
    let sys_gen = logs.parent()?;
    let conv_dir = sys_gen.parent()?;
    if logs.file_name().and_then(|s| s.to_str()) == Some("logs")
        && sys_gen.file_name().and_then(|s| s.to_str()) == Some(".system_generated")
    {
        return conv_dir
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    None
}

fn extract_json_session_id(
    path: &Path,
    extract: impl Fn(&Value) -> Option<&str>,
) -> String {
    if let Ok(file) = File::open(path) {
        let reader = BufReader::new(file);
        for line in reader.lines().take(SESSION_ID_SCAN_LINES).flatten() {
            if let Ok(val) = serde_json::from_str::<Value>(&line) {
                if let Some(sid) = extract(&val).filter(|s| !s.is_empty()) {
                    return sid.to_string();
                }
            }
        }
    }
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use serde_json::{json, Value};
    use tempfile::tempdir;

    fn write_jsonl(path: &Path, records: &[Value]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut out = String::new();
        for rec in records {
            out.push_str(&serde_json::to_string(rec).unwrap());
            out.push('\n');
        }
        fs::write(path, out).unwrap();
    }

    #[test]
    fn incremental_tailer_handles_partial_utf8_and_partial_json_line() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("stream.jsonl");

        let line1 = br#"{"id":1,"text":"hello"}"#;
        let mut initial = Vec::new();
        initial.extend_from_slice(line1);
        initial.push(b'\n');
        // Partial JSON line ending mid-UTF-8 4-byte emoji sequence (U+1F600 = F0 9F 98 80).
        initial.extend_from_slice(br#"{"id":2,"text":"emoji "#);
        initial.extend_from_slice(&[0xF0, 0x9F]);
        fs::write(&file, &initial).unwrap();

        let mut tailer = IncrementalTailer::new();
        let first = tailer.read_new_complete_lines(&file).unwrap();
        assert_eq!(first, vec![line1.to_vec()]);

        // Repeated read before line completes must return nothing without advancing offset.
        let idle = tailer.read_new_complete_lines(&file).unwrap();
        assert!(idle.is_empty());

        // Complete line 2 and append line 3.
        let mut f = OpenOptions::new().append(true).open(&file).unwrap();
        f.write_all(&[0x98, 0x80]).unwrap();
        f.write_all(br#" done"}"#).unwrap();
        f.write_all(b"\n").unwrap();
        let line3 = br#"{"id":3,"text":"ok"}"#;
        f.write_all(line3).unwrap();
        f.write_all(b"\n").unwrap();
        f.flush().unwrap();

        let second = tailer.read_new_complete_lines(&file).unwrap();
        let expected_line2 = "{\"id\":2,\"text\":\"emoji \u{1F600} done\"}"
            .as_bytes()
            .to_vec();
        assert_eq!(second, vec![expected_line2, line3.to_vec()]);

        // Verify valid UTF-8 and valid JSON on all returned lines.
        for raw in second {
            let s = std::str::from_utf8(&raw).unwrap();
            let _: Value = serde_json::from_str(s).unwrap();
        }
    }

    #[test]
    fn incremental_tailer_resets_offset_on_file_truncation() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("rotated.jsonl");
        fs::write(&file, b"{\"seq\":1}\n{\"seq\":2}\n").unwrap();

        let mut tailer = IncrementalTailer::new();
        let first = tailer.read_new_complete_lines(&file).unwrap();
        assert_eq!(first.len(), 2);

        // Truncate/rotate file to shorter content.
        fs::write(&file, b"{\"seq\":99}\n").unwrap();
        let after_truncate = tailer.read_new_complete_lines(&file).unwrap();
        assert_eq!(after_truncate, vec![br#"{"seq":99}"#.to_vec()]);
    }

    #[test]
    fn scan_all_discovers_and_sorts_sessions_across_all_three_roots() {
        let dir = tempdir().unwrap();
        let roots = WatchRoots {
            claude_projects: dir.path().join("claude_projects"),
            codex_sessions: dir.path().join("codex_sessions"),
            antigravity_brain: dir.path().join("antigravity_brain"),
            ..WatchRoots::default()
        };

        // Oldest: Claude (2026-12-22T01:00:00Z)
        write_jsonl(
            &roots.claude_projects.join("-tmp-repo").join("sess-claude.jsonl"),
            &[
                json!({
                    "type": "user",
                    "uuid": "u1",
                    "parentUuid": null,
                    "sessionId": "sess-claude",
                    "cwd": "/tmp/repo",
                    "timestamp": "2026-12-22T00:59:50Z",
                    "message": { "role": "user", "content": "Claude question" }
                }),
                json!({
                    "type": "assistant",
                    "uuid": "a1",
                    "parentUuid": "u1",
                    "sessionId": "sess-claude",
                    "cwd": "/tmp/repo",
                    "timestamp": "2026-12-22T01:00:00Z",
                    "message": { "role": "assistant", "content": [{ "type": "text", "text": "Claude answer" }] }
                }),
                json!({
                    "type": "last-prompt",
                    "leafUuid": "a1"
                }),
            ],
        );

        // Middle: Antigravity (2026-12-22T02:00:00Z) + sibling transcript_full.jsonl
        let ag_logs = roots
            .antigravity_brain
            .join("conv-ag")
            .join(".system_generated")
            .join("logs");
        write_jsonl(
            &ag_logs.join("transcript.jsonl"),
            &[
                json!({
                    "type": "USER_INPUT",
                    "step_index": 0,
                    "created_at": "2026-12-22T01:59:00Z",
                    "cwd": "/tmp/ag",
                    "content": "Ag prompt"
                }),
                json!({
                    "type": "PLANNER_RESPONSE",
                    "step_index": 1,
                    "created_at": "2026-12-22T02:00:00Z",
                    "content": "Ag response"
                }),
            ],
        );
        write_jsonl(
            &ag_logs.join("transcript_full.jsonl"),
            &[json!({
                "type": "USER_INPUT",
                "step_index": 0,
                "created_at": "2026-12-22T01:59:00Z",
                "content": "Ag prompt"
            })],
        );

        // Newest: Codex (2026-12-22T03:00:00Z)
        write_jsonl(
            &roots
                .codex_sessions
                .join("2026/12/22/rollout-2026-12-22T03-00-00-sess-codex.jsonl"),
            &[
                json!({
                    "timestamp": "2026-12-22T02:59:00Z",
                    "type": "session_meta",
                    "payload": {
                        "id": "sess-codex",
                        "session_id": "sess-codex",
                        "cwd": "/tmp/codex"
                    }
                }),
                json!({
                    "timestamp": "2026-12-22T02:59:30Z",
                    "type": "response_item",
                    "payload": {
                        "type": "message",
                        "role": "user",
                        "id": "cu1",
                        "content": [{ "type": "input_text", "text": "Codex prompt" }]
                    }
                }),
                json!({
                    "timestamp": "2026-12-22T03:00:00Z",
                    "type": "response_item",
                    "payload": {
                        "type": "message",
                        "role": "assistant",
                        "id": "ca1",
                        "content": [{ "type": "output_text", "text": "Codex reply" }]
                    }
                }),
            ],
        );

        let summaries = SessionIndexer::scan_all(&roots);
        assert_eq!(summaries.len(), 3);
        assert_eq!(summaries[0].harness, HarnessKind::Codex);
        assert_eq!(summaries[0].id, "sess-codex");
        assert_eq!(summaries[1].harness, HarnessKind::Antigravity);
        assert_eq!(summaries[1].id, "conv-ag");
        assert_eq!(summaries[2].harness, HarnessKind::Claude);
        assert_eq!(summaries[2].id, "sess-claude");
    }

    #[test]
    fn scan_all_discovers_antigravity_cli_sessions_and_watcher_classifies_them() {
        let dir = tempdir().unwrap();
        let app_brain = dir.path().join(".gemini/antigravity/brain");
        let cli_brain = dir.path().join(".gemini/antigravity-cli/brain");
        let roots = WatchRoots {
            antigravity_brain: app_brain.clone(),
            antigravity_cli_brain: cli_brain.clone(),
            ..WatchRoots::default()
        };

        let cli_logs = cli_brain
            .join("cli-conv-1")
            .join(".system_generated")
            .join("logs");
        write_jsonl(
            &cli_logs.join("transcript.jsonl"),
            &[
                json!({
                    "type": "USER_INPUT",
                    "step_index": 0,
                    "created_at": "2026-12-24T06:55:00Z",
                    "content": "CLI prompt"
                }),
                json!({
                    "type": "PLANNER_RESPONSE",
                    "step_index": 1,
                    "created_at": "2026-12-24T06:56:00Z",
                    "content": "CLI answer"
                }),
            ],
        );
        let app_logs = app_brain
            .join("app-conv-1")
            .join(".system_generated")
            .join("logs");
        write_jsonl(
            &app_logs.join("transcript.jsonl"),
            &[json!({
                "type": "USER_INPUT",
                "step_index": 0,
                "created_at": "2026-12-23T01:00:00Z",
                "content": "App prompt"
            })],
        );

        let summaries = SessionIndexer::scan_all(&roots);
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].harness, HarnessKind::Antigravity);
        assert_eq!(summaries[0].id, "cli-conv-1");
        assert_eq!(summaries[1].id, "app-conv-1");

        let catalog = SessionIndexer::discover_catalog(&roots, Some(HarnessKind::Antigravity));
        assert_eq!(catalog.len(), 2);
        assert!(catalog.iter().any(|entry| entry.path.starts_with(&cli_brain)));

        let normalized = NormalizedRoots::from_watch_roots(&roots);
        let transcript = cli_logs.join("transcript.jsonl");
        let (harness, normalized_path) = normalized.classify(&transcript).unwrap();
        assert_eq!(harness, HarnessKind::Antigravity);
        assert_eq!(
            extract_antigravity_session_id(&normalized_path).as_deref(),
            Some("cli-conv-1")
        );
    }

    #[test]
    fn scan_all_tolerates_missing_roots_and_corrupt_files() {
        let dir = tempdir().unwrap();
        let roots = WatchRoots {
            claude_projects: dir.path().join("claude_projects"),
            codex_sessions: dir.path().join("missing_codex"),
            antigravity_brain: dir.path().join("missing_ag"),
            ..WatchRoots::default()
        };

        // Valid Claude session
        write_jsonl(
            &roots.claude_projects.join("-tmp-ok").join("valid.jsonl"),
            &[json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": null,
                "sessionId": "valid",
                "cwd": "/tmp/ok",
                "timestamp": "2026-12-22T01:00:00Z",
                "message": { "role": "user", "content": "Hello" }
            })],
        );
        // Corrupt JSONL file
        fs::write(
            roots.claude_projects.join("-tmp-ok").join("corrupt.jsonl"),
            b"{not valid json}\n",
        )
        .unwrap();
        // Subagent transcript that should be ignored
        write_jsonl(
            &roots
                .claude_projects
                .join("-tmp-ok")
                .join("valid")
                .join("subagents")
                .join("agent-1.jsonl"),
            &[json!({
                "type": "user",
                "uuid": "su1",
                "parentUuid": null,
                "sessionId": "sub",
                "cwd": "/tmp/ok",
                "timestamp": "2026-12-22T02:00:00Z",
                "message": { "role": "user", "content": "Subagent" }
            })],
        );

        let summaries = SessionIndexer::scan_all(&roots);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].id, "valid");
    }

    #[test]
    fn watcher_emits_new_antigravity_session_event_on_file_creation() {
        let dir = tempdir().unwrap();
        let roots = WatchRoots {
            claude_projects: dir.path().join("claude_projects"),
            codex_sessions: dir.path().join("nonexistent_codex"),
            antigravity_brain: dir.path().join("antigravity_brain"),
            ..WatchRoots::default()
        };
        fs::create_dir_all(&roots.claude_projects).unwrap();
        // Pre-existing Antigravity session should not emit NewAntigravitySession.
        let existing_transcript = roots
            .antigravity_brain
            .join("existing-id")
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        write_jsonl(
            &existing_transcript,
            &[json!({
                "type": "USER_INPUT",
                "step_index": 0,
                "created_at": "2026-12-22T01:00:00Z",
                "content": "Existing"
            })],
        );

        let (tx, rx) = mpsc::channel();
        let _watcher = SessionWatcher::start(roots.clone(), move |ev| {
            let _ = tx.send(ev);
        })
        .unwrap();

        let new_transcript = roots
            .antigravity_brain
            .join("new-conv-123")
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        write_jsonl(
            &new_transcript,
            &[json!({
                "type": "USER_INPUT",
                "step_index": 0,
                "created_at": "2026-12-22T02:00:00Z",
                "content": "Brand new session"
            })],
        );

        let deadline = Instant::now() + Duration::from_secs(1);
        let mut found = None;
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(remaining) {
                Ok(WatcherEvent::NewAntigravitySession { session_id, path }) => {
                    assert_ne!(session_id, "existing-id");
                    if session_id == "new-conv-123" {
                        found = Some((session_id, path));
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }

        let (session_id, path) = found.expect("expected NewAntigravitySession within 1s");
        assert_eq!(session_id, "new-conv-123");
        assert_eq!(path, new_transcript);
    }

    #[test]
    fn watcher_debounces_burst_writes_and_emits_session_updated() {
        let dir = tempdir().unwrap();
        let roots = WatchRoots {
            claude_projects: dir.path().join("claude_projects"),
            codex_sessions: dir.path().join("codex_sessions"),
            antigravity_brain: dir.path().join("antigravity_brain"),
            ..WatchRoots::default()
        };
        let session_file = roots.claude_projects.join("-tmp-repo").join("sess-burst.jsonl");
        write_jsonl(
            &session_file,
            &[json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": null,
                "sessionId": "sess-burst",
                "cwd": "/tmp/repo",
                "timestamp": "2026-12-22T01:00:00Z",
                "message": { "role": "user", "content": "Start" }
            })],
        );

        let (tx, rx) = mpsc::channel();
        let _watcher = SessionWatcher::start(roots, move |ev| {
            let _ = tx.send(ev);
        })
        .unwrap();

        // Small settle time so initial watch setup doesn't race.
        thread::sleep(Duration::from_millis(50));

        // Rapid burst of 5 writes within ~25ms.
        {
            let mut f = OpenOptions::new().append(true).open(&session_file).unwrap();
            for i in 0..5 {
                let line = serde_json::to_string(&json!({
                    "type": "assistant",
                    "uuid": format!("a{i}"),
                    "parentUuid": "u1",
                    "sessionId": "sess-burst",
                    "cwd": "/tmp/repo",
                    "timestamp": "2026-12-22T01:00:05Z",
                    "message": { "role": "assistant", "content": [{ "type": "text", "text": format!("chunk {i}") }] }
                }))
                .unwrap();
                writeln!(f, "{line}").unwrap();
                f.flush().unwrap();
                thread::sleep(Duration::from_millis(5));
            }
        }

        // Wait past debounce window to collect all emitted events.
        thread::sleep(Duration::from_millis(450));
        let mut updates = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let WatcherEvent::SessionUpdated {
                harness,
                session_id,
                path,
            } = ev
            {
                if session_id == "sess-burst" {
                    updates.push((harness, session_id, path));
                }
            }
        }

        assert!(
            !updates.is_empty() && updates.len() <= 2,
            "expected debounced update(s), got {}: {updates:?}",
            updates.len()
        );
        assert_eq!(updates[0].0, HarnessKind::Claude);
        assert_eq!(updates[0].1, "sess-burst");
        assert_eq!(updates[0].2, session_file);
    }

    #[test]
    fn scan_all_uses_bounded_fast_summary_for_large_files() {
        let dir = tempdir().unwrap();
        let roots = WatchRoots {
            claude_projects: dir.path().join("claude"),
            codex_sessions: dir.path().join("codex"),
            antigravity_brain: dir.path().join("agy"),
            ..WatchRoots::default()
        };

        // 2 MB+ Codex file with corrupt middle section (which full parse would fail on,
        // proving the fast bounded scanner never reads the middle!).
        let codex_file = roots
            .codex_sessions
            .join("2026")
            .join("12")
            .join("22")
            .join("rollout-2026-12-22T01-00-00-codex-big.jsonl");
        fs::create_dir_all(codex_file.parent().unwrap()).unwrap();
        {
            let mut f = File::create(&codex_file).unwrap();
            writeln!(
                f,
                "{}",
                json!({
                    "timestamp": "2026-12-22T01:00:00Z",
                    "type": "session_meta",
                    "payload": {
                        "id": "codex-big",
                        "session_id": "codex-big",
                        "parent_thread_id": "codex-parent",
                        "cwd": "/tmp/big-repo"
                    }
                })
            )
            .unwrap();
            writeln!(
                f,
                "{}",
                json!({
                    "timestamp": "2026-12-22T01:00:01Z",
                    "type": "response_item",
                    "payload": {
                        "type": "message",
                        "role": "user",
                        "content": [{ "type": "input_text", "text": "Refactor huge repo" }]
                    }
                })
            )
            .unwrap();
            // 1.5 MB of non-JSON middle padding outside head/tail windows
            let pad = vec![b'X'; 1_500_000];
            f.write_all(&pad).unwrap();
            f.write_all(b"\n").unwrap();
            writeln!(
                f,
                "{}",
                json!({
                    "timestamp": "2026-12-22T05:55:00Z",
                    "type": "token_usage_record",
                    "payload": {
                        "usage": {
                            "input_tokens": 64000,
                            "cached_input_tokens": 58000,
                            "output_tokens": 1200
                        }
                    }
                })
            )
            .unwrap();
        }

        // Antigravity transcript with truncated content; sibling transcript_full.jsonl is a directory
        // (unreadable as file) — fast summary must NEVER open transcript_full.jsonl!
        let agy_logs = roots
            .antigravity_brain
            .join("agy-fast")
            .join(".system_generated")
            .join("logs");
        fs::create_dir_all(&agy_logs).unwrap();
        write_jsonl(
            &agy_logs.join("transcript.jsonl"),
            &[json!({
                "step_index": 0,
                "type": "USER_INPUT",
                "created_at": "2026-12-22T04:00:00Z",
                "content": "Quick Antigravity question",
                "truncated_fields": ["content"]
            })],
        );
        fs::create_dir_all(agy_logs.join("transcript_full.jsonl")).unwrap();

        let summaries = SessionIndexer::scan_all(&roots);
        assert_eq!(summaries.len(), 2);
        let codex = summaries.iter().find(|s| s.id == "codex-big").unwrap();
        assert_eq!(codex.title, "Refactor huge repo");
        assert_eq!(codex.cwd, "/tmp/big-repo");
        assert_eq!(codex.branch_parent_id.as_deref(), Some("codex-parent"));
        assert_eq!(codex.updated_at, "2026-12-22T05:55:00Z");
        assert_eq!(codex.last_context_tokens, Some(64000));
        assert_eq!(codex.last_cache_read_tokens, Some(58000));

        let agy = summaries.iter().find(|s| s.id == "agy-fast").unwrap();
        assert_eq!(agy.title, "Quick Antigravity question");
    }

    #[test]
    fn scan_all_with_limit_caps_per_harness_keeping_newest_by_mtime() {
        let dir = tempdir().unwrap();
        let roots = WatchRoots {
            claude_projects: dir.path().join("claude"),
            codex_sessions: dir.path().join("codex"),
            antigravity_brain: dir.path().join("agy"),
            ..WatchRoots::default()
        };

        for i in 1..=4 {
            let p = roots
                .claude_projects
                .join("-tmp-r")
                .join(format!("c-{i}.jsonl"));
            write_jsonl(
                &p,
                &[json!({
                    "type": "user",
                    "uuid": format!("u-{i}"),
                    "parentUuid": null,
                    "sessionId": format!("c-{i}"),
                    "cwd": "/tmp/r",
                    "timestamp": format!("2026-12-22T0{i}:00:00Z"),
                    "message": { "role": "user", "content": format!("Prompt {i}") }
                })],
            );
            // Ensure strictly increasing filesystem mtime
            thread::sleep(Duration::from_millis(20));
        }

        let limited = SessionIndexer::scan_all_with_limit(&roots, 2);
        assert_eq!(limited.len(), 2);
        assert_eq!(limited[0].id, "c-4");
        assert_eq!(limited[1].id, "c-3");
    }

    #[test]
    fn scan_page_paginates_lazily_by_ten_and_caches_parsed_summaries() {
        let dir = tempdir().unwrap();
        let roots = WatchRoots {
            claude_projects: dir.path().join("claude"),
            codex_sessions: dir.path().join("codex"),
            antigravity_brain: dir.path().join("agy"),
            ..WatchRoots::default()
        };

        for i in 1..=15 {
            let p = roots
                .codex_sessions
                .join("2026")
                .join("12")
                .join("22")
                .join(format!("rollout-2026-12-22T00-00-{i:02}-cx-{i:02}.jsonl"));
            write_jsonl(
                &p,
                &[
                    json!({
                        "timestamp": format!("2026-12-22T00:{i:02}:00Z"),
                        "type": "session_meta",
                        "payload": { "id": format!("cx-{i:02}"), "session_id": format!("cx-{i:02}"), "cwd": "/tmp/codex" }
                    }),
                    json!({
                        "timestamp": format!("2026-12-22T00:{i:02}:01Z"),
                        "type": "response_item",
                        "payload": {
                            "type": "message",
                            "role": "user",
                            "content": [{ "type": "input_text", "text": format!("Codex task {i:02}") }]
                        }
                    }),
                ],
            );
            thread::sleep(Duration::from_millis(12));
        }

        let mut cache = HashMap::new();
        let page1 = SessionIndexer::scan_page(&roots, Some(HarnessKind::Codex), 0, 10, None, &mut cache);
        assert_eq!(page1.sessions.len(), 10);
        assert_eq!(page1.total, 15);
        assert!(page1.has_more);
        assert_eq!(page1.sessions[0].id, "cx-15");
        assert_eq!(page1.sessions[9].id, "cx-06");
        // Strictly lazy: only the 10 requested files were parsed into cache!
        assert_eq!(cache.len(), 10);

        let page2 = SessionIndexer::scan_page(&roots, Some(HarnessKind::Codex), 10, 10, None, &mut cache);
        assert_eq!(page2.sessions.len(), 5);
        assert_eq!(page2.total, 15);
        assert!(!page2.has_more);
        assert_eq!(page2.sessions[0].id, "cx-05");
        assert_eq!(page2.sessions[4].id, "cx-01");
        assert_eq!(cache.len(), 15);
    }

    #[test]
    fn filters_out_subagent_sessions_across_claude_codex_and_antigravity() {
        let dir = tempdir().unwrap();
        let claude_root = dir.path().join(".claude/projects");
        let codex_home = dir.path().join(".codex");
        let codex_sessions = codex_home.join("sessions");
        let agy_home = dir.path().join(".gemini/antigravity");
        let agy_brain = agy_home.join("brain");

        // Claude: 1 main session + 1 agent-*.jsonl subagent + 1 subagents/*.jsonl
        write_jsonl(
            &claude_root.join("-tmp-repo/main-claude.jsonl"),
            &[json!({
                "type": "user",
                "uuid": "u1",
                "sessionId": "main-claude",
                "cwd": "/tmp/repo",
                "timestamp": "2026-12-22T01:00:00Z",
                "message": { "role": "user", "content": "Real Claude chat" }
            })],
        );
        write_jsonl(
            &claude_root.join("-tmp-repo/agent-sub123.jsonl"),
            &[json!({
                "type": "user",
                "uuid": "u2",
                "sessionId": "agent-sub123",
                "cwd": "/tmp/repo",
                "timestamp": "2026-12-22T01:01:00Z",
                "message": { "role": "user", "content": "Claude subagent" }
            })],
        );

        // Codex: 1 main thread + 1 subagent thread in state_5.sqlite
        let main_codex_id = "01a278eb-95d3-7ee2-af0a-805ac2ad95b1";
        let sub_codex_id = "01a27e0a-1590-7b32-a37f-141eec12b84e";
        fs::create_dir_all(&codex_home).unwrap();
        {
            let conn = rusqlite::Connection::open(codex_home.join("state_5.sqlite")).unwrap();
            conn.execute_batch(
                "CREATE TABLE threads (id TEXT PRIMARY KEY, name TEXT, title TEXT, first_user_message TEXT, agent_nickname TEXT, agent_path TEXT, source TEXT);
                 INSERT INTO threads VALUES ('01a278eb-95d3-7ee2-af0a-805ac2ad95b1', '', '检查分支', '检查分支', NULL, NULL, 'vscode');
                 INSERT INTO threads VALUES ('01a27e0a-1590-7b32-a37f-141eec12b84e', '', '', '', 'Pasteur', '/root/review', '{\"subagent\":{\"thread_spawn\":{}}}');",
            )
            .unwrap();
        }
        write_jsonl(
            &codex_sessions.join(format!("2026/12/22/rollout-2026-12-22T00-00-00-{main_codex_id}.jsonl")),
            &[
                json!({"timestamp": "2026-12-22T01:00:00Z", "type": "session_meta", "payload": {"id": main_codex_id, "cwd": "/tmp/repo"}}),
                json!({"timestamp": "2026-12-22T01:00:01Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "检查分支"}]}}),
            ],
        );
        write_jsonl(
            &codex_sessions.join(format!("2026/12/22/rollout-2026-12-22T00-01-00-{sub_codex_id}.jsonl")),
            &[
                json!({"timestamp": "2026-12-22T01:01:00Z", "type": "session_meta", "payload": {"id": sub_codex_id, "session_id": main_codex_id, "cwd": "/tmp/repo"}}),
                json!({"timestamp": "2026-12-22T01:01:01Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "# AGENTS.md instructions"}]}}),
            ],
        );

        // Antigravity: 1 root conversation + 1 subagent in conversation_summaries.db
        fs::create_dir_all(&agy_home).unwrap();
        {
            let conn = rusqlite::Connection::open(agy_home.join("conversation_summaries.db")).unwrap();
            conn.execute_batch(
                "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, workspace_uris TEXT, parent_conversation_id TEXT, nesting_depth INTEGER);
                 INSERT INTO conversation_summaries VALUES ('agy-root', 'AGY Feature Chat', 'AGY Feature Chat', '[\"file:///tmp/repo\"]', '', 0);
                 INSERT INTO conversation_summaries VALUES ('agy-sub', '', '', '[]', 'agy-root', 1);",
            )
            .unwrap();
        }
        write_jsonl(
            &agy_brain.join("agy-root/.system_generated/logs/transcript.jsonl"),
            &[json!({"step_index": 1, "type": "USER_INPUT", "created_at": "2026-12-22T01:00:00Z", "content": "<USER_REQUEST>\nHello\n</USER_REQUEST>"})],
        );
        write_jsonl(
            &agy_brain.join("agy-sub/.system_generated/logs/transcript.jsonl"),
            &[json!({"step_index": 0, "type": "SYSTEM_MESSAGE", "created_at": "2026-12-22T01:01:00Z", "content": "Subagent run"})],
        );

        let roots = WatchRoots {
            claude_projects: claude_root,
            codex_sessions,
            antigravity_brain: agy_brain,
            ..WatchRoots::default()
        };
        let mut cache = HashMap::new();
        let page = SessionIndexer::scan_page(&roots, None, 0, 20, None, &mut cache);
        let ids: HashSet<&str> = page.sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids.len(), 3);
        assert!(ids.contains("main-claude"));
        assert!(ids.contains(main_codex_id));
        assert!(ids.contains("agy-root"));
        assert!(!ids.contains("agent-sub123"));
        assert!(!ids.contains(sub_codex_id));
        assert!(!ids.contains("agy-sub"));
    }

    #[test]
    fn discovers_cursor_agent_transcripts_and_skips_subagents() {
        let dir = tempdir().unwrap();
        let cursor_projects = dir.path().join(".cursor/projects");
        let cursor_user_dir = dir.path().join("Cursor/User");
        fs::create_dir_all(cursor_user_dir.join("globalStorage")).unwrap();

        {
            let conn =
                rusqlite::Connection::open(cursor_user_dir.join("globalStorage/state.vscdb"))
                    .unwrap();
            conn.execute_batch(
                "CREATE TABLE composerHeaders (composerId TEXT PRIMARY KEY, workspaceId TEXT, createdAt INTEGER, lastUpdatedAt INTEGER, isArchived INTEGER, isSubagent INTEGER, value TEXT);
                 INSERT INTO composerHeaders VALUES ('cur-main', 'ws-1', 1797995304508, 1797995405324, 0, 0, '{\"name\":\"Cursor Main Chat\"}');
                 INSERT INTO composerHeaders VALUES ('cur-sub', 'ws-1', 1797995304508, 1797995405324, 0, 1, '{\"name\":\"Cursor Subagent\"}');",
            )
            .unwrap();
        }

        write_jsonl(
            &cursor_projects
                .join("Users-dev-repo/agent-transcripts/cur-main/cur-main.jsonl"),
            &[json!({
                "role": "user",
                "message": { "content": [{ "type": "text", "text": "<user_query>\nCheck git SHA\n</user_query>" }] }
            })],
        );
        write_jsonl(
            &cursor_projects
                .join("Users-dev-repo/agent-transcripts/cur-sub/cur-sub.jsonl"),
            &[json!({
                "role": "user",
                "message": { "content": [{ "type": "text", "text": "<user_query>\nSubagent\n</user_query>" }] }
            })],
        );
        write_jsonl(
            &cursor_projects
                .join("Users-dev-repo/agent-transcripts/subagents/nested-sub.jsonl"),
            &[json!({
                "role": "user",
                "message": { "content": [{ "type": "text", "text": "<user_query>\nNested\n</user_query>" }] }
            })],
        );

        let roots = WatchRoots {
            cursor_projects,
            cursor_user_dir,
            ..WatchRoots::default()
        };
        let mut cache = HashMap::new();
        let page = SessionIndexer::scan_page(&roots, Some(HarnessKind::Cursor), 0, 10, None, &mut cache);
        assert_eq!(page.sessions.len(), 1);
        assert_eq!(page.sessions[0].id, "cur-main");
        assert_eq!(page.sessions[0].harness, HarnessKind::Cursor);
    }

    #[test]
    fn scan_page_excluding_hides_dismissed_codex_branch() {
        let dir = tempdir().unwrap();
        let codex_sessions = dir.path().join(".codex/sessions/2026/12/23");
        let parent_id = "019d0000-1111-7000-8000-000000000001";
        let child_id = "019d0000-1111-7000-8000-000000000002";

        write_jsonl(
            &codex_sessions.join(format!("rollout-2026-12-23T01-00-00-{parent_id}.jsonl")),
            &[
                json!({
                    "timestamp": "2026-12-23T01:00:00Z",
                    "type": "session_meta",
                    "payload": { "id": parent_id, "cwd": "/Users/dev/repo" }
                }),
                json!({
                    "timestamp": "2026-12-23T01:00:01Z",
                    "type": "response_item",
                    "payload": {
                        "type": "message",
                        "role": "user",
                        "content": [{ "type": "input_text", "text": "Parent Codex prompt" }]
                    }
                }),
            ],
        );
        write_jsonl(
            &codex_sessions.join(format!("rollout-2026-12-23T02-00-00-{child_id}.jsonl")),
            &[
                json!({
                    "timestamp": "2026-12-23T02:00:00Z",
                    "type": "session_meta",
                    "payload": { "id": child_id, "cwd": "/Users/dev/repo" }
                }),
                json!({
                    "timestamp": "2026-12-23T02:00:01Z",
                    "type": "response_item",
                    "payload": {
                        "type": "message",
                        "role": "user",
                        "content": [{ "type": "input_text", "text": "Forked Codex branch" }]
                    }
                }),
            ],
        );

        let roots = WatchRoots {
            codex_sessions: dir.path().join(".codex/sessions"),
            ..WatchRoots::default()
        };
        let mut cache = HashMap::new();
        let mut excluded = HashSet::new();
        excluded.insert(child_id.to_string());

        let page = SessionIndexer::scan_page_excluding(
            &roots,
            Some(HarnessKind::Codex),
            0,
            10,
            None,
            &excluded,
            &mut cache,
        );
        assert_eq!(page.total, 1);
        assert_eq!(page.sessions.len(), 1);
        assert_eq!(page.sessions[0].id, parent_id);
        assert!(!page.has_more);

        // Search path must also exclude dismissed branch IDs
        let search_page = SessionIndexer::scan_page_excluding(
            &roots,
            Some(HarnessKind::Codex),
            0,
            10,
            Some("Codex"),
            &excluded,
            &mut cache,
        );
        assert_eq!(search_page.total, 1);
        assert_eq!(search_page.sessions.len(), 1);
        assert_eq!(search_page.sessions[0].id, parent_id);
    }
}
