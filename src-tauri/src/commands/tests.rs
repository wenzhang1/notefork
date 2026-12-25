use std::fs;
use std::sync::Mutex;

use serde_json::json;
use tempfile::tempdir;

use super::*;
use super::branching::*;
use super::dispatch::*;
use super::files::*;
use crate::adapters::codex;
use crate::git;
use crate::macos::{self, DispatchRequest, PlatformDriver, TerminalApp};
use crate::models::{
    Annotation, BranchEdge, BranchKind, BranchRequest, DispatchStatus, FrontmostApp, HarnessKind,
    SessionSummary, WorktreeBase,
};
use crate::store::Store;
use crate::watcher::WatchRoots;
use std::path::PathBuf;
use crate::macos::GHOSTTY_BUNDLE_ID;
use crate::models::AnnotationStatus;

#[derive(Default)]
struct StubDriverState {
    trusted: bool,
    fail_clipboard: bool,
    clipboard: Vec<String>,
    activated: Vec<String>,
    pastes: Vec<bool>,
    cmd_n: usize,
    cmdlines: Vec<String>,
    ghostty_spawns: Vec<(String, String)>,
}

struct StubDriver {
    state: Mutex<StubDriverState>,
}

impl StubDriver {
    fn new(trusted: bool) -> Self {
        Self {
            state: Mutex::new(StubDriverState {
                trusted,
                ..StubDriverState::default()
            }),
        }
    }
}

impl PlatformDriver for StubDriver {
    fn frontmost_app(&self) -> Option<FrontmostApp> {
        None
    }
    fn is_accessibility_trusted(&self) -> bool {
        self.state.lock().unwrap().trusted
    }
    fn set_clipboard(&self, text: &str) -> macos::Result<()> {
        let mut st = self.state.lock().unwrap();
        if st.fail_clipboard {
            return Err(macos::MacOsError::CommandFailed {
                program: "pbcopy".to_string(),
                stderr: "simulated clipboard failure".to_string(),
            });
        }
        st.clipboard.push(text.to_string());
        Ok(())
    }
    fn activate_app(&self, bundle_id: &str) -> macos::Result<()> {
        self.state
            .lock()
            .unwrap()
            .activated
            .push(bundle_id.to_string());
        Ok(())
    }
    fn send_paste(&self, auto_enter: bool) -> macos::Result<()> {
        self.state.lock().unwrap().pastes.push(auto_enter);
        Ok(())
    }
    fn send_cmd_n(&self) -> macos::Result<()> {
        self.state.lock().unwrap().cmd_n += 1;
        Ok(())
    }
    fn list_running_cmdlines(&self) -> macos::Result<Vec<String>> {
        Ok(self.state.lock().unwrap().cmdlines.clone())
    }
    fn spawn_ghostty(&self, cwd: &str, command: &str) -> macos::Result<()> {
        self.state
            .lock()
            .unwrap()
            .ghostty_spawns
            .push((cwd.to_string(), command.to_string()));
        Ok(())
    }
    fn open_accessibility_settings(&self) -> macos::Result<()> {
        Ok(())
    }
    fn reveal_in_finder(&self, _path: &str) -> macos::Result<()> {
        Ok(())
    }
}

fn seed_annotation(store: &Store, id: &str, session_id: &str) {
    store
        .upsert_annotation(&Annotation {
            id: id.to_string(),
            session_id: session_id.to_string(),
            turn_id: "t1".to_string(),
            quote: "quoted".to_string(),
            prefix: "".to_string(),
            suffix: "".to_string(),
            start_offset: 0,
            end_offset: 6,
            body: "comment".to_string(),
            status: AnnotationStatus::Draft,
            batch_id: None,
            created_at: "2026-12-22T01:00:00Z".to_string(),
            sent_at: None,
        })
        .unwrap();
}

#[test]
fn dispatch_keeps_draft_on_accessibility_missing_and_marks_sent_on_success() {
    let store = Store::open_in_memory().unwrap();
    seed_annotation(&store, "a1", "s1");

    let untrusted = StubDriver::new(false);
    let mut hid = false;
    let res = execute_dispatch_feedback(
        &store,
        &untrusted,
        DispatchRequest {
            viewed_session_id: "s1".to_string(),
            summoned_session_id: Some("s1".to_string()),
            summoned_app: Some(FrontmostApp {
                bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                pid: 1,
                name: "Ghostty".to_string(),
            }),
            formatted_text: "feedback".to_string(),
            auto_enter: false,
            force_paste: false,
        },
        &["a1".to_string()],
        || hid = true,
    )
    .unwrap();
    assert!(!hid);
    assert!(untrusted.state.lock().unwrap().activated.is_empty());
    assert_eq!(res.status, DispatchStatus::AccessibilityMissing);
    assert!(res.copied_to_clipboard);
    assert!(res.batch_id.is_none());
    assert_eq!(store.list_annotations("s1", false).unwrap().len(), 1);

    let trusted = StubDriver::new(true);
    let mut hid_mismatch = false;
    let mismatch = execute_dispatch_feedback(
        &store,
        &trusted,
        DispatchRequest {
            viewed_session_id: "s2".to_string(),
            summoned_session_id: Some("s1".to_string()),
            summoned_app: Some(FrontmostApp {
                bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                pid: 1,
                name: "Ghostty".to_string(),
            }),
            formatted_text: "feedback".to_string(),
            auto_enter: false,
            force_paste: false,
        },
        &["a1".to_string()],
        || hid_mismatch = true,
    )
    .unwrap();
    assert!(!hid_mismatch);
    assert_eq!(mismatch.status, DispatchStatus::SessionMismatch);
    assert_eq!(store.list_annotations("s1", false).unwrap().len(), 1);

    let mut hid_sent = false;
    let sent = execute_dispatch_feedback(
        &store,
        &trusted,
        DispatchRequest {
            viewed_session_id: "s1".to_string(),
            summoned_session_id: Some("s1".to_string()),
            summoned_app: Some(FrontmostApp {
                bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                pid: 1,
                name: "Ghostty".to_string(),
            }),
            formatted_text: "feedback".to_string(),
            auto_enter: false,
            force_paste: false,
        },
        &["a1".to_string()],
        || hid_sent = true,
    )
    .unwrap();
    assert!(hid_sent);
    assert_eq!(sent.status, DispatchStatus::Sent);
    assert!(sent.batch_id.is_some());
    assert!(store.list_annotations("s1", false).unwrap().is_empty());
}

#[test]
fn return_to_branch_guards_duplicate_writers_and_handles_antigravity() {
    let driver = StubDriver::new(true);
    driver
        .state
        .lock()
        .unwrap()
        .cmdlines
        .push("/opt/homebrew/bin/claude --resume sess-live".to_string());

    let running = execute_return_to_branch(
        &driver,
        HarnessKind::Claude,
        "sess-live".to_string(),
        "/tmp/repo".to_string(),
        "Live".to_string(),
        || {},
    )
    .unwrap();
    assert!(running.already_running);
    assert_eq!(running.activated_app, "Ghostty");
    assert!(driver.state.lock().unwrap().ghostty_spawns.is_empty());
    assert_eq!(driver.state.lock().unwrap().activated, vec![GHOSTTY_BUNDLE_ID]);

    let launched = execute_return_to_branch(
        &driver,
        HarnessKind::Codex,
        "sess-idle".to_string(),
        "/tmp/repo".to_string(),
        "Idle".to_string(),
        || {},
    )
    .unwrap();
    assert!(!launched.already_running);
    assert_eq!(
        driver.state.lock().unwrap().ghostty_spawns,
        vec![("/tmp/repo".to_string(), "codex resume 'sess-idle'".to_string())]
    );

    let ag = execute_return_to_branch(
        &driver,
        HarnessKind::Antigravity,
        "conv-42".to_string(),
        "".to_string(),
        "Auth Plan".to_string(),
        || {},
    )
    .unwrap();
    assert!(!ag.already_running);
    assert_eq!(ag.activated_app, "Antigravity");
    assert_eq!(ag.copied_identifier.as_deref(), Some("Auth Plan (conv-42)"));
    assert_eq!(
        driver.state.lock().unwrap().clipboard,
        vec!["Auth Plan (conv-42)"]
    );
}

#[test]
fn branch_session_copies_opening_prompt_and_enforces_antigravity_boundary() {
    let dir = tempdir().unwrap();
    let watch_roots = WatchRoots {
        claude_projects: dir.path().join("claude"),
        codex_sessions: dir.path().join("codex"),
        antigravity_brain: dir.path().join("agy"),
        ..WatchRoots::default()
    };
    let worktrees_root = dir.path().join("wt");
    let store = Store::open_in_memory().unwrap();
    let driver = StubDriver::new(true);

    // Seed a minimal Claude session JSONL.
    let claude_file = watch_roots.claude_projects.join("-tmp-r").join("orig.jsonl");
    fs::create_dir_all(claude_file.parent().unwrap()).unwrap();
    let claude_lines = [
        json!({
            "type": "user",
            "uuid": "u1",
            "parentUuid": null,
            "sessionId": "orig",
            "cwd": "/tmp/r",
            "timestamp": "2026-12-22T01:00:00Z",
            "message": { "role": "user", "content": "hi" }
        }),
        json!({
            "type": "assistant",
            "uuid": "a1",
            "parentUuid": "u1",
            "sessionId": "orig",
            "cwd": "/tmp/r",
            "timestamp": "2026-12-22T01:00:05Z",
            "message": { "role": "assistant", "content": [{ "type": "text", "text": "hello" }] }
        }),
    ];
    fs::write(
        &claude_file,
        claude_lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();

    let launched = execute_branch_session(
        &store,
        &watch_roots,
        &worktrees_root,
        &driver,
        BranchRequest {
            harness: HarnessKind::Claude,
            source_session_id: "orig".to_string(),
            source_file_path: claude_file.to_string_lossy().into_owned(),
            source_cwd: "/tmp/r".to_string(),
            target_turn_id: "u1".to_string(),
            target_turn_index: 1,
            target_anchor_id: "a1".to_string(),
            label: "try-alt".to_string(),
            notes: "test branch".to_string(),
            excluded_turn_ids: Vec::new(),
            selected_turn_ids: Vec::new(),
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: Some("Explore option B".to_string()),
            is_latest_turn: true,
            open_in_new_window: true,
        },
        || {},
    )
    .unwrap();

    assert!(launched.opening_prompt_copied);
    assert!(launched.new_session_id.is_some());
    assert_eq!(store.list_branch_edges().unwrap().len(), 1);
    {
        let st = driver.state.lock().unwrap();
        assert_eq!(st.clipboard, vec!["Explore option B"]);
        assert!(st.pastes.is_empty(), "must never inject keystrokes into Ghostty");
        assert_eq!(st.ghostty_spawns.len(), 1);
    }

    // Antigravity must reject worktree isolation.
    let ag_file = watch_roots
        .antigravity_brain
        .join("conv-1")
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    fs::create_dir_all(ag_file.parent().unwrap()).unwrap();
    fs::write(
        &ag_file,
        [
            json!({"type": "USER_INPUT", "step_index": 0, "created_at": "2026-12-22T01:00:00Z", "content": "Q1"}),
            json!({"type": "PLANNER_RESPONSE", "step_index": 1, "created_at": "2026-12-22T01:00:01Z", "content": "A1"}),
            json!({"type": "USER_INPUT", "step_index": 2, "created_at": "2026-12-22T01:01:00Z", "content": "Q2"}),
            json!({"type": "PLANNER_RESPONSE", "step_index": 3, "created_at": "2026-12-22T01:01:01Z", "content": "A2"}),
        ]
        .iter()
        .map(|v| serde_json::to_string(v).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
            + "\n",
    )
    .unwrap();

    assert!(execute_branch_session(
        &store,
        &watch_roots,
        &worktrees_root,
        &driver,
        BranchRequest {
            harness: HarnessKind::Antigravity,
            source_session_id: "conv-1".to_string(),
            source_file_path: ag_file.to_string_lossy().into_owned(),
            source_cwd: "".to_string(),
            target_turn_id: "step-0".to_string(),
            target_turn_index: 1,
            target_anchor_id: "step-1".to_string(),
            label: "bad-wt".to_string(),
            notes: "".to_string(),
            excluded_turn_ids: Vec::new(),
            selected_turn_ids: vec!["step-0".to_string()],
            isolate_worktree: true,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: false,
            open_in_new_window: false,
        },
        || {},
    )
    .is_err());

    // Antigravity (even on latest turn) uses Context Handoff (same as Cursor, no /fork),
    // creates a pending link, and calls Cmd+N + Cmd+V (no auto-enter).
    let ag_handoff = execute_branch_session(
        &store,
        &watch_roots,
        &worktrees_root,
        &driver,
        BranchRequest {
            harness: HarnessKind::Antigravity,
            source_session_id: "conv-1".to_string(),
            source_file_path: ag_file.to_string_lossy().into_owned(),
            source_cwd: "".to_string(),
            target_turn_id: "step-2".to_string(),
            target_turn_index: 2,
            target_anchor_id: "step-3".to_string(),
            label: "agy-branch".to_string(),
            notes: "from latest turn".to_string(),
            excluded_turn_ids: Vec::new(),
            selected_turn_ids: vec!["step-0".to_string(), "step-2".to_string()],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: false,
        },
        || {},
    )
    .unwrap();
    assert!(ag_handoff.pending_link.is_some());
    assert!(ag_handoff.handoff_markdown.is_some());
    assert_eq!(store.list_pending_links().unwrap().len(), 1);
    let st = driver.state.lock().unwrap();
    assert_eq!(st.cmd_n, 1);
    assert_eq!(st.pastes, vec![false]);
}

#[test]
fn branch_session_still_spawns_ghostty_when_opening_prompt_clipboard_fails() {
    let dir = tempdir().unwrap();
    let watch_roots = WatchRoots {
        claude_projects: dir.path().join("claude"),
        codex_sessions: dir.path().join("codex"),
        antigravity_brain: dir.path().join("agy"),
        ..WatchRoots::default()
    };
    let worktrees_root = dir.path().join("wt");
    let store = Store::open_in_memory().unwrap();
    let driver = StubDriver::new(true);
    driver.state.lock().unwrap().fail_clipboard = true;

    let claude_file = watch_roots.claude_projects.join("-tmp-r").join("orig.jsonl");
    fs::create_dir_all(claude_file.parent().unwrap()).unwrap();
    let lines = [
        json!({
            "type": "user",
            "uuid": "u1",
            "parentUuid": null,
            "sessionId": "orig",
            "cwd": "/tmp/r",
            "timestamp": "2026-12-22T01:00:00Z",
            "message": { "role": "user", "content": "hi" }
        }),
        json!({
            "type": "assistant",
            "uuid": "a1",
            "parentUuid": "u1",
            "sessionId": "orig",
            "cwd": "/tmp/r",
            "timestamp": "2026-12-22T01:00:05Z",
            "message": { "role": "assistant", "content": [{ "type": "text", "text": "hello" }] }
        }),
    ];
    fs::write(
        &claude_file,
        lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();

    let launched = execute_branch_session(
        &store,
        &watch_roots,
        &worktrees_root,
        &driver,
        BranchRequest {
            harness: HarnessKind::Claude,
            source_session_id: "orig".to_string(),
            source_file_path: claude_file.to_string_lossy().into_owned(),
            source_cwd: "/tmp/r".to_string(),
            target_turn_id: "u1".to_string(),
            target_turn_index: 1,
            target_anchor_id: "a1".to_string(),
            label: "pbcopy-fail".to_string(),
            notes: "".to_string(),
            excluded_turn_ids: Vec::new(),
            selected_turn_ids: Vec::new(),
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: Some("Explore option C".to_string()),
            is_latest_turn: true,
            open_in_new_window: true,
        },
        || {},
    )
    .unwrap();

    assert!(!launched.opening_prompt_copied);
    assert!(launched.message.contains("failed to copy"));
    assert!(launched.new_session_id.is_some());
    assert_eq!(store.list_branch_edges().unwrap().len(), 1);
    assert_eq!(driver.state.lock().unwrap().ghostty_spawns.len(), 1);
}

#[test]
fn sessions_cache_upsert_and_merge_keep_newest_first_without_clobbering() {
    let make = |id: &str, harness: HarnessKind, updated_at: &str| SessionSummary {
        id: id.to_string(),
        harness,
        title: format!("title-{updated_at}"),
        cwd: "/tmp".to_string(),
        file_path: format!("/tmp/{id}.jsonl"),
        updated_at: updated_at.to_string(),
        turn_count: 1,
        last_context_tokens: None,
        last_cache_read_tokens: None,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    };

    let cache = Mutex::new(Vec::new());
    // Simulate watcher updating s1 before initial scan finishes.
    upsert_session_cache_entry(&cache, make("s1", HarnessKind::Claude, "2026-12-22T03:00:00Z"));
    merge_sessions_cache(
        &cache,
        vec![
            make("s1", HarnessKind::Claude, "2026-12-22T01:00:00Z"),
            make("s2", HarnessKind::Antigravity, "2026-12-22T02:00:00Z"),
        ],
    );

    let guard = cache.lock().unwrap();
    assert_eq!(guard.len(), 2);
    assert_eq!(guard[0].id, "s1");
    assert_eq!(guard[0].updated_at, "2026-12-22T03:00:00Z");
    assert_eq!(guard[1].id, "s2");
}

#[test]
fn normalize_shortcut_parses_macos_modifier_names() {
    assert!(normalize_shortcut("Option+Space").is_ok());
    assert!(normalize_shortcut("Cmd+Shift+K").is_ok());
    assert!(normalize_shortcut("Ctrl+Alt+Space").is_ok());
    assert!(normalize_shortcut("").is_err());
    assert!(normalize_shortcut("Option++Space").is_err());
}

#[test]
fn dispatch_and_antigravity_report_clipboard_failure_honestly_without_premature_hide() {
    let store = Store::open_in_memory().unwrap();
    seed_annotation(&store, "a-fail", "s1");

    let driver = StubDriver::new(true);
    driver.state.lock().unwrap().fail_clipboard = true;

    let mut hid_trusted = false;
    let dispatch_res = execute_dispatch_feedback(
        &store,
        &driver,
        DispatchRequest {
            viewed_session_id: "s1".to_string(),
            summoned_session_id: Some("s1".to_string()),
            summoned_app: Some(FrontmostApp {
                bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                pid: 1,
                name: "Ghostty".to_string(),
            }),
            formatted_text: "feedback".to_string(),
            auto_enter: false,
            force_paste: false,
        },
        &["a-fail".to_string()],
        || hid_trusted = true,
    )
    .unwrap();
    assert!(!hid_trusted, "must not hide overlay when clipboard copy fails");
    assert_eq!(dispatch_res.status, DispatchStatus::CopiedOnly);
    assert!(!dispatch_res.copied_to_clipboard);
    assert!(dispatch_res.message.to_ascii_lowercase().contains("failed to copy"));
    assert_eq!(store.list_annotations("s1", false).unwrap().len(), 1);
    assert!(driver.state.lock().unwrap().activated.is_empty());

    let untrusted = StubDriver::new(false);
    untrusted.state.lock().unwrap().fail_clipboard = true;
    let mut hid_untrusted = false;
    let untrusted_res = execute_dispatch_feedback(
        &store,
        &untrusted,
        DispatchRequest {
            viewed_session_id: "s1".to_string(),
            summoned_session_id: Some("s1".to_string()),
            summoned_app: Some(FrontmostApp {
                bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                pid: 1,
                name: "Ghostty".to_string(),
            }),
            formatted_text: "feedback".to_string(),
            auto_enter: false,
            force_paste: false,
        },
        &["a-fail".to_string()],
        || hid_untrusted = true,
    )
    .unwrap();
    assert!(!hid_untrusted, "must not hide overlay when untrusted clipboard copy fails");
    assert_eq!(untrusted_res.status, DispatchStatus::AccessibilityMissing);
    assert!(!untrusted_res.copied_to_clipboard);
    assert!(untrusted_res.message.to_ascii_lowercase().contains("failed to copy"));

    // Antigravity return_to_branch
    let return_res = execute_return_to_branch(
        &driver,
        HarnessKind::Antigravity,
        "conv-99".to_string(),
        "".to_string(),
        "Plan".to_string(),
        || {},
    )
    .unwrap();
    assert!(return_res.copied_identifier.is_none());
    assert!(return_res.message.to_ascii_lowercase().contains("failed to copy"));

    // Antigravity /fork and historical handoff
    let dir = tempdir().unwrap();
    let watch_roots = WatchRoots {
        claude_projects: dir.path().join("claude"),
        codex_sessions: dir.path().join("codex"),
        antigravity_brain: dir.path().join("agy"),
        ..WatchRoots::default()
    };
    let worktrees_root = dir.path().join("wt");
    let ag_file = watch_roots
        .antigravity_brain
        .join("conv-99")
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    fs::create_dir_all(ag_file.parent().unwrap()).unwrap();
    fs::write(
        &ag_file,
        [
            json!({"type": "USER_INPUT", "step_index": 0, "created_at": "2026-12-22T01:00:00Z", "content": "Q1"}),
            json!({"type": "PLANNER_RESPONSE", "step_index": 1, "created_at": "2026-12-22T01:00:01Z", "content": "A1"}),
        ]
        .iter()
        .map(|v| serde_json::to_string(v).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
            + "\n",
    )
    .unwrap();

    let fork_res = execute_branch_session(
        &store,
        &watch_roots,
        &worktrees_root,
        &driver,
        BranchRequest {
            harness: HarnessKind::Antigravity,
            source_session_id: "conv-99".to_string(),
            source_file_path: ag_file.to_string_lossy().into_owned(),
            source_cwd: "".to_string(),
            target_turn_id: "step-0".to_string(),
            target_turn_index: 1,
            target_anchor_id: "step-1".to_string(),
            label: "fork-fail".to_string(),
            notes: "".to_string(),
            excluded_turn_ids: Vec::new(),
            selected_turn_ids: vec!["step-0".to_string()],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: false,
        },
        || {},
    )
    .unwrap();
    assert!(!fork_res.opening_prompt_copied);
    assert!(fork_res.message.to_ascii_lowercase().contains("failed to copy"));

    let handoff_res = execute_branch_session(
        &store,
        &watch_roots,
        &worktrees_root,
        &driver,
        BranchRequest {
            harness: HarnessKind::Antigravity,
            source_session_id: "conv-99".to_string(),
            source_file_path: ag_file.to_string_lossy().into_owned(),
            source_cwd: "".to_string(),
            target_turn_id: "step-0".to_string(),
            target_turn_index: 1,
            target_anchor_id: "step-1".to_string(),
            label: "handoff-fail".to_string(),
            notes: "".to_string(),
            excluded_turn_ids: Vec::new(),
            selected_turn_ids: vec!["step-0".to_string()],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: Some("Start".to_string()),
            is_latest_turn: false,
            open_in_new_window: false,
        },
        || {},
    )
    .unwrap();
    assert!(!handoff_res.opening_prompt_copied);
    assert!(handoff_res.message.to_ascii_lowercase().contains("failed to copy"));
}

#[test]
fn remove_worktree_clears_branch_edge_worktree_path_and_preserves_others() {
    let dir = tempdir().unwrap();
    let repo_root = dir.path().join("repo");
    let wt_root = dir.path().join("worktrees");
    fs::create_dir_all(&repo_root).unwrap();

    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo_root)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&["init"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test"]);
    fs::write(repo_root.join("README.md"), "hello\n").unwrap();
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "init"]);

    let wt = git::create_isolated_worktree(
        &repo_root,
        &wt_root,
        "cleanup-test",
        WorktreeBase::CurrentWorkingTree,
    )
    .unwrap();

    let store = Store::open_in_memory().unwrap();
    store.upsert_worktree(&wt).unwrap();
    store
        .insert_branch_edge(&BranchEdge {
            child_session_id: "child-removed".to_string(),
            parent_session_id: "parent".to_string(),
            parent_turn_id: "t1".to_string(),
            parent_turn_index: 1,
            harness: HarnessKind::Claude,
            branch_kind: BranchKind::NativeFork,
            label: "cleanup-test".to_string(),
            notes: "".to_string(),
            worktree_path: Some(wt.path.clone()),
            git_base_ref: Some(wt.base_ref.clone()),
            created_at: "2026-12-22T01:00:00Z".to_string(),
        })
        .unwrap();
    store
        .insert_branch_edge(&BranchEdge {
            child_session_id: "child-other".to_string(),
            parent_session_id: "parent".to_string(),
            parent_turn_id: "t1".to_string(),
            parent_turn_index: 1,
            harness: HarnessKind::Claude,
            branch_kind: BranchKind::NativeFork,
            label: "other-wt".to_string(),
            notes: "".to_string(),
            worktree_path: Some("/tmp/other-wt".to_string()),
            git_base_ref: Some(wt.base_ref.clone()),
            created_at: "2026-12-22T01:01:00Z".to_string(),
        })
        .unwrap();

    execute_remove_worktree(&store, &repo_root, &wt.path, false).unwrap();

    assert!(store.list_worktrees().unwrap().is_empty());
    let edges = store.list_branch_edges().unwrap();
    let removed_edge = edges.iter().find(|e| e.child_session_id == "child-removed").unwrap();
    let other_edge = edges.iter().find(|e| e.child_session_id == "child-other").unwrap();
    assert!(removed_edge.worktree_path.is_none());
    assert_eq!(other_edge.worktree_path.as_deref(), Some("/tmp/other-wt"));
}

#[test]
fn list_sessions_from_cache_scans_once_then_serves_enriched_cache() {
    let dir = tempdir().unwrap();
    let watch_roots = WatchRoots {
        claude_projects: dir.path().join("claude"),
        codex_sessions: dir.path().join("codex"),
        antigravity_brain: dir.path().join("agy"),
        ..WatchRoots::default()
    };
    let store = Store::open_in_memory().unwrap();
    let cache = Mutex::new(Vec::new());
    let initial_scan_done = Mutex::new(false);

    let claude_file = watch_roots.claude_projects.join("-tmp-r").join("s1.jsonl");
    fs::create_dir_all(claude_file.parent().unwrap()).unwrap();
    fs::write(
        &claude_file,
        [
            json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": null,
                "sessionId": "s1",
                "cwd": "/tmp/r",
                "timestamp": "2026-12-22T01:00:00Z",
                "message": { "role": "user", "content": "hi" }
            }),
        ]
        .iter()
        .map(|v| serde_json::to_string(v).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
            + "\n",
    )
    .unwrap();

    let first = list_sessions_from_cache(&store, &watch_roots, &cache, &initial_scan_done);
    assert!(*initial_scan_done.lock().unwrap());
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].id, "s1");

    // Remove the file from disk; subsequent call should serve directly from cache.
    fs::remove_file(&claude_file).unwrap();
    store
        .insert_branch_edge(&BranchEdge {
            child_session_id: "s1".to_string(),
            parent_session_id: "parent".to_string(),
            parent_turn_id: "t1".to_string(),
            parent_turn_index: 1,
            harness: HarnessKind::Claude,
            branch_kind: BranchKind::NativeFork,
            label: "cached-label".to_string(),
            notes: "".to_string(),
            worktree_path: Some("/tmp/wt-1".to_string()),
            git_base_ref: None,
            created_at: "2026-12-22T01:01:00Z".to_string(),
        })
        .unwrap();

    let second = list_sessions_from_cache(&store, &watch_roots, &cache, &initial_scan_done);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].id, "s1");
    assert_eq!(second[0].branch_label.as_deref(), Some("cached-label"));
    assert_eq!(second[0].worktree_path.as_deref(), Some("/tmp/wt-1"));
}

#[test]
fn session_window_defaults_to_latest_turns_supports_earlier_focus_incremental_and_lazy_steps() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    let rollout_path = dir.path().join("rollout-large.jsonl");

    // Build a >1 MiB Codex rollout (25 turns) with large encrypted reasoning & tool outputs
    // to trigger lazy_steps mode, byte-range seek step loading, and incremental tail append.
    let mut content = String::new();
    content.push_str(
        &serde_json::to_string(&json!({
            "timestamp": "2026-12-22T00:00:00Z",
            "type": "session_meta",
            "payload": { "id": "codex-big", "cwd": "/tmp/codex-big" }
        }))
        .unwrap(),
    );
    content.push('\n');

    let huge_encrypted = "E".repeat(45_000);
    let huge_output = "O".repeat(20_000);
    for i in 1..=25usize {
        let ts = format!("2026-12-22T00:{:02}:00Z", i);
        for rec in [
            json!({
                "timestamp": ts,
                "type": "turn_context",
                "payload": { "turn_id": format!("t-{i}"), "cwd": "/tmp/codex-big" }
            }),
            json!({
                "timestamp": ts,
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{ "type": "input_text", "text": format!("User question #{i}") }]
                }
            }),
            json!({
                "timestamp": ts,
                "type": "response_item",
                "payload": {
                    "type": "reasoning",
                    "summary": [{ "type": "summary_text", "text": format!("Thinking for turn {i}") }],
                    "encrypted_content": huge_encrypted
                }
            }),
            json!({
                "timestamp": ts,
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call",
                    "call_id": format!("call-{i}"),
                    "name": "shell",
                    "input": { "command": format!("echo turn-{i}") }
                }
            }),
            json!({
                "timestamp": ts,
                "type": "response_item",
                "payload": {
                    "type": "custom_tool_call_output",
                    "call_id": format!("call-{i}"),
                    "output": { "output": format!("ok-{i} {huge_output}"), "metadata": { "exit_code": 0 } }
                }
            }),
            json!({
                "timestamp": ts,
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": format!("## Answer #{i}\n\nFinal reply for turn {i}.") }]
                }
            }),
            json!({
                "timestamp": ts,
                "type": "event_msg",
                "payload": { "type": "task_complete", "turn_id": format!("t-{i}") }
            }),
        ] {
            content.push_str(&serde_json::to_string(&rec).unwrap());
            content.push('\n');
        }
    }
    assert!(content.len() as u64 > codex::LAZY_STEPS_THRESHOLD_BYTES);
    fs::write(&rollout_path, &content).unwrap();

    let mut cache = SessionDetailCache::default();

    // 1. Default window returns latest 15 turns (#11..=#25) with full 25-turn outline & lazy steps
    let latest = build_session_window(
        &mut cache,
        &store,
        HarnessKind::Codex,
        &rollout_path,
        None,
        15,
        None,
    )
    .unwrap();
    assert_eq!(latest.total_turns, 25);
    assert_eq!(latest.outline.len(), 25);
    assert_eq!(latest.window_start, 10);
    assert_eq!(latest.window_end, 25);
    assert!(latest.has_earlier);
    assert!(!latest.has_later);
    assert_eq!(latest.turns.len(), 15);
    assert_eq!(latest.turns.first().unwrap().index, 11);
    assert_eq!(latest.turns.last().unwrap().index, 25);
    let turn25 = latest.turns.last().unwrap();
    assert!(turn25.steps_lazy);
    assert_eq!(turn25.thinking_count, 1);
    assert_eq!(turn25.tool_call_count, 1);
    assert!(turn25.tool_calls.is_empty());

    // 2. Load earlier page (end_exclusive = 10 -> turns #1..=#10)
    let earlier = build_session_window(
        &mut cache,
        &store,
        HarnessKind::Codex,
        &rollout_path,
        Some(10),
        15,
        None,
    )
    .unwrap();
    assert_eq!(earlier.window_start, 0);
    assert_eq!(earlier.window_end, 10);
    assert!(!earlier.has_earlier);
    assert!(earlier.has_later);
    assert_eq!(earlier.turns.first().unwrap().index, 1);
    assert_eq!(earlier.turns.last().unwrap().index, 10);

    // 3. Focus a historical turn (#3)
    let focused = build_session_window(
        &mut cache,
        &store,
        HarnessKind::Codex,
        &rollout_path,
        None,
        15,
        Some(3),
    )
    .unwrap();
    assert!(focused.turns.iter().any(|t| t.index == 3));
    assert!(focused.has_later);

    // 4. Lazy step expansion seeks ONLY Turn #25's byte range and returns exact thinking + tool output
    let steps = load_turn_steps_cached(&mut cache, HarnessKind::Codex, &rollout_path, "t-25")
        .unwrap();
    assert_eq!(steps.turn_id, "t-25");
    assert_eq!(steps.thinkings, vec!["Thinking for turn 25"]);
    assert_eq!(steps.tool_calls.len(), 1);
    assert_eq!(steps.tool_calls[0].name, "shell");
    assert!(steps.tool_calls[0]
        .output_summary
        .as_deref()
        .unwrap_or("")
        .starts_with("ok-25"));

    // 5. Append Turn #26 and confirm incremental tail refresh updates total_turns to 26
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&rollout_path)
        .unwrap();
    use std::io::Write as _;
    for rec in [
        json!({
            "timestamp": "2026-12-22T00:26:00Z",
            "type": "turn_context",
            "payload": { "turn_id": "t-26", "cwd": "/tmp/codex-big" }
        }),
        json!({
            "timestamp": "2026-12-22T00:26:01Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Appended question #26" }]
            }
        }),
        json!({
            "timestamp": "2026-12-22T00:26:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "Appended reply #26" }]
            }
        }),
    ] {
        writeln!(file, "{}", serde_json::to_string(&rec).unwrap()).unwrap();
    }
    drop(file);

    let after_append = build_session_window(
        &mut cache,
        &store,
        HarnessKind::Codex,
        &rollout_path,
        None,
        15,
        None,
    )
    .unwrap();
    assert_eq!(after_append.total_turns, 26);
    assert_eq!(after_append.turns.last().unwrap().id, "t-26");
    assert_eq!(
        after_append.turns.last().unwrap().assistant_markdown,
        "Appended reply #26"
    );
}

#[test]
#[ignore]
fn bench_real_codex_rollout_window_and_cache() {
    let home = std::env::var("HOME").unwrap();
    let path = PathBuf::from(&home).join(
        ".codex/sessions/2026/12/15/rollout-2026-12-15T00-57-17-01a278eb-95d3-7ee2-af0a-805ac2ad95b1.jsonl",
    );
    if !path.exists() {
        return;
    }
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("bench.db")).unwrap();
    let mut cache = SessionDetailCache::default();

    let t0 = std::time::Instant::now();
    let win1 = build_session_window(&mut cache, &store, HarnessKind::Codex, &path, None, 15, None).unwrap();
    let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t1 = std::time::Instant::now();
    let win2 = build_session_window(&mut cache, &store, HarnessKind::Codex, &path, None, 15, None).unwrap();
    let hot_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let ipc_bytes = serde_json::to_vec(&win1).unwrap().len();
    let last_with_steps = win1
        .turns
        .iter()
        .rev()
        .find(|t| t.tool_call_count > 0)
        .map(|t| t.id.clone());
    let step_ms = if let Some(tid) = last_with_steps {
        let t2 = std::time::Instant::now();
        let steps = load_turn_steps_cached(&mut cache, HarnessKind::Codex, &path, &tid).unwrap();
        let ms = t2.elapsed().as_secs_f64() * 1000.0;
        println!(
            "BENCH lazy_steps turn={tid}: thinkings={} tool_calls={} elapsed={ms:.2}ms",
            steps.thinkings.len(),
            steps.tool_calls.len()
        );
        ms
    } else {
        0.0
    };

    println!(
        "BENCH 274MB Codex: total_turns={} window_turns={} cold={cold_ms:.1}ms hot={hot_ms:.2}ms ipc_kb={:.1}KB lazy_step={step_ms:.2}ms",
        win1.total_turns,
        win1.turns.len(),
        ipc_bytes as f64 / 1024.0
    );
    assert_eq!(win1.total_turns, win2.total_turns);
}

#[test]
fn read_local_image_encodes_png_handles_missing_and_rejects_non_images() {
    let dir = tempdir().unwrap();
    let png_path = dir.path().join("sample.png");
    fs::write(&png_path, b"\x89PNG\r\n\x1a\nhello").unwrap();

    let encoded = read_local_image_sync(png_path.to_str().unwrap())
        .unwrap()
        .unwrap();
    assert!(encoded.starts_with("data:image/png;base64,"));

    // Data URL passthrough
    let passthrough = read_local_image_sync("data:image/jpeg;base64,AAAA")
        .unwrap()
        .unwrap();
    assert_eq!(passthrough, "data:image/jpeg;base64,AAAA");

    // Missing image file gracefully returns None (e.g. expired macOS temp screenshot)
    let missing = dir.path().join("expired.png");
    assert_eq!(read_local_image_sync(missing.to_str().unwrap()).unwrap(), None);

    // Non-image files are rejected
    let secret = dir.path().join("notes.txt");
    fs::write(&secret, b"secret").unwrap();
    assert!(read_local_image_sync(secret.to_str().unwrap()).is_err());
}

#[test]
fn antigravity_cli_branch_and_return_use_agy_cli_in_terminal() {
    let dir = tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let cli_file = dir
        .path()
        .join(".gemini/antigravity-cli/brain/conv-cli/.system_generated/logs/transcript.jsonl");
    fs::create_dir_all(cli_file.parent().unwrap()).unwrap();
    let lines = [
        json!({
            "step_index": 0,
            "type": "USER_INPUT",
            "created_at": "2026-12-24T07:00:00Z",
            "content": "<USER_REQUEST>\nInspect branch\n</USER_REQUEST>"
        }),
        json!({
            "step_index": 1,
            "type": "PLANNER_RESPONSE",
            "created_at": "2026-12-24T07:01:00Z",
            "content": "Current branch is main."
        }),
    ];
    fs::write(
        &cli_file,
        lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();

    let watch_roots = WatchRoots {
        antigravity_cli_brain: dir.path().join(".gemini/antigravity-cli/brain"),
        ..WatchRoots::default()
    };
    let driver = StubDriver::new(true);
    let mut hid = false;
    let res = execute_branch_session(
        &store,
        &watch_roots,
        dir.path(),
        &driver,
        BranchRequest {
            harness: HarnessKind::Antigravity,
            source_session_id: "conv-cli".into(),
            source_file_path: cli_file.to_string_lossy().to_string(),
            source_cwd: dir.path().to_string_lossy().to_string(),
            target_turn_id: "step-0".into(),
            target_turn_index: 1,
            target_anchor_id: "step-0".into(),
            label: "CLI branch".into(),
            notes: "".into(),
            excluded_turn_ids: vec![],
            selected_turn_ids: vec!["step-0".into()],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: false,
        },
        || hid = true,
    )
    .unwrap();

    assert!(hid);
    assert!(res.pending_link.is_some());
    assert!(res.message.contains("agy CLI"));
    {
        let state = driver.state.lock().unwrap();
        assert_eq!(state.ghostty_spawns.len(), 1);
        assert_eq!(state.ghostty_spawns[0].1, "agy");
        assert!(state.activated.is_empty());
        assert_eq!(state.cmd_n, 0);
        assert!(state.pastes.is_empty());
        assert!(!state.clipboard.is_empty());
    }

    // Return to branch launches the conversation in a terminal via agy CLI.
    let mut hid_return = false;
    driver.state.lock().unwrap().ghostty_spawns.clear();
    let ret = execute_return_to_branch_with_source(
        &driver,
        HarnessKind::Antigravity,
        "conv-cli".into(),
        dir.path().to_string_lossy().to_string(),
        "CLI branch".into(),
        Some(cli_file.to_str().unwrap()),
        None,
        TerminalApp::Ghostty,
        || hid_return = true,
    )
    .unwrap();
    assert!(hid_return);
    assert!(!ret.already_running);
    assert!(ret.message.contains("agy CLI"));
    {
        let state = driver.state.lock().unwrap();
        assert_eq!(state.ghostty_spawns.len(), 1);
        assert_eq!(state.ghostty_spawns[0].1, "agy --conversation 'conv-cli'");
    }

    // If the CLI conversation is already running, switch to that terminal instead.
    {
        let mut state = driver.state.lock().unwrap();
        state.ghostty_spawns.clear();
        state.activated.clear();
        state.cmdlines = vec!["/Users/u/.local/bin/agy --conversation=conv-cli".into()];
    }
    let ghostty = FrontmostApp {
        bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
        pid: 1,
        name: "Ghostty".to_string(),
    };
    let ret_running = execute_return_to_branch_with_source(
        &driver,
        HarnessKind::Antigravity,
        "conv-cli".into(),
        dir.path().to_string_lossy().to_string(),
        "CLI branch".into(),
        Some(cli_file.to_str().unwrap()),
        Some(&ghostty),
        TerminalApp::Ghostty,
        || {},
    )
    .unwrap();
    assert!(ret_running.already_running);
    let state = driver.state.lock().unwrap();
    assert!(state.ghostty_spawns.is_empty());
    assert_eq!(state.activated, vec![GHOSTTY_BUNDLE_ID.to_string()]);
}

#[test]
fn cursor_handoff_keeps_window_open_when_accessibility_missing_and_delete_hides_synthetic_branch(
) {
    let dir = tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let cursor_file = dir.path().join("cursor-parent.jsonl");
    let lines = [
        json!({
            "role": "user",
            "message": { "content": [{ "type": "text", "text": "<user_query>Inspect branch</user_query>" }] }
        }),
        json!({
            "role": "assistant",
            "message": { "content": [{ "type": "text", "text": "Current branch is main." }] }
        }),
    ];
    fs::write(
        &cursor_file,
        lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();

    let watch_roots = WatchRoots {
        claude_projects: dir.path().join("claude"),
        codex_sessions: dir.path().join("codex"),
        antigravity_brain: dir.path().join("agy"),
        antigravity_cli_brain: dir.path().join("agy-cli"),
        cursor_projects: dir.path().join("cursor"),
        cursor_user_dir: dir.path().join("cursor-user"),
    };
    let untrusted = StubDriver::new(false);
    let mut hid = false;
    let res = execute_branch_session(
        &store,
        &watch_roots,
        dir.path(),
        &untrusted,
        BranchRequest {
            harness: HarnessKind::Cursor,
            source_session_id: "cursor-parent".into(),
            source_file_path: cursor_file.to_string_lossy().to_string(),
            source_cwd: dir.path().to_string_lossy().to_string(),
            target_turn_id: "turn-1".into(),
            target_turn_index: 1,
            target_anchor_id: "turn-1".into(),
            label: "测试分支".into(),
            notes: "".into(),
            excluded_turn_ids: vec![],
            selected_turn_ids: vec!["turn-1".into()],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: false,
        },
        || hid = true,
    )
    .unwrap();

    assert!(!hid, "window must stay visible when Accessibility is missing");
    assert!(untrusted.state.lock().unwrap().activated.is_empty());
    assert!(!untrusted.state.lock().unwrap().clipboard.is_empty());
    assert!(res.accessibility_missing);
    assert!(res.handoff_markdown.is_some());
    assert!(res.pending_link.is_some());

    // Dismissing a branch suppresses synthetic branch_parent_id during enrichment
    store.delete_branch_edge("codex-child").unwrap();
    let mut summaries = vec![SessionSummary {
        id: "codex-child".into(),
        harness: HarnessKind::Codex,
        title: "Child".into(),
        cwd: "/tmp".into(),
        file_path: "/tmp/codex-child.jsonl".into(),
        updated_at: "2026-12-22T12:00:00Z".into(),
        turn_count: 1,
        last_context_tokens: None,
        last_cache_read_tokens: None,
        branch_parent_id: Some("codex-root".into()),
        branch_label: Some("old-fork".into()),
        worktree_path: None,
    }];
    enrich_summaries_with_roots(&store, &mut summaries, None, None, None, None);
    assert!(summaries[0].branch_parent_id.is_none());
    assert!(summaries[0].branch_label.is_none());
}

#[test]
fn enrich_summaries_reads_antigravity_cli_metadata_db() {
    let dir = tempdir().unwrap();
    let app_home = dir.path().join(".gemini/antigravity");
    let app_brain = app_home.join("brain");
    let cli_home = dir.path().join(".gemini/antigravity-cli");
    let cli_brain = cli_home.join("brain");
    fs::create_dir_all(&app_brain).unwrap();
    fs::create_dir_all(&cli_brain).unwrap();

    let conn = rusqlite::Connection::open(cli_home.join("conversation_summaries.db")).unwrap();
    conn.execute_batch(
        "CREATE TABLE conversation_summaries (
            conversation_id TEXT PRIMARY KEY,
            title TEXT NOT NULL DEFAULT '',
            preview TEXT NOT NULL DEFAULT '',
            workspace_uris TEXT NOT NULL DEFAULT '',
            parent_conversation_id TEXT NOT NULL DEFAULT '',
            nesting_depth INTEGER NOT NULL DEFAULT 0
        );
        INSERT INTO conversation_summaries VALUES (
            'cli-conv-1',
            'CLI Session Title',
            'CLI Session Title',
            '[\"file:///Users/dev/workspace/notefork\"]',
            '',
            0
        );",
    )
    .unwrap();

    let store = Store::open_in_memory().unwrap();
    let mut summaries = vec![SessionSummary {
        id: "cli-conv-1".into(),
        harness: HarnessKind::Antigravity,
        title: "cli-conv-1".into(),
        cwd: String::new(),
        file_path: "/tmp/transcript.jsonl".into(),
        updated_at: "2026-12-24T07:00:00Z".into(),
        turn_count: 1,
        last_context_tokens: None,
        last_cache_read_tokens: None,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    }];
    enrich_summaries_with_roots(
        &store,
        &mut summaries,
        None,
        Some(&app_brain),
        Some(&cli_brain),
        None,
    );
    assert_eq!(summaries[0].title, "CLI Session Title");
    assert_eq!(summaries[0].cwd, "/Users/dev/workspace/notefork");
}

#[test]
fn deleting_codex_branch_hides_it_from_cache_list_and_overlay() {
    let store = Store::open_in_memory().unwrap();
    let parent = SessionSummary {
        id: "019d0000-2222-7000-8000-000000000001".into(),
        harness: HarnessKind::Codex,
        title: "Parent Codex".into(),
        cwd: "/Users/dev/repo".into(),
        file_path: "/tmp/rollout-2026-12-23T01-00-00-019d0000-2222-7000-8000-000000000001.jsonl"
            .into(),
        updated_at: "2026-12-23T01:00:00Z".into(),
        turn_count: 2,
        last_context_tokens: None,
        last_cache_read_tokens: None,
        branch_parent_id: None,
        branch_label: None,
        worktree_path: None,
    };
    let child = SessionSummary {
        id: "019d0000-2222-7000-8000-000000000002".into(),
        harness: HarnessKind::Codex,
        title: "Deleted Fork".into(),
        cwd: "/Users/dev/repo".into(),
        file_path: "/tmp/rollout-2026-12-23T02-00-00-019d0000-2222-7000-8000-000000000002.jsonl"
            .into(),
        updated_at: "2026-12-23T02:00:00Z".into(),
        turn_count: 2,
        last_context_tokens: None,
        last_cache_read_tokens: None,
        branch_parent_id: Some(parent.id.clone()),
        branch_label: Some("fork-1".into()),
        worktree_path: None,
    };
    store
        .insert_branch_edge(&BranchEdge {
            child_session_id: child.id.clone(),
            parent_session_id: parent.id.clone(),
            parent_turn_id: "turn-2".into(),
            parent_turn_index: 2,
            harness: HarnessKind::Codex,
            branch_kind: BranchKind::NativeFork,
            label: "fork-1".into(),
            notes: "".into(),
            worktree_path: None,
            git_base_ref: None,
            created_at: "2026-12-23T02:00:00Z".into(),
        })
        .unwrap();

    let sessions_cache = Mutex::new(vec![child.clone(), parent.clone()]);
    let initial_scan_done = Mutex::new(true);
    let overlay = Mutex::new(OverlayState {
        summoned_app: None,
        summoned_session_id: Some(child.id.clone()),
        summoned_session: Some(child.clone()),
        session_match_exact: true,
        current_hotkey: None,
        ..OverlayState::default()
    });

    execute_delete_branch_edge(
        &store,
        &WatchRoots::default(),
        &sessions_cache,
        None,
        None,
        &overlay,
        &child.id,
        false,
        None,
        None,
    )
    .unwrap();

    let visible = list_sessions_from_cache(
        &store,
        &WatchRoots::default(),
        &sessions_cache,
        &initial_scan_done,
    );
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, parent.id);

    let ov = overlay.lock().unwrap();
    assert!(ov.summoned_session_id.is_none());
    assert!(ov.summoned_session.is_none());
    assert!(!ov.session_match_exact);
}

#[test]
fn delete_branch_optionally_removes_codex_jsonl_and_blocks_outside_or_external_files() {
    let dir = tempdir().unwrap();
    let codex_dir = dir.path().join(".codex/sessions/2026/12/23");
    let agy_dir = dir.path().join(".gemini/antigravity/brain/conv-1");
    fs::create_dir_all(&codex_dir).unwrap();
    fs::create_dir_all(&agy_dir).unwrap();

    let keep_file = codex_dir.join("rollout-2026-12-23T01-00-00-keep.jsonl");
    let remove_file = codex_dir.join("rollout-2026-12-23T02-00-00-remove.jsonl");
    let outside_file = dir.path().join("outside.jsonl");
    let agy_file = agy_dir.join("transcript.jsonl");
    fs::write(&keep_file, "{}\n").unwrap();
    fs::write(&remove_file, "{}\n").unwrap();
    fs::write(&outside_file, "{}\n").unwrap();
    fs::write(&agy_file, "{}\n").unwrap();

    let roots = WatchRoots {
        codex_sessions: dir.path().join(".codex/sessions"),
        antigravity_brain: dir.path().join(".gemini/antigravity/brain"),
        ..WatchRoots::default()
    };
    let store = Store::open_in_memory().unwrap();
    let sessions_cache = Mutex::new(Vec::new());
    let overlay = Mutex::new(OverlayState::default());

    // delete_local_file = false keeps the Codex file intact
    execute_delete_branch_edge(
        &store,
        &roots,
        &sessions_cache,
        None,
        None,
        &overlay,
        "keep-id",
        false,
        Some(keep_file.to_str().unwrap()),
        Some(HarnessKind::Codex),
    )
    .unwrap();
    assert!(keep_file.exists());

    // delete_local_file = true removes a Codex JSONL inside codex_sessions
    execute_delete_branch_edge(
        &store,
        &roots,
        &sessions_cache,
        None,
        None,
        &overlay,
        "remove-id",
        true,
        Some(remove_file.to_str().unwrap()),
        Some(HarnessKind::Codex),
    )
    .unwrap();
    assert!(!remove_file.exists());

    // Antigravity/Cursor files are never deleted even if delete_local_file = true
    execute_delete_branch_edge(
        &store,
        &roots,
        &sessions_cache,
        None,
        None,
        &overlay,
        "conv-1",
        true,
        Some(agy_file.to_str().unwrap()),
        Some(HarnessKind::Antigravity),
    )
    .unwrap();
    assert!(agy_file.exists());

    // Refuses to delete files outside the allowed Codex/Claude watch root
    let err = execute_delete_branch_edge(
        &store,
        &roots,
        &sessions_cache,
        None,
        None,
        &overlay,
        "evil-id",
        true,
        Some(outside_file.to_str().unwrap()),
        Some(HarnessKind::Codex),
    );
    assert!(err.is_err());
    assert!(outside_file.exists());
}

#[test]
fn codex_fork_pastes_slash_resume_by_default_and_spawns_window_when_requested() {
    let dir = tempdir().unwrap();
    let codex_dir = dir.path().join(".codex/sessions/2026/12/23");
    fs::create_dir_all(&codex_dir).unwrap();
    let src_id = "019d0000-3333-7000-8000-000000000001";
    let src_file = codex_dir.join(format!("rollout-2026-12-23T01-00-00-{src_id}.jsonl"));
    let lines = [
        json!({
            "timestamp": "2026-12-23T01:00:00Z",
            "type": "session_meta",
            "payload": { "id": src_id, "cwd": "/tmp/repo" }
        }),
        json!({
            "timestamp": "2026-12-23T01:00:01Z",
            "type": "event_msg",
            "payload": { "type": "task_started", "turn_id": "t-1" }
        }),
        json!({
            "timestamp": "2026-12-23T01:00:02Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Inspect PR" }]
            }
        }),
        json!({
            "timestamp": "2026-12-23T01:00:03Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "PR looks good." }]
            }
        }),
        json!({
            "timestamp": "2026-12-23T01:00:04Z",
            "type": "event_msg",
            "payload": { "type": "task_complete", "turn_id": "t-1" }
        }),
    ];
    fs::write(
        &src_file,
        lines
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();

    let roots = WatchRoots {
        codex_sessions: dir.path().join(".codex/sessions"),
        ..WatchRoots::default()
    };
    let store = Store::open_in_memory().unwrap();

    // 1. Default (open_in_new_window = false): pastes `/resume <new_id>` in Ghostty without spawning a new window.
    let driver = StubDriver::new(true);
    let mut hid = false;
    let inline_res = execute_branch_session(
        &store,
        &roots,
        dir.path(),
        &driver,
        BranchRequest {
            harness: HarnessKind::Codex,
            source_session_id: src_id.into(),
            source_file_path: src_file.to_string_lossy().into_owned(),
            source_cwd: "/tmp/repo".into(),
            target_turn_id: "t-1".into(),
            target_turn_index: 1,
            target_anchor_id: "t-1".into(),
            label: "inline-resume".into(),
            notes: "".into(),
            excluded_turn_ids: vec![],
            selected_turn_ids: vec![],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: false,
        },
        || hid = true,
    )
    .unwrap();
    let new_id = inline_res.new_session_id.expect("new codex session id");
    assert!(hid);
    assert!(!inline_res.accessibility_missing);
    {
        let st = driver.state.lock().unwrap();
        assert!(st.ghostty_spawns.is_empty(), "must not spawn new Ghostty window");
        assert_eq!(st.clipboard, vec![format!("/resume {new_id}")]);
        assert_eq!(st.activated, vec![GHOSTTY_BUNDLE_ID.to_string()]);
        assert_eq!(st.pastes, vec![false]);
    }

    // 2. Explicit new window (open_in_new_window = true): spawns Ghostty with `codex resume`.
    let driver_new_win = StubDriver::new(true);
    let new_win_res = execute_branch_session(
        &store,
        &roots,
        dir.path(),
        &driver_new_win,
        BranchRequest {
            harness: HarnessKind::Codex,
            source_session_id: src_id.into(),
            source_file_path: src_file.to_string_lossy().into_owned(),
            source_cwd: "/tmp/repo".into(),
            target_turn_id: "t-1".into(),
            target_turn_index: 1,
            target_anchor_id: "t-1".into(),
            label: "new-win-fork".into(),
            notes: "".into(),
            excluded_turn_ids: vec![],
            selected_turn_ids: vec![],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: true,
        },
        || {},
    )
    .unwrap();
    let new_win_id = new_win_res.new_session_id.expect("new window session id");
    {
        let st = driver_new_win.state.lock().unwrap();
        assert_eq!(st.ghostty_spawns.len(), 1);
        assert!(st.ghostty_spawns[0].1.contains(&new_win_id));
        assert!(st.pastes.is_empty());
    }

    // 3. Inline mode with missing Accessibility keeps NoteFork open and copies `/resume <id>`.
    let untrusted = StubDriver::new(false);
    let mut hid_untrusted = false;
    let untrusted_res = execute_branch_session(
        &store,
        &roots,
        dir.path(),
        &untrusted,
        BranchRequest {
            harness: HarnessKind::Codex,
            source_session_id: src_id.into(),
            source_file_path: src_file.to_string_lossy().into_owned(),
            source_cwd: "/tmp/repo".into(),
            target_turn_id: "t-1".into(),
            target_turn_index: 1,
            target_anchor_id: "t-1".into(),
            label: "untrusted-inline".into(),
            notes: "".into(),
            excluded_turn_ids: vec![],
            selected_turn_ids: vec![],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: false,
        },
        || hid_untrusted = true,
    )
    .unwrap();
    let untrusted_id = untrusted_res.new_session_id.unwrap();
    assert!(!hid_untrusted);
    assert!(untrusted_res.accessibility_missing);
    assert_eq!(
        untrusted.state.lock().unwrap().clipboard,
        vec![format!("/resume {untrusted_id}")]
    );

    // 4. Claude Code also defaults to pasting `/resume <new_id>` when open_in_new_window = false.
    let claude_dir = dir.path().join(".claude/projects/-tmp-repo");
    fs::create_dir_all(&claude_dir).unwrap();
    let claude_file = claude_dir.join("claude-orig.jsonl");
    fs::write(
        &claude_file,
        [
            json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": null,
                "sessionId": "claude-orig",
                "cwd": "/tmp/repo",
                "timestamp": "2026-12-23T01:00:00Z",
                "message": { "role": "user", "content": "Inspect PR" }
            }),
            json!({
                "type": "assistant",
                "uuid": "a1",
                "parentUuid": "u1",
                "sessionId": "claude-orig",
                "cwd": "/tmp/repo",
                "timestamp": "2026-12-23T01:00:02Z",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": "Looks good." }] }
            }),
        ]
        .iter()
        .map(|v| serde_json::to_string(v).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
            + "\n",
    )
    .unwrap();
    let claude_roots = WatchRoots {
        claude_projects: dir.path().join(".claude/projects"),
        ..WatchRoots::default()
    };
    let claude_driver = StubDriver::new(true);
    let claude_res = execute_branch_session(
        &store,
        &claude_roots,
        dir.path(),
        &claude_driver,
        BranchRequest {
            harness: HarnessKind::Claude,
            source_session_id: "claude-orig".into(),
            source_file_path: claude_file.to_string_lossy().into_owned(),
            source_cwd: "/tmp/repo".into(),
            target_turn_id: "u1".into(),
            target_turn_index: 1,
            target_anchor_id: "a1".into(),
            label: "claude-inline".into(),
            notes: "".into(),
            excluded_turn_ids: vec![],
            selected_turn_ids: vec![],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: false,
        },
        || {},
    )
    .unwrap();
    let claude_new_id = claude_res.new_session_id.expect("new claude session id");
    assert!(claude_res.message.contains("Claude Code"));
    {
        let st = claude_driver.state.lock().unwrap();
        assert!(st.ghostty_spawns.is_empty());
        assert_eq!(st.clipboard, vec![format!("/resume {claude_new_id}")]);
        assert_eq!(st.activated, vec![crate::macos::GHOSTTY_BUNDLE_ID.to_string()]);
        assert_eq!(st.pastes, vec![false]);
    }

    // 5. Summoned from iTerm2 -> inline `/resume` activates iTerm2 (not Ghostty).
    let iterm2 = FrontmostApp {
        bundle_id: crate::macos::ITERM2_BUNDLE_ID.to_string(),
        pid: 700,
        name: "iTerm2".to_string(),
    };
    let iterm_driver = StubDriver::new(true);
    let iterm_res = execute_branch_session_with_host(
        &store,
        &roots,
        dir.path(),
        &iterm_driver,
        BranchRequest {
            harness: HarnessKind::Codex,
            source_session_id: src_id.into(),
            source_file_path: src_file.to_string_lossy().into_owned(),
            source_cwd: "/tmp/repo".into(),
            target_turn_id: "t-1".into(),
            target_turn_index: 1,
            target_anchor_id: "t-1".into(),
            label: "iterm-inline".into(),
            notes: "".into(),
            excluded_turn_ids: vec![],
            selected_turn_ids: vec![],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: false,
        },
        Some(&iterm2),
        TerminalApp::Ghostty,
        || {},
    )
    .unwrap();
    let iterm_new_id = iterm_res.new_session_id.unwrap();
    {
        let st = iterm_driver.state.lock().unwrap();
        assert_eq!(st.activated, vec![crate::macos::ITERM2_BUNDLE_ID.to_string()]);
        assert_eq!(st.clipboard, vec![format!("/resume {iterm_new_id}")]);
        assert_eq!(st.pastes, vec![false]);
    }

    // 6. Summoned from Codex Desktop -> copies session ID and activates Codex Desktop
    // without pasting CLI `/resume`.
    let codex_desktop = FrontmostApp {
        bundle_id: crate::macos::CODEX_DESKTOP_BUNDLE_ID.to_string(),
        pid: 701,
        name: "Codex".to_string(),
    };
    let desktop_driver = StubDriver::new(true);
    let desktop_res = execute_branch_session_with_host(
        &store,
        &roots,
        dir.path(),
        &desktop_driver,
        BranchRequest {
            harness: HarnessKind::Codex,
            source_session_id: src_id.into(),
            source_file_path: src_file.to_string_lossy().into_owned(),
            source_cwd: "/tmp/repo".into(),
            target_turn_id: "t-1".into(),
            target_turn_index: 1,
            target_anchor_id: "t-1".into(),
            label: "desktop-fork".into(),
            notes: "".into(),
            excluded_turn_ids: vec![],
            selected_turn_ids: vec![],
            isolate_worktree: false,
            worktree_base: None,
            opening_prompt: None,
            is_latest_turn: true,
            open_in_new_window: false,
        },
        Some(&codex_desktop),
        TerminalApp::ITerm2,
        || {},
    )
    .unwrap();
    let desktop_new_id = desktop_res.new_session_id.unwrap();
    {
        let st = desktop_driver.state.lock().unwrap();
        assert_eq!(
            st.activated,
            vec![crate::macos::CODEX_DESKTOP_BUNDLE_ID.to_string()]
        );
        assert_eq!(st.clipboard, vec![desktop_new_id]);
        assert!(st.pastes.is_empty());
        assert!(st.ghostty_spawns.is_empty());
    }
}

#[test]
fn reads_local_markdown_and_code_files_and_validates_external_urls() {
    let dir = tempdir().unwrap();
    let md_path = dir.path().join("notes.md");
    fs::write(&md_path, "# Title\n\nBody line\n").unwrap();
    let rs_path = dir.path().join("main.rs");
    fs::write(&rs_path, "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
    let bin_path = dir.path().join("blob.bin");
    fs::write(&bin_path, b"\x00\x01\x02binary").unwrap();

    let md_uri = format!("file://{}#L1-L3", md_path.to_string_lossy());
    let md = read_local_file_sync(&md_uri, Some(&dir.path().to_string_lossy())).unwrap();
    assert!(md.is_markdown);
    assert_eq!(md.language, "markdown");
    assert_eq!(md.file_name, "notes.md");
    assert_eq!(md.line_count, 3);

    let rs = read_local_file_sync("main.rs", Some(&dir.path().to_string_lossy())).unwrap();
    assert!(!rs.is_markdown);
    assert_eq!(rs.language, "rust");
    assert_eq!(rs.line_count, 3);

    assert!(read_local_file_sync(&bin_path.to_string_lossy(), None).is_err());

    assert_eq!(
        validate_external_http_url("https://github.com/wenzhang1/notefork").unwrap(),
        "https://github.com/wenzhang1/notefork"
    );
    assert!(validate_external_http_url("javascript:alert(1)").is_err());
    assert!(validate_external_http_url("file:///etc/passwd").is_err());
}
