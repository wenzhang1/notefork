#[cfg(any(target_os = "macos", test))]
use std::process::Command;

use super::{ActiveTerminalHint, HarnessKind};

fn is_uuid_like(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Collect every harness CLI process (Codex / Claude) running under `root_pid`.
/// Callers pick among them using live activity signals (a Ghostty window can host both).
pub(crate) fn extract_terminal_hint_candidates_from_ps_rows(
    root_pid: i32,
    rows: &[(i32, i32, String)],
) -> Vec<(i32, ActiveTerminalHint)> {
    use std::collections::{HashMap, VecDeque};

    let mut children_by_ppid: HashMap<i32, Vec<(i32, &str)>> = HashMap::new();
    for (pid, ppid, args) in rows {
        children_by_ppid
            .entry(*ppid)
            .or_default()
            .push((*pid, args.as_str()));
    }

    let mut queue = VecDeque::new();
    queue.push_back(root_pid);
    let mut candidates: Vec<(i32, ActiveTerminalHint)> = Vec::new();

    while let Some(curr) = queue.pop_front() {
        let Some(children) = children_by_ppid.get(&curr) else {
            continue;
        };
        for &(pid, args) in children {
            queue.push_back(pid);
            let tokens: Vec<&str> = args.split_whitespace().collect();
            let Some(first) = tokens.first() else {
                continue;
            };
            let bin = std::path::Path::new(first)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(first)
                .to_ascii_lowercase();

            if bin == "codex" {
                let is_daemon = tokens
                    .iter()
                    .any(|t| matches!(*t, "app-server" | "daemon" | "pid-update-loop"));
                if is_daemon {
                    continue;
                }
                let session_id = tokens
                    .iter()
                    .find(|t| is_uuid_like(t))
                    .map(|s| (*s).to_string());
                candidates.push((
                    pid,
                    ActiveTerminalHint {
                        harness: Some(HarnessKind::Codex),
                        session_id,
                        cwd: None,
                    },
                ));
            } else if bin == "claude" {
                let mut session_id = None;
                for i in 0..tokens.len() {
                    if matches!(tokens[i], "--resume" | "-r") {
                        if let Some(next) = tokens.get(i + 1) {
                            if !next.starts_with('-') {
                                session_id = Some((*next).to_string());
                                break;
                            }
                        }
                    } else if let Some(rest) = tokens[i].strip_prefix("--resume=") {
                        if !rest.is_empty() {
                            session_id = Some(rest.to_string());
                            break;
                        }
                    }
                }
                candidates.push((
                    pid,
                    ActiveTerminalHint {
                        harness: Some(HarnessKind::Claude),
                        session_id,
                        cwd: None,
                    },
                ));
            } else if bin == "agy" {
                let mut session_id = None;
                for i in 1..tokens.len() {
                    if matches!(tokens[i], "--conversation" | "-r" | "--resume") {
                        if let Some(next) = tokens.get(i + 1) {
                            if !next.is_empty() && !next.starts_with('-') {
                                session_id = Some((*next).to_string());
                                break;
                            }
                        }
                    } else if let Some(rest) = tokens[i]
                        .strip_prefix("--conversation=")
                        .or_else(|| tokens[i].strip_prefix("--resume="))
                    {
                        if !rest.is_empty() {
                            session_id = Some(rest.to_string());
                            break;
                        }
                    }
                }
                candidates.push((
                    pid,
                    ActiveTerminalHint {
                        harness: Some(HarnessKind::Antigravity),
                        session_id,
                        cwd: None,
                    },
                ));
            }
        }
    }

    candidates
}

#[cfg(test)]
pub(crate) fn extract_terminal_hint_from_ps_rows(
    root_pid: i32,
    rows: &[(i32, i32, String)],
) -> Option<(i32, ActiveTerminalHint)> {
    let candidates = extract_terminal_hint_candidates_from_ps_rows(root_pid, rows);
    candidates
        .iter()
        .find(|(_, hint)| hint.session_id.is_some())
        .cloned()
        .or_else(|| candidates.into_iter().next())
}

#[cfg(any(target_os = "macos", test))]
fn detect_process_cwd(pid: i32) -> Option<String> {
    let output = Command::new("lsof")
        .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .find_map(|line| line.strip_prefix('n'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(any(target_os = "macos", test))]
fn is_session_id_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(any(target_os = "macos", test))]
struct ClaudeSessionRegistry {
    session_id: String,
    cwd: Option<String>,
    activity: Option<std::time::SystemTime>,
}

#[cfg(any(target_os = "macos", test))]
fn epoch_ms_to_system_time(ms: u64) -> Option<std::time::SystemTime> {
    if ms == 0 {
        return None;
    }
    std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_millis(ms))
}

#[cfg(any(target_os = "macos", test))]
fn take_latest(
    current: Option<std::time::SystemTime>,
    candidate: Option<std::time::SystemTime>,
) -> Option<std::time::SystemTime> {
    match (current, candidate) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

fn file_mtime(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Reads the `agy` CLI's last-opened conversation for a working directory from
/// `~/.gemini/antigravity-cli/cache/last_conversations.json` (`{ cwd: conversation_id }`).
#[cfg(any(target_os = "macos", test))]
fn read_agy_cli_last_conversation(
    antigravity_cli_brain: &std::path::Path,
    cwd: &str,
) -> Option<String> {
    let cli_home = antigravity_cli_brain.parent()?;
    let path = cli_home.join("cache").join("last_conversations.json");
    let raw = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let map = value.as_object()?;
    let id = [cwd, cwd.trim_end_matches('/')]
        .into_iter()
        .find_map(|key| map.get(key).and_then(serde_json::Value::as_str))
        .map(str::trim)
        .filter(|s| is_session_id_token(s))?;
    Some(id.to_string())
}

/// Activity timestamps for an `agy` CLI conversation: presence lock, per-conversation
/// SQLite db, and transcript file mtimes under `~/.gemini/antigravity-cli/`.
#[cfg(any(target_os = "macos", test))]
fn agy_cli_session_activity_mtime(
    antigravity_cli_brain: &std::path::Path,
    session_id: &str,
) -> Option<std::time::SystemTime> {
    if !is_session_id_token(session_id) {
        return None;
    }
    let mut activity = file_mtime(
        &antigravity_cli_brain
            .join(session_id)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
    );
    if let Some(cli_home) = antigravity_cli_brain.parent() {
        activity = take_latest(
            activity,
            file_mtime(&cli_home.join("presence").join(format!("{session_id}.lock"))),
        );
        activity = take_latest(
            activity,
            file_mtime(&cli_home.join("conversations").join(format!("{session_id}.db"))),
        );
    }
    activity
}

/// Latest transcript mtime for a Claude session (`~/.claude/projects/<project>/<id>.jsonl`).
#[cfg(any(target_os = "macos", test))]
fn claude_transcript_mtime(
    claude_projects_root: &std::path::Path,
    session_id: &str,
) -> Option<std::time::SystemTime> {
    if !is_session_id_token(session_id) {
        return None;
    }
    let file_name = format!("{session_id}.jsonl");
    let entries = std::fs::read_dir(claude_projects_root).ok()?;
    entries
        .flatten()
        .filter_map(|entry| {
            std::fs::metadata(entry.path().join(&file_name))
                .ok()?
                .modified()
                .ok()
        })
        .max()
}

/// Claude Code maintains a live per-process registry at `~/.claude/sessions/<pid>.json`
/// containing the process's current `sessionId`, `cwd`, and activity timestamps. It is
/// updated when the TUI switches conversations (e.g. `/resume`), so it is fresher than
/// the launch-time argv.
#[cfg(any(target_os = "macos", test))]
fn read_claude_session_registry(
    claude_projects_root: &std::path::Path,
    child_pid: i32,
) -> Option<ClaudeSessionRegistry> {
    let claude_home = claude_projects_root.parent()?;
    let registry_path = claude_home
        .join("sessions")
        .join(format!("{child_pid}.json"));
    let file_mtime = std::fs::metadata(&registry_path)
        .ok()
        .and_then(|m| m.modified().ok());
    let raw = std::fs::read_to_string(&registry_path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    if let Some(pid) = value.get("pid").and_then(serde_json::Value::as_i64) {
        if pid != i64::from(child_pid) {
            return None;
        }
    }
    let session_id = value
        .get("sessionId")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| is_session_id_token(s))?
        .to_string();
    let cwd = value
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut activity = file_mtime;
    for key in ["updatedAt", "statusUpdatedAt", "promptedAt"] {
        let ts = value
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .and_then(epoch_ms_to_system_time);
        activity = take_latest(activity, ts);
    }
    activity = take_latest(
        activity,
        claude_transcript_mtime(claude_projects_root, &session_id),
    );
    Some(ClaudeSessionRegistry {
        session_id,
        cwd,
        activity,
    })
}

#[cfg(any(target_os = "macos", test))]
fn codex_writer_lock_mtime(
    codex_sessions_root: &std::path::Path,
    session_id: &str,
) -> Option<std::time::SystemTime> {
    if !is_uuid_like(session_id) {
        return None;
    }
    let locks_dir = codex_sessions_root.parent()?.join("thread-writer-locks");
    std::fs::metadata(locks_dir.join(format!("{session_id}.lock")))
        .ok()?
        .modified()
        .ok()
}

/// Latest shell snapshot mtime for a Codex session (`~/.codex/shell_snapshots/<id>.<ns>.sh`).
/// Codex writes a snapshot whenever a thread becomes active (launch, resume, or in-TUI switch).
#[cfg(any(target_os = "macos", test))]
fn codex_shell_snapshot_mtime(
    codex_sessions_root: &std::path::Path,
    session_id: &str,
) -> Option<std::time::SystemTime> {
    if !is_uuid_like(session_id) {
        return None;
    }
    let snapshots_dir = codex_sessions_root.parent()?.join("shell_snapshots");
    let prefix = format!("{session_id}.");
    let entries = std::fs::read_dir(snapshots_dir).ok()?;
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            if name.starts_with(&prefix) && name.ends_with(".sh") {
                entry.metadata().ok()?.modified().ok()
            } else {
                None
            }
        })
        .max()
}

/// Latest rollout transcript mtime per Codex session id
/// (`~/.codex/sessions/YYYY/MM/DD/rollout-<ts>-<uuid>.jsonl`).
#[cfg(any(target_os = "macos", test))]
fn codex_rollout_activity(
    codex_sessions_root: &std::path::Path,
) -> std::collections::HashMap<String, std::time::SystemTime> {
    let mut activity = std::collections::HashMap::new();
    let mut stack = vec![codex_sessions_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                stack.push(entry.path());
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(stem) = name.strip_suffix(".jsonl") else {
                continue;
            };
            if !stem.starts_with("rollout-") || stem.len() < 36 {
                continue;
            }
            let id = &stem[stem.len() - 36..];
            if !is_uuid_like(id) {
                continue;
            }
            let Some(mtime) = entry.metadata().ok().and_then(|m| m.modified().ok()) else {
                continue;
            };
            let slot = activity.entry(id.to_string()).or_insert(mtime);
            if mtime > *slot {
                *slot = mtime;
            }
        }
    }
    activity
}

#[cfg(any(target_os = "macos", test))]
fn codex_session_activity_mtime(
    codex_sessions_root: &std::path::Path,
    session_id: &str,
    rollouts: &std::collections::HashMap<String, std::time::SystemTime>,
) -> Option<std::time::SystemTime> {
    let lock = codex_writer_lock_mtime(codex_sessions_root, session_id);
    let snapshot = codex_shell_snapshot_mtime(codex_sessions_root, session_id);
    let rollout = rollouts.get(session_id).copied();
    take_latest(take_latest(lock, snapshot), rollout)
}

#[cfg(any(target_os = "macos", test))]
fn newest_codex_active_session(
    codex_sessions_root: &std::path::Path,
    rollouts: &std::collections::HashMap<String, std::time::SystemTime>,
) -> Option<(std::time::SystemTime, String)> {
    let Some(codex_home) = codex_sessions_root.parent() else {
        return None;
    };
    let mut best: Option<(std::time::SystemTime, String)> = None;
    let mut consider = |mtime: std::time::SystemTime, id: &str| {
        if best.as_ref().is_none_or(|(prev, _)| mtime > *prev) {
            best = Some((mtime, id.to_string()));
        }
    };

    if let Ok(entries) = std::fs::read_dir(codex_home.join("thread-writer-locks")) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(stem) = name.strip_suffix(".lock") else {
                continue;
            };
            if !is_uuid_like(stem) {
                continue;
            }
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            consider(mtime, stem);
        }
    }

    if let Ok(entries) = std::fs::read_dir(codex_home.join("shell_snapshots")) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some((stem, _)) = name.split_once('.') else {
                continue;
            };
            if !name.ends_with(".sh") || !is_uuid_like(stem) {
                continue;
            }
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            consider(mtime, stem);
        }
    }

    for (id, mtime) in rollouts {
        consider(*mtime, id);
    }

    best
}

/// Refine a raw ps-derived hint using live per-process state that reflects in-TUI session
/// switches (Claude `~/.claude/sessions/<pid>.json`, Codex writer locks & shell snapshots),
/// and return the candidate's most recent activity timestamp.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn enrich_terminal_hint_activity(
    hint: &mut ActiveTerminalHint,
    child_pid: i32,
    codex_sessions_root: &std::path::Path,
    claude_projects_root: &std::path::Path,
    antigravity_cli_brain: &std::path::Path,
    rollouts: &std::collections::HashMap<String, std::time::SystemTime>,
) -> Option<std::time::SystemTime> {
    match hint.harness {
        Some(HarnessKind::Claude) => {
            let mut activity = None;
            if let Some(registry) =
                read_claude_session_registry(claude_projects_root, child_pid)
            {
                hint.session_id = Some(registry.session_id);
                if registry.cwd.is_some() {
                    hint.cwd = registry.cwd;
                }
                activity = registry.activity;
            }
            if activity.is_none() {
                if let Some(session_id) = hint.session_id.as_deref() {
                    activity = claude_transcript_mtime(claude_projects_root, session_id);
                }
            }
            if hint.cwd.is_none() {
                hint.cwd = detect_process_cwd(child_pid);
            }
            activity
        }
        Some(HarnessKind::Codex) => {
            let newest_active = newest_codex_active_session(codex_sessions_root, rollouts);
            match hint.session_id.clone() {
                Some(cmdline_id) => {
                    let cmdline_mtime = codex_session_activity_mtime(
                        codex_sessions_root,
                        &cmdline_id,
                        rollouts,
                    );
                    if let (Some(cmdline_mtime), Some((newest_mtime, newest_id))) =
                        (cmdline_mtime, newest_active)
                    {
                        if newest_id != cmdline_id && newest_mtime > cmdline_mtime {
                            // Another Codex thread became active after the process started
                            // (in-TUI `/resume` switch) — trust the newer activity.
                            hint.session_id = Some(newest_id.clone());
                            if hint.cwd.is_none() {
                                hint.cwd = detect_process_cwd(child_pid);
                            }
                            return Some(newest_mtime);
                        }
                    }
                    cmdline_mtime
                }
                None => {
                    if hint.cwd.is_none() {
                        hint.cwd = detect_process_cwd(child_pid);
                    }
                    if let Some((mtime, newest_id)) = newest_active {
                        hint.session_id = Some(newest_id);
                        Some(mtime)
                    } else {
                        None
                    }
                }
            }
        }
        Some(HarnessKind::Antigravity) => {
            if hint.cwd.is_none() {
                hint.cwd = detect_process_cwd(child_pid);
            }
            let mut used_mapping = false;
            if let Some(cwd) = hint.cwd.as_deref() {
                if let Some(active_id) =
                    read_agy_cli_last_conversation(antigravity_cli_brain, cwd)
                {
                    hint.session_id = Some(active_id);
                    used_mapping = true;
                }
            }
            let mut activity = hint
                .session_id
                .as_deref()
                .and_then(|sid| agy_cli_session_activity_mtime(antigravity_cli_brain, sid));
            if used_mapping {
                if let Some(cli_home) = antigravity_cli_brain.parent() {
                    activity = take_latest(
                        activity,
                        file_mtime(&cli_home.join("cache").join("last_conversations.json")),
                    );
                }
            }
            activity
        }
        _ => {
            if hint.session_id.is_none() && hint.cwd.is_none() {
                hint.cwd = detect_process_cwd(child_pid);
            }
            None
        }
    }
}

#[cfg(test)]
pub(crate) fn enrich_terminal_hint(
    hint: &mut ActiveTerminalHint,
    child_pid: i32,
    codex_sessions_root: &std::path::Path,
    claude_projects_root: &std::path::Path,
    antigravity_cli_brain: &std::path::Path,
) {
    let rollouts = codex_rollout_activity(codex_sessions_root);
    let _ = enrich_terminal_hint_activity(
        hint,
        child_pid,
        codex_sessions_root,
        claude_projects_root,
        antigravity_cli_brain,
        &rollouts,
    );
}

/// Enrich every candidate under the terminal and keep the one with the newest activity,
/// so a Ghostty window running several harnesses selects the conversation in use.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn pick_active_terminal_hint(
    candidates: Vec<(i32, ActiveTerminalHint)>,
    codex_sessions_root: &std::path::Path,
    claude_projects_root: &std::path::Path,
    antigravity_cli_brain: &std::path::Path,
) -> Option<(i32, ActiveTerminalHint)> {
    if candidates.len() <= 1 {
        let (pid, mut hint) = candidates.into_iter().next()?;
        let rollouts = codex_rollout_activity(codex_sessions_root);
        let _ = enrich_terminal_hint_activity(
            &mut hint,
            pid,
            codex_sessions_root,
            claude_projects_root,
            antigravity_cli_brain,
            &rollouts,
        );
        return Some((pid, hint));
    }
    let rollouts = codex_rollout_activity(codex_sessions_root);
    let mut best: Option<(i32, ActiveTerminalHint, Option<std::time::SystemTime>)> = None;
    for (pid, mut hint) in candidates {
        let activity = enrich_terminal_hint_activity(
            &mut hint,
            pid,
            codex_sessions_root,
            claude_projects_root,
            antigravity_cli_brain,
            &rollouts,
        );
        let is_newer = match (&best, activity) {
            (None, _) => true,
            (Some((_, _, None)), Some(_)) => true,
            (Some((_, _, Some(prev))), Some(cur)) => cur > *prev,
            _ => false,
        };
        if is_newer {
            best = Some((pid, hint, activity));
        }
    }
    best.map(|(pid, hint, _)| (pid, hint))
}

pub(crate) fn parse_ps_rows(stdout: &str) -> Vec<(i32, i32, String)> {
    let mut rows = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim_start();
        let Some(first_ws) = trimmed.find(char::is_whitespace) else {
            continue;
        };
        let pid_str = &trimmed[..first_ws];
        let after_pid = trimmed[first_ws..].trim_start();
        let (ppid_str, args) = match after_pid.find(char::is_whitespace) {
            Some(ws) => (&after_pid[..ws], after_pid[ws..].trim()),
            None => (after_pid, ""),
        };
        if let (Ok(pid), Ok(ppid)) = (pid_str.parse::<i32>(), ppid_str.parse::<i32>()) {
            rows.push((pid, ppid, args.to_string()));
        }
    }
    rows
}

#[cfg(target_os = "macos")]
pub fn detect_ghostty_active_session_hint(
    terminal_pid: i32,
    codex_sessions_root: &std::path::Path,
    claude_projects_root: &std::path::Path,
    antigravity_cli_brain: &std::path::Path,
) -> ActiveTerminalHint {
    let Ok(output) = Command::new("ps")
        .args(["-axww", "-o", "pid=,ppid=,args="])
        .output()
    else {
        return ActiveTerminalHint::default();
    };
    if !output.status.success() {
        return ActiveTerminalHint::default();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let rows = parse_ps_rows(&stdout);

    // Search descendants of the focused terminal PID first; for iTerm2 (whose shells live under
    // detached `iTermServer` daemons with ppid=1), also check `iTermServer` roots when needed.
    let mut candidates = extract_terminal_hint_candidates_from_ps_rows(terminal_pid, &rows);
    if candidates.is_empty() {
        let is_iterm = rows
            .iter()
            .find(|(pid, _, _)| *pid == terminal_pid)
            .is_some_and(|(_, _, args)| args.to_ascii_lowercase().contains("iterm"));
        if is_iterm {
            for (srv_pid, _, _) in rows
                .iter()
                .filter(|(_, _, args)| args.contains("iTermServer"))
            {
                candidates.extend(extract_terminal_hint_candidates_from_ps_rows(
                    *srv_pid, &rows,
                ));
            }
        }
    }

    match pick_active_terminal_hint(
        candidates,
        codex_sessions_root,
        claude_projects_root,
        antigravity_cli_brain,
    ) {
        Some((_, hint)) => hint,
        None => ActiveTerminalHint::default(),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn detect_ghostty_active_session_hint(
    _ghostty_pid: i32,
    _codex_sessions_root: &std::path::Path,
    _claude_projects_root: &std::path::Path,
    _antigravity_cli_brain: &std::path::Path,
) -> ActiveTerminalHint {
    ActiveTerminalHint::default()
}

pub fn is_session_running(
    cmdlines: &[String],
    harness: HarnessKind,
    session_id: &str,
) -> bool {
    if session_id.is_empty() || matches!(harness, HarnessKind::Cursor) {
        return false;
    }

    cmdlines
        .iter()
        .any(|line| cmdline_matches_session(line, harness, session_id))
}

fn cmdline_matches_session(line: &str, harness: HarnessKind, session_id: &str) -> bool {
    let tokens = tokenize_cmdline(line);
    let Some(first) = tokens.first() else {
        return false;
    };
    let bin = basename(first);

    match harness {
        HarnessKind::Claude => {
            let is_claude_bin = bin == "claude"
                || (matches!(bin, "node" | "bun")
                    && tokens
                        .get(1)
                        .is_some_and(|arg| arg.contains("claude-code") || basename(arg) == "claude" || basename(arg) == "claude.js"));
            if !is_claude_bin {
                return false;
            }
            let resume_eq = format!("--resume={session_id}");
            let session_eq = format!("--session-id={session_id}");
            tokens[1..]
                .windows(2)
                .any(|w| matches!(w[0].as_str(), "--resume" | "-r" | "--session-id") && w[1] == session_id)
                || tokens[1..].iter().any(|tok| tok == &resume_eq || tok == &session_eq)
        }
        HarnessKind::Codex => {
            let is_codex_bin = bin == "codex"
                || (matches!(bin, "node" | "bun")
                    && tokens.get(1).is_some_and(|arg| arg.contains("codex")));
            if !is_codex_bin {
                return false;
            }
            let resume_eq = format!("--resume={session_id}");
            tokens[1..]
                .windows(2)
                .any(|w| matches!(w[0].as_str(), "resume" | "--resume") && w[1] == session_id)
                || tokens[1..].iter().any(|tok| tok == &resume_eq)
        }
        HarnessKind::Antigravity => {
            if bin != "agy" {
                return false;
            }
            let conv_eq = format!("--conversation={session_id}");
            let resume_eq = format!("--resume={session_id}");
            tokens[1..]
                .windows(2)
                .any(|w| {
                    matches!(w[0].as_str(), "--conversation" | "-r" | "--resume")
                        && w[1] == session_id
                })
                || tokens[1..]
                    .iter()
                    .any(|tok| tok == &conv_eq || tok == &resume_eq)
        }
        HarnessKind::Cursor => false,
    }
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn tokenize_cmdline(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    let mut has_token = false;

    while let Some(ch) = chars.next() {
        match ch {
            '\\' if !in_single => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                    has_token = true;
                }
            }
            '\'' if !in_double => {
                in_single = !in_single;
                has_token = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                has_token = true;
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if has_token {
                    tokens.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            c => {
                cur.push(c);
                has_token = true;
            }
        }
    }

    if has_token {
        tokens.push(cur);
    }
    tokens
}
