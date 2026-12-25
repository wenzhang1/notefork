use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use super::discovery::{
    collect_jsonl_files, discover_antigravity_transcripts_for_roots, discover_cursor_transcripts,
};
use super::{CatalogEntry, WatchRoots, MAX_SESSIONS_PER_HARNESS};
use crate::adapters::{antigravity, codex, cursor, parse_summary_fast};
use crate::models::{HarnessKind, SessionPage, SessionSummary};

const MAX_SEARCH_SCAN_ENTRIES: usize = 250;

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
        let mut cursor_by_id: HashMap<String, (SystemTime, PathBuf)> = HashMap::new();
        for (id, path) in discover_cursor_transcripts(&roots.cursor_projects) {
            if cursor_meta.get(&id).is_some_and(|m| m.is_subagent)
                || cursor_archived.contains(&id)
            {
                continue;
            }
            let mtime = fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            match cursor_by_id.get(&id) {
                Some((prev_mtime, prev_path))
                    if *prev_mtime > mtime || (*prev_mtime == mtime && *prev_path >= path) => {}
                _ => {
                    cursor_by_id.insert(id, (mtime, path));
                }
            }
        }
        let mut cursor_candidates: Vec<(SystemTime, PathBuf)> = cursor_by_id.values().cloned().collect();
        for (id, molten_path, mtime) in cursor::discover_molten_sessions(&roots.cursor_user_dir) {
            if !cursor_archived.contains(&id) && !cursor_by_id.contains_key(&id) {
                cursor_by_id.insert(id, (mtime, molten_path.clone()));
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
            let mut cursor_by_id: HashMap<String, (SystemTime, PathBuf)> = HashMap::new();
            for (composer_id, path) in discover_cursor_transcripts(&roots.cursor_projects) {
                if cursor_meta.get(&composer_id).is_some_and(|m| m.is_subagent)
                    || cursor_archived.contains(&composer_id)
                    || excluded_ids.contains(&composer_id)
                {
                    continue;
                }
                let mtime = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                match cursor_by_id.get(&composer_id) {
                    Some((prev_mtime, prev_path))
                        if *prev_mtime > mtime
                            || (*prev_mtime == mtime && *prev_path >= path) => {}
                    _ => {
                        cursor_by_id.insert(composer_id, (mtime, path));
                    }
                }
            }
            for (_id, (mtime, path)) in &cursor_by_id {
                entries.push(CatalogEntry {
                    mtime: *mtime,
                    harness: HarnessKind::Cursor,
                    path: path.clone(),
                });
            }
            for (session_id, molten_path, mtime) in
                cursor::discover_molten_sessions(&roots.cursor_user_dir)
            {
                if !cursor_archived.contains(&session_id)
                    && !excluded_ids.contains(&session_id)
                    && !cursor_by_id.contains_key(&session_id)
                {
                    cursor_by_id.insert(session_id, (mtime, molten_path.clone()));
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

