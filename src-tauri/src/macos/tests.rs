use std::process::Command;
use std::sync::Mutex;

use super::*;
use super::driver::parse_frontmost_output;
use super::terminal_detect::{enrich_terminal_hint, pick_active_terminal_hint};

#[derive(Default)]
struct MockState {
    frontmost: Option<FrontmostApp>,
    trusted: bool,
    clipboard_writes: Vec<String>,
    activated_apps: Vec<String>,
    focused_chat_apps: Vec<String>,
    paste_calls: Vec<bool>,
    cmd_n_calls: usize,
    running_cmdlines: Vec<String>,
    spawned_ghostty: Vec<(String, String)>,
    opened_accessibility_settings: usize,
    revealed_paths: Vec<String>,
}

struct MockDriver {
    state: Mutex<MockState>,
}

impl MockDriver {
    fn new(trusted: bool) -> Self {
        Self {
            state: Mutex::new(MockState {
                trusted,
                ..MockState::default()
            }),
        }
    }
}

impl PlatformDriver for MockDriver {
    fn frontmost_app(&self) -> Option<FrontmostApp> {
        self.state.lock().unwrap().frontmost.clone()
    }

    fn is_accessibility_trusted(&self) -> bool {
        self.state.lock().unwrap().trusted
    }

    fn set_clipboard(&self, text: &str) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .clipboard_writes
            .push(text.to_string());
        Ok(())
    }

    fn activate_app(&self, bundle_id: &str) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .activated_apps
            .push(bundle_id.to_string());
        Ok(())
    }

    fn focus_chat_input(&self, app: &FrontmostApp) -> bool {
        self.state
            .lock()
            .unwrap()
            .focused_chat_apps
            .push(app.bundle_id.clone());
        true
    }

    fn send_paste(&self, auto_enter: bool) -> Result<()> {
        self.state.lock().unwrap().paste_calls.push(auto_enter);
        Ok(())
    }

    fn send_cmd_n(&self) -> Result<()> {
        self.state.lock().unwrap().cmd_n_calls += 1;
        Ok(())
    }

    fn list_running_cmdlines(&self) -> Result<Vec<String>> {
        Ok(self.state.lock().unwrap().running_cmdlines.clone())
    }

    fn spawn_ghostty(&self, cwd: &str, command: &str) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .spawned_ghostty
            .push((cwd.to_string(), command.to_string()));
        Ok(())
    }

    fn open_accessibility_settings(&self) -> Result<()> {
        self.state.lock().unwrap().opened_accessibility_settings += 1;
        Ok(())
    }

    fn reveal_in_finder(&self, path: &str) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .revealed_paths
            .push(path.to_string());
        Ok(())
    }
}

fn ghostty_app() -> FrontmostApp {
    FrontmostApp {
        bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
        pid: 4242,
        name: "Ghostty".to_string(),
    }
}

#[test]
fn shell_quoting_handles_spaces_quotes_and_unicode() {
    let evil_id = "abc'def ghi; $(touch /tmp/pwn) 笔记";
    let claude_cmd = build_shell_resume_command(HarnessKind::Claude, evil_id).unwrap();
    assert_eq!(
        claude_cmd,
        "claude --resume 'abc'\\''def ghi; $(touch /tmp/pwn) 笔记'"
    );

    let codex_cmd = build_shell_resume_command(HarnessKind::Codex, "sess-123").unwrap();
    assert_eq!(codex_cmd, "codex resume 'sess-123'");

    assert!(build_shell_resume_command(HarnessKind::Antigravity, "conv-1").is_err());
    assert!(build_shell_resume_command(HarnessKind::Claude, "").is_err());
    assert!(build_shell_resume_command(HarnessKind::Claude, "bad\nid").is_err());

    let args = build_ghostty_args("/Users/a b/c'd/笔记", "claude --resume abc");
    assert_eq!(args[0], "-na");
    assert_eq!(args[1], "Ghostty.app");
    assert_eq!(args[2], "--args");
    assert_eq!(args[3], "--working-directory=/Users/a b/c'd/笔记");
    assert!(
        !args.iter().any(|a| a == "-e" || a == "/bin/zsh"),
        "must never pass bare `-e /bin/zsh` args that trigger macOS file-open prompts"
    );
    let initial_cmd = args[4]
        .strip_prefix("--initial-command=shell:")
        .expect("uses --initial-command=shell:");
    assert!(initial_cmd.starts_with("/bin/zsh -ic "));

    let syntax = Command::new("/bin/sh")
        .args(["-n", "-c", initial_cmd])
        .output()
        .expect("run sh -n");
    assert!(
        syntax.status.success(),
        "shell syntax failed: {}",
        String::from_utf8_lossy(&syntax.stderr)
    );
    let resume_syntax = Command::new("/bin/sh")
        .args(["-n", "-c", &claude_cmd])
        .output()
        .expect("run sh -n on resume cmd");
    assert!(
        resume_syntax.status.success(),
        "resume shell syntax failed: {}",
        String::from_utf8_lossy(&resume_syntax.stderr)
    );

    let bare_args = build_ghostty_args("/Users/a b/c'd/笔记", "");
    assert_eq!(
        bare_args,
        vec![
            "-na",
            "Ghostty.app",
            "--args",
            "--working-directory=/Users/a b/c'd/笔记"
        ]
    );
}

#[test]
fn dispatch_feedback_returns_accessibility_missing_and_copies_clipboard() {
    let driver = MockDriver::new(false);
    let res = dispatch_feedback(
        &driver,
        DispatchRequest {
            viewed_session_id: "s-1".to_string(),
            summoned_session_id: Some("s-1".to_string()),
            summoned_app: Some(ghostty_app()),
            formatted_text: "Review feedback: fix bug".to_string(),
            auto_enter: false,
            force_paste: false,
        },
    );

    assert_eq!(res.status, DispatchStatus::AccessibilityMissing);
    assert!(res.copied_to_clipboard);
    assert_eq!(res.target_app.as_deref(), Some("Ghostty"));
    assert!(res.batch_id.is_none());

    let state = driver.state.lock().unwrap();
    assert_eq!(state.clipboard_writes, vec!["Review feedback: fix bug"]);
    assert!(
        state.activated_apps.is_empty(),
        "overlay must stay visible (do not switch apps) when Accessibility is missing"
    );
    assert!(
        state.paste_calls.is_empty(),
        "send_paste must NOT be called when Accessibility is missing"
    );
}

#[test]
fn dispatch_feedback_guards_session_mismatch_unless_forced() {
    let driver = MockDriver::new(true);
    let blocked = dispatch_feedback(
        &driver,
        DispatchRequest {
            viewed_session_id: "s-browsed".to_string(),
            summoned_session_id: Some("s-summoned".to_string()),
            summoned_app: Some(ghostty_app()),
            formatted_text: "Wrong target?".to_string(),
            auto_enter: false,
            force_paste: false,
        },
    );
    assert_eq!(blocked.status, DispatchStatus::SessionMismatch);
    assert!(!blocked.copied_to_clipboard);
    {
        let state = driver.state.lock().unwrap();
        assert!(state.clipboard_writes.is_empty());
        assert!(state.activated_apps.is_empty());
        assert!(state.paste_calls.is_empty());
    }

    let forced = dispatch_feedback(
        &driver,
        DispatchRequest {
            viewed_session_id: "s-browsed".to_string(),
            summoned_session_id: Some("s-summoned".to_string()),
            summoned_app: Some(ghostty_app()),
            formatted_text: "Paste anyway".to_string(),
            auto_enter: false,
            force_paste: true,
        },
    );
    assert_eq!(forced.status, DispatchStatus::Sent);
    assert!(forced.copied_to_clipboard);
    let state = driver.state.lock().unwrap();
    assert_eq!(state.clipboard_writes, vec!["Paste anyway"]);
    assert_eq!(state.activated_apps, vec![GHOSTTY_BUNDLE_ID]);
    assert_eq!(state.paste_calls, vec![false]);
}

#[test]
fn dispatch_feedback_guards_unmatched_summoned_app_when_session_id_is_none() {
    let driver = MockDriver::new(true);
    let finder = FrontmostApp {
        bundle_id: "com.apple.finder".to_string(),
        pid: 99,
        name: "Finder".to_string(),
    };
    let blocked = dispatch_feedback(
        &driver,
        DispatchRequest {
            viewed_session_id: "s-viewed".to_string(),
            summoned_session_id: None,
            summoned_app: Some(finder),
            formatted_text: "Do not paste into Finder".to_string(),
            auto_enter: false,
            force_paste: false,
        },
    );
    assert_eq!(blocked.status, DispatchStatus::SessionMismatch);
    assert!(!blocked.copied_to_clipboard);
    assert!(driver.state.lock().unwrap().activated_apps.is_empty());
    assert!(driver.state.lock().unwrap().paste_calls.is_empty());

    let no_app = dispatch_feedback(
        &driver,
        DispatchRequest {
            viewed_session_id: "s-viewed".to_string(),
            summoned_session_id: None,
            summoned_app: None,
            formatted_text: "Copy only".to_string(),
            auto_enter: false,
            force_paste: false,
        },
    );
    assert_eq!(no_app.status, DispatchStatus::CopiedOnly);
    assert!(no_app.copied_to_clipboard);
}

#[test]
fn dispatch_feedback_respects_auto_enter_flag() {
    let driver_no_enter = MockDriver::new(true);
    let r1 = dispatch_feedback(
        &driver_no_enter,
        DispatchRequest {
            viewed_session_id: "s-1".to_string(),
            summoned_session_id: Some("s-1".to_string()),
            summoned_app: Some(ghostty_app()),
            formatted_text: "draft 1".to_string(),
            auto_enter: false,
            force_paste: false,
        },
    );
    assert_eq!(r1.status, DispatchStatus::Sent);
    assert_eq!(driver_no_enter.state.lock().unwrap().paste_calls, vec![false]);

    let driver_enter = MockDriver::new(true);
    let r2 = dispatch_feedback(
        &driver_enter,
        DispatchRequest {
            viewed_session_id: "s-1".to_string(),
            summoned_session_id: Some("s-1".to_string()),
            summoned_app: Some(ghostty_app()),
            formatted_text: "draft 2".to_string(),
            auto_enter: true,
            force_paste: false,
        },
    );
    assert_eq!(r2.status, DispatchStatus::Sent);
    assert_eq!(driver_enter.state.lock().unwrap().paste_calls, vec![true]);
}

#[test]
fn duplicate_writer_guard_detects_active_claude_and_codex_sessions() {
    let cmdlines = vec![
        "/opt/homebrew/bin/claude --resume claude-123 --model sonnet".to_string(),
        "node /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js --resume=claude-node".to_string(),
        "claude --resume 'claude-quoted'".to_string(),
        "/opt/homebrew/bin/codex resume codex-789".to_string(),
        "node /opt/codex/bin/codex.js --profile dev resume codex-node".to_string(),
        "/Users/u/.local/bin/agy --conversation=conv-123".to_string(),
        "grep claude --resume fake-grep".to_string(),
        "vim /Users/u/.claude/projects/p/claude-vim.jsonl".to_string(),
        "claude --resume claude-1234".to_string(),
        "codex resume codex-7890".to_string(),
    ];

    assert!(is_session_running(&cmdlines, HarnessKind::Claude, "claude-123"));
    assert!(is_session_running(&cmdlines, HarnessKind::Claude, "claude-node"));
    assert!(is_session_running(&cmdlines, HarnessKind::Claude, "claude-quoted"));
    assert!(is_session_running(&cmdlines, HarnessKind::Codex, "codex-789"));
    assert!(is_session_running(&cmdlines, HarnessKind::Codex, "codex-node"));
    assert!(is_session_running(&cmdlines, HarnessKind::Antigravity, "conv-123"));

    // Exact-token match must reject prefix collisions, wrong harnesses, and non-harness processes.
    assert!(!is_session_running(&cmdlines, HarnessKind::Claude, "claude-12"));
    assert!(!is_session_running(&cmdlines, HarnessKind::Codex, "codex-78"));
    assert!(!is_session_running(&cmdlines, HarnessKind::Codex, "claude-123"));
    assert!(!is_session_running(&cmdlines, HarnessKind::Claude, "codex-789"));
    assert!(!is_session_running(&cmdlines, HarnessKind::Claude, "fake-grep"));
    assert!(!is_session_running(&cmdlines, HarnessKind::Claude, "claude-vim"));
    assert!(!is_session_running(&cmdlines, HarnessKind::Antigravity, "claude-123"));
    assert!(!is_session_running(&cmdlines, HarnessKind::Antigravity, "conv-12"));
    assert!(!is_session_running(&cmdlines, HarnessKind::Claude, ""));
}

#[test]
fn parses_frontmost_app_output_safely() {
    let parsed = parse_frontmost_output("com.mitchellh.ghostty\t1234\tGhostty\n").unwrap();
    assert_eq!(parsed.bundle_id, "com.mitchellh.ghostty");
    assert_eq!(parsed.pid, 1234);
    assert_eq!(parsed.name, "Ghostty");
    assert!(parse_frontmost_output("").is_none());
    assert!(parse_frontmost_output("\tnot-a-pid\tApp").is_none());
}

#[test]
fn extracts_ghostty_codex_and_claude_hints_from_process_tree() {
    let rows = vec![
        (100, 1, "/Applications/Ghostty.app/Contents/MacOS/ghostty".to_string()),
        (101, 100, "-zsh".to_string()),
        (
            102,
            101,
            "codex resume 01a278eb-95d3-7ee2-af0a-805ac2ad95b1 --dangerously-bypass".to_string(),
        ),
        (
            200,
            1,
            "/Users/u/.codex/bin/codex app-server --remote-control".to_string(),
        ),
    ];
    let (pid, hint) = extract_terminal_hint_from_ps_rows(100, &rows).unwrap();
    assert_eq!(pid, 102);
    assert_eq!(hint.harness, Some(HarnessKind::Codex));
    assert_eq!(
        hint.session_id.as_deref(),
        Some("01a278eb-95d3-7ee2-af0a-805ac2ad95b1")
    );

    let claude_rows = vec![
        (300, 1, "/Applications/Ghostty.app/Contents/MacOS/ghostty".to_string()),
        (301, 300, "-zsh".to_string()),
        (302, 301, "/opt/homebrew/bin/claude --resume claude-abc-123".to_string()),
    ];
    let (cpid, chint) = extract_terminal_hint_from_ps_rows(300, &claude_rows).unwrap();
    assert_eq!(cpid, 302);
    assert_eq!(chint.harness, Some(HarnessKind::Claude));
    assert_eq!(chint.session_id.as_deref(), Some("claude-abc-123"));
}

#[test]
fn claude_session_registry_overrides_stale_cmdline_resume_uuid() {
    let dir = tempfile::tempdir().unwrap();
    let claude_projects_root = dir.path().join(".claude").join("projects");
    let sessions_dir = dir.path().join(".claude").join("sessions");
    std::fs::create_dir_all(&claude_projects_root).unwrap();
    std::fs::create_dir_all(&sessions_dir).unwrap();
    let codex_sessions_root = dir.path().join(".codex").join("sessions");

    let live_id = "0b33478a-fdfd-49ef-ace1-810fa2cdcb6d";
    let stale_id = "11111111-2222-7333-8444-555555555555";
    std::fs::write(
        sessions_dir.join("4242.json"),
        serde_json::json!({
            "pid": 4242,
            "sessionId": live_id,
            "cwd": "/Users/dev/notefork"
        })
        .to_string(),
    )
    .unwrap();

    // argv still names the originally resumed session; the live registry has the
    // session the TUI switched to via `/resume`.
    let mut hint = ActiveTerminalHint {
        harness: Some(HarnessKind::Claude),
        session_id: Some(stale_id.to_string()),
        cwd: None,
    };
    enrich_terminal_hint(
        &mut hint,
        4242,
        &codex_sessions_root,
        &claude_projects_root,
        std::path::Path::new(""),
    );
    assert_eq!(hint.session_id.as_deref(), Some(live_id));
    assert_eq!(hint.cwd.as_deref(), Some("/Users/dev/notefork"));

    // Registry entry belonging to another pid is ignored.
    std::fs::write(
        sessions_dir.join("4242.json"),
        serde_json::json!({ "pid": 9999, "sessionId": live_id }).to_string(),
    )
    .unwrap();
    let mut stale_hint = ActiveTerminalHint {
        harness: Some(HarnessKind::Claude),
        session_id: Some(stale_id.to_string()),
        cwd: None,
    };
    enrich_terminal_hint(
        &mut stale_hint,
        4242,
        &codex_sessions_root,
        &claude_projects_root,
        std::path::Path::new(""),
    );
    assert_eq!(stale_hint.session_id.as_deref(), Some(stale_id));

    // Missing registry (older Claude Code builds) keeps the argv-derived hint.
    std::fs::remove_file(sessions_dir.join("4242.json")).unwrap();
    let mut legacy_hint = ActiveTerminalHint {
        harness: Some(HarnessKind::Claude),
        session_id: Some(stale_id.to_string()),
        cwd: None,
    };
    enrich_terminal_hint(
        &mut legacy_hint,
        4242,
        &codex_sessions_root,
        &claude_projects_root,
        std::path::Path::new(""),
    );
    assert_eq!(legacy_hint.session_id.as_deref(), Some(stale_id));
}

#[test]
fn codex_newer_writer_activity_overrides_stale_cmdline_resume_uuid() {
    let dir = tempfile::tempdir().unwrap();
    let codex_home = dir.path().join(".codex");
    let codex_sessions_root = codex_home.join("sessions");
    let locks_dir = codex_home.join("thread-writer-locks");
    let snapshots_dir = codex_home.join("shell_snapshots");
    let claude_projects_root = dir.path().join(".claude").join("projects");
    std::fs::create_dir_all(&codex_sessions_root).unwrap();
    std::fs::create_dir_all(&locks_dir).unwrap();
    std::fs::create_dir_all(&snapshots_dir).unwrap();

    let old_id = "11111111-2222-7333-8444-555555555555";
    let new_id = "0b33478a-fdfd-49ef-ace1-810fa2cdcb6d";
    let now = std::time::SystemTime::now();
    let set_mtime = |path: &std::path::Path, mtime: std::time::SystemTime| {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap();
        file.set_modified(mtime).unwrap();
    };
    let old_lock = locks_dir.join(format!("{old_id}.lock"));
    let new_lock = locks_dir.join(format!("{new_id}.lock"));
    std::fs::write(&old_lock, b"").unwrap();
    std::fs::write(&new_lock, b"").unwrap();
    set_mtime(&old_lock, now - std::time::Duration::from_secs(30));
    set_mtime(&new_lock, now - std::time::Duration::from_secs(10));

    // cmdline `codex resume old_id`, but new_id has newer writer-lock activity.
    let mut hint = ActiveTerminalHint {
        harness: Some(HarnessKind::Codex),
        session_id: Some(old_id.to_string()),
        cwd: None,
    };
    enrich_terminal_hint(
        &mut hint,
        4242,
        &codex_sessions_root,
        &claude_projects_root,
        std::path::Path::new(""),
    );
    assert_eq!(hint.session_id.as_deref(), Some(new_id));

    // When old_id becomes the newest writer again, argv is kept.
    set_mtime(&old_lock, now);
    let mut hint2 = ActiveTerminalHint {
        harness: Some(HarnessKind::Codex),
        session_id: Some(old_id.to_string()),
        cwd: None,
    };
    enrich_terminal_hint(
        &mut hint2,
        4242,
        &codex_sessions_root,
        &claude_projects_root,
        std::path::Path::new(""),
    );
    assert_eq!(hint2.session_id.as_deref(), Some(old_id));

    // A shell snapshot written for new_id also counts as newer activity evidence.
    set_mtime(&old_lock, now - std::time::Duration::from_secs(60));
    set_mtime(&new_lock, now - std::time::Duration::from_secs(40));
    let snapshot = snapshots_dir.join(format!("{new_id}.1798121664149405000.sh"));
    std::fs::write(&snapshot, b"# snapshot").unwrap();
    set_mtime(&snapshot, now);
    let mut hint3 = ActiveTerminalHint {
        harness: Some(HarnessKind::Codex),
        session_id: Some(old_id.to_string()),
        cwd: None,
    };
    enrich_terminal_hint(
        &mut hint3,
        4242,
        &codex_sessions_root,
        &claude_projects_root,
        std::path::Path::new(""),
    );
    assert_eq!(hint3.session_id.as_deref(), Some(new_id));
}

#[test]
fn picks_most_recently_active_harness_when_ghostty_runs_codex_and_claude_together() {
    let dir = tempfile::tempdir().unwrap();
    let claude_home = dir.path().join(".claude");
    let claude_projects_root = claude_home.join("projects");
    let claude_project_dir = claude_projects_root.join("-workspace-notefork");
    let claude_sessions_dir = claude_home.join("sessions");
    let codex_home = dir.path().join(".codex");
    let codex_sessions_root = codex_home.join("sessions");
    let codex_day_dir = codex_sessions_root.join("2026/12/24");
    let locks_dir = codex_home.join("thread-writer-locks");
    for dir_path in [
        &claude_project_dir,
        &claude_sessions_dir,
        &codex_day_dir,
        &locks_dir,
    ] {
        std::fs::create_dir_all(dir_path).unwrap();
    }

    let rows = parse_ps_rows(
        "\
100 1 /Applications/Ghostty.app/Contents/MacOS/ghostty
101 100 -/bin/zsh
102 101 codex resume 01a278eb-95d3-7ee2-af0a-805ac2ad95b1 --dangerously-bypass
103 100 -/bin/zsh
104 103 claude
",
    );
    let codex_id = "01a278eb-95d3-7ee2-af0a-805ac2ad95b1";
    let claude_id = "0b33478a-fdfd-49ef-ace1-810fa2cdcb6d";
    let now = std::time::SystemTime::now();
    let set_mtime = |path: &std::path::Path, mtime: std::time::SystemTime| {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(mtime).unwrap();
    };
    let claude_ts = now - std::time::Duration::from_secs(10);
    let codex_ts = now - std::time::Duration::from_secs(60);
    let claude_ts_ms = claude_ts
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;

    let registry_path = claude_sessions_dir.join("104.json");
    std::fs::write(
        &registry_path,
        serde_json::json!({
            "pid": 104,
            "sessionId": claude_id,
            "cwd": "/workspace/notefork",
            "updatedAt": claude_ts_ms
        })
        .to_string(),
    )
    .unwrap();
    set_mtime(&registry_path, claude_ts);
    let transcript_path = claude_project_dir.join(format!("{claude_id}.jsonl"));
    std::fs::write(&transcript_path, b"{}\n").unwrap();
    set_mtime(&transcript_path, claude_ts);

    let lock_path = locks_dir.join(format!("{codex_id}.lock"));
    std::fs::write(&lock_path, b"").unwrap();
    set_mtime(&lock_path, codex_ts);
    let rollout_path = codex_day_dir.join(format!(
        "rollout-2026-12-15T00-57-17-{codex_id}.jsonl"
    ));
    std::fs::write(&rollout_path, b"{}\n").unwrap();
    set_mtime(&rollout_path, codex_ts);

    // Codex appears first in process-tree order, but Claude was active more recently.
    let candidates = extract_terminal_hint_candidates_from_ps_rows(100, &rows);
    assert_eq!(candidates.len(), 2);
    let (pid, hint) = pick_active_terminal_hint(
        candidates.clone(),
        &codex_sessions_root,
        &claude_projects_root,
        std::path::Path::new(""),
    )
    .unwrap();
    assert_eq!(pid, 104);
    assert_eq!(hint.harness, Some(HarnessKind::Claude));
    assert_eq!(hint.session_id.as_deref(), Some(claude_id));
    assert_eq!(hint.cwd.as_deref(), Some("/workspace/notefork"));

    // When Codex rolls out newer activity than Claude, Codex wins instead.
    let newer = now - std::time::Duration::from_secs(2);
    set_mtime(&rollout_path, newer);
    set_mtime(&transcript_path, codex_ts);
    set_mtime(&registry_path, codex_ts);
    let (pid, hint) = pick_active_terminal_hint(
        candidates,
        &codex_sessions_root,
        &claude_projects_root,
        std::path::Path::new(""),
    )
    .unwrap();
    assert_eq!(pid, 102);
    assert_eq!(hint.harness, Some(HarnessKind::Codex));
    assert_eq!(hint.session_id.as_deref(), Some(codex_id));
}

#[test]
fn detects_agy_cli_hints_and_resolves_last_conversation_mapping() {
    let dir = tempfile::tempdir().unwrap();
    let cli_home = dir.path().join(".gemini/antigravity-cli");
    let brain = cli_home.join("brain");
    let conv_id = "34305e88-c7e0-467d-89dc-352aa78dde49";
    let stale_id = "11111111-2222-7333-8444-555555555555";
    std::fs::create_dir_all(cli_home.join("cache")).unwrap();
    std::fs::create_dir_all(cli_home.join("presence")).unwrap();
    std::fs::create_dir_all(&brain).unwrap();
    std::fs::write(
        cli_home.join("cache").join("last_conversations.json"),
        serde_json::json!({
            "/workspace/notefork": conv_id,
            "/workspace/other/": stale_id
        })
        .to_string(),
    )
    .unwrap();

    let rows = parse_ps_rows(
        "\
100 1 /Applications/Ghostty.app/Contents/MacOS/ghostty
101 100 -/bin/zsh
102 101 agy --conversation=34305e88-c7e0-467d-89dc-352aa78dde49
103 100 -/bin/zsh
104 103 agy --conversation 11111111-2222-7333-8444-555555555555
",
    );
    let candidates = extract_terminal_hint_candidates_from_ps_rows(100, &rows);
    assert_eq!(candidates.len(), 2);
    assert_eq!(candidates[0].1.harness, Some(HarnessKind::Antigravity));
    assert_eq!(candidates[0].1.session_id.as_deref(), Some(conv_id));
    assert_eq!(candidates[1].1.session_id.as_deref(), Some(stale_id));

    let codex_root = dir.path().join(".codex/sessions");
    let claude_root = dir.path().join(".claude/projects");

    // last_conversations.json wins over a stale launch-time `--conversation` id.
    let mut hint = ActiveTerminalHint {
        harness: Some(HarnessKind::Antigravity),
        session_id: Some(stale_id.to_string()),
        cwd: Some("/workspace/notefork".to_string()),
    };
    enrich_terminal_hint(&mut hint, 4242, &codex_root, &claude_root, &brain);
    assert_eq!(hint.session_id.as_deref(), Some(conv_id));

    // Bare `agy` with no argv id resolves through last_conversations.json too.
    let mut bare = ActiveTerminalHint {
        harness: Some(HarnessKind::Antigravity),
        session_id: None,
        cwd: Some("/workspace/notefork".to_string()),
    };
    enrich_terminal_hint(&mut bare, 4242, &codex_root, &claude_root, &brain);
    assert_eq!(bare.session_id.as_deref(), Some(conv_id));

    // Unknown cwd keeps the argv-derived session id.
    let mut unknown = ActiveTerminalHint {
        harness: Some(HarnessKind::Antigravity),
        session_id: Some(stale_id.to_string()),
        cwd: Some("/workspace/unknown".to_string()),
    };
    enrich_terminal_hint(&mut unknown, 4242, &codex_root, &claude_root, &brain);
    assert_eq!(unknown.session_id.as_deref(), Some(stale_id));
}

#[test]
fn picks_agy_cli_when_its_activity_is_newest_among_ghostty_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let claude_home = dir.path().join(".claude");
    let claude_projects_root = claude_home.join("projects");
    let claude_project_dir = claude_projects_root.join("-workspace-notefork");
    let claude_sessions_dir = claude_home.join("sessions");
    let cli_home = dir.path().join(".gemini/antigravity-cli");
    let agy_brain = cli_home.join("brain");
    for path in [
        &claude_project_dir,
        &claude_sessions_dir,
        &cli_home.join("cache"),
        &cli_home.join("presence"),
        &agy_brain,
    ] {
        std::fs::create_dir_all(path).unwrap();
    }
    let codex_root = dir.path().join(".codex/sessions");

    let claude_id = "0b33478a-fdfd-49ef-ace1-810fa2cdcb6d";
    let agy_id = "34305e88-c7e0-467d-89dc-352aa78dde49";
    let now = std::time::SystemTime::now();
    let set_mtime = |path: &std::path::Path, mtime: std::time::SystemTime| {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(mtime).unwrap();
    };
    let ms = |t: std::time::SystemTime| {
        t.duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    };
    let old = now - std::time::Duration::from_secs(60);
    let agy_newer = now - std::time::Duration::from_secs(10);

    let registry_path = claude_sessions_dir.join("102.json");
    std::fs::write(
        &registry_path,
        serde_json::json!({
            "pid": 102,
            "sessionId": claude_id,
            "cwd": "/workspace/notefork",
            "updatedAt": ms(old)
        })
        .to_string(),
    )
    .unwrap();
    set_mtime(&registry_path, old);
    let transcript = claude_project_dir.join(format!("{claude_id}.jsonl"));
    std::fs::write(&transcript, b"{}\n").unwrap();
    set_mtime(&transcript, old);

    let last_convs = cli_home.join("cache").join("last_conversations.json");
    std::fs::write(
        &last_convs,
        serde_json::json!({ "/workspace/notefork": agy_id }).to_string(),
    )
    .unwrap();
    set_mtime(&last_convs, agy_newer);
    let presence = cli_home.join("presence").join(format!("{agy_id}.lock"));
    std::fs::write(&presence, b"").unwrap();
    set_mtime(&presence, agy_newer);

    let candidates = vec![
        (
            102,
            ActiveTerminalHint {
                harness: Some(HarnessKind::Claude),
                session_id: None,
                cwd: None,
            },
        ),
        (
            103,
            ActiveTerminalHint {
                harness: Some(HarnessKind::Antigravity),
                session_id: None,
                cwd: Some("/workspace/notefork".to_string()),
            },
        ),
    ];

    // agy CLI was active more recently than Claude.
    let (pid, hint) = pick_active_terminal_hint(
        candidates.clone(),
        &codex_root,
        &claude_projects_root,
        &agy_brain,
    )
    .unwrap();
    assert_eq!(pid, 103);
    assert_eq!(hint.harness, Some(HarnessKind::Antigravity));
    assert_eq!(hint.session_id.as_deref(), Some(agy_id));

    // When Claude becomes newer, Claude wins instead.
    let claude_newer = now - std::time::Duration::from_secs(2);
    std::fs::write(
        &registry_path,
        serde_json::json!({
            "pid": 102,
            "sessionId": claude_id,
            "cwd": "/workspace/notefork",
            "updatedAt": ms(claude_newer)
        })
        .to_string(),
    )
    .unwrap();
    set_mtime(&registry_path, claude_newer);
    set_mtime(&transcript, claude_newer);
    set_mtime(&last_convs, old);
    set_mtime(&presence, old);
    let (pid, hint) = pick_active_terminal_hint(
        candidates,
        &codex_root,
        &claude_projects_root,
        &agy_brain,
    )
    .unwrap();
    assert_eq!(pid, 102);
    assert_eq!(hint.harness, Some(HarnessKind::Claude));
    assert_eq!(hint.session_id.as_deref(), Some(claude_id));
}

#[test]
fn terminal_antigravity_cli_dispatches_to_summoned_terminal_without_false_mismatch() {
    let ghostty = FrontmostApp {
        bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
        pid: 501,
        name: "Ghostty".to_string(),
    };
    let (target, sid) = resolve_dispatch_target_with_terminal(
        Some(HarnessKind::Antigravity),
        Some(ghostty),
        None,
        "agy-cli-1",
        TerminalApp::ITerm2,
    );
    assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Ghostty"));
    assert_eq!(sid.as_deref(), Some("agy-cli-1"));
    assert!(!is_session_mismatch(
        "agy-cli-1",
        sid.as_deref(),
        target.as_ref(),
        false
    ));
}

#[test]
fn resolve_dispatch_target_routes_non_harness_summon_to_viewed_session_harness() {
    let chrome = FrontmostApp {
        bundle_id: "com.google.Chrome".to_string(),
        pid: 500,
        name: "Google Chrome".to_string(),
    };
    let ghostty = FrontmostApp {
        bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
        pid: 501,
        name: "Ghostty".to_string(),
    };
    let grok_build = FrontmostApp {
        bundle_id: CURSOR_BUNDLE_ID.to_string(),
        pid: 502,
        name: "Grok Build".to_string(),
    };

    // Summoned from Chrome while viewing Cursor -> routes directly to Cursor (never Chrome)
    let (target, sid) =
        resolve_dispatch_target(Some(HarnessKind::Cursor), Some(chrome.clone()), None, "cur-1");
    assert_eq!(target.as_ref().map(|a| a.bundle_id.as_str()), Some(CURSOR_BUNDLE_ID));
    assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Cursor"));
    assert_eq!(sid.as_deref(), Some("cur-1"));

    // Summoned from Chrome while viewing Antigravity -> routes to Antigravity
    let (target, sid) = resolve_dispatch_target(
        Some(HarnessKind::Antigravity),
        Some(chrome.clone()),
        None,
        "agy-1",
    );
    assert_eq!(
        target.as_ref().map(|a| a.bundle_id.as_str()),
        Some(ANTIGRAVITY_BUNDLE_ID)
    );
    assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Antigravity"));
    assert_eq!(sid.as_deref(), Some("agy-1"));

    // Summoned from Chrome while viewing Codex -> routes to Ghostty
    let (target, sid) =
        resolve_dispatch_target(Some(HarnessKind::Codex), Some(chrome), None, "codex-1");
    assert_eq!(
        target.as_ref().map(|a| a.bundle_id.as_str()),
        Some(GHOSTTY_BUNDLE_ID)
    );
    assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Ghostty"));
    assert_eq!(sid.as_deref(), Some("codex-1"));

    // Summoned from Ghostty (running s-other) while viewing Claude s-viewed -> preserves mismatch guard
    let (target, sid) = resolve_dispatch_target(
        Some(HarnessKind::Claude),
        Some(ghostty),
        Some("s-other".to_string()),
        "s-viewed",
    );
    assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Ghostty"));
    assert_eq!(sid.as_deref(), Some("s-other"));

    // Summoned from Grok Build (Cursor bundle ID) while viewing Cursor -> preserves "Grok Build" name
    let (target, sid) = resolve_dispatch_target(
        Some(HarnessKind::Cursor),
        Some(grok_build),
        Some("cur-1".to_string()),
        "cur-1",
    );
    assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Grok Build"));
    assert_eq!(sid.as_deref(), Some("cur-1"));

    // Summoned from Antigravity with non-exact match (summoned_session_id == None) ->
    // does NOT trigger bogus session mismatch guard when sending to viewed Antigravity chat
    let agy = FrontmostApp {
        bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
        pid: 503,
        name: "Antigravity".to_string(),
    };
    let (target, sid) =
        resolve_dispatch_target(Some(HarnessKind::Antigravity), Some(agy), None, "agy-copied");
    assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("Antigravity"));
    assert_eq!(sid.as_deref(), Some("agy-copied"));

    // Summoned from iTerm2 / Warp / VS Code while viewing Codex -> keeps that exact terminal
    let iterm2 = FrontmostApp {
        bundle_id: ITERM2_BUNDLE_ID.to_string(),
        pid: 504,
        name: "iTerm2".to_string(),
    };
    let (target, sid) = resolve_dispatch_target_with_terminal(
        Some(HarnessKind::Codex),
        Some(iterm2),
        Some("codex-1".to_string()),
        "codex-1",
        TerminalApp::Ghostty,
    );
    assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("iTerm2"));
    assert_eq!(sid.as_deref(), Some("codex-1"));

    // Summoned from Codex Desktop with non-exact match -> keeps Codex Desktop without false mismatch
    let codex_desktop = FrontmostApp {
        bundle_id: CODEX_DESKTOP_BUNDLE_ID.to_string(),
        pid: 505,
        name: "Codex".to_string(),
    };
    let (target, sid) = resolve_dispatch_target_with_terminal(
        Some(HarnessKind::Codex),
        Some(codex_desktop.clone()),
        None,
        "codex-2",
        TerminalApp::Ghostty,
    );
    assert_eq!(target.as_ref().map(|a| a.bundle_id.as_str()), Some(CODEX_DESKTOP_BUNDLE_ID));
    assert_eq!(sid.as_deref(), Some("codex-2"));

    // Codex Desktop does NOT match Claude session -> falls back to configured default terminal
    let (target, _) = resolve_dispatch_target_with_terminal(
        Some(HarnessKind::Claude),
        Some(codex_desktop),
        None,
        "claude-1",
        TerminalApp::ITerm2,
    );
    assert_eq!(target.as_ref().map(|a| a.name.as_str()), Some("iTerm2"));
    assert_eq!(target.as_ref().map(|a| a.bundle_id.as_str()), Some(ITERM2_BUNDLE_ID));
}

#[test]
fn parse_ps_rows_preserves_multi_space_padding_and_full_command_args() {
    let raw_ps = "\
 4863     1 /System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal
93670     1 /Applications/Ghostty.app/Contents/MacOS/ghostty
93672 93670 /usr/bin/login -flp wenzhang /bin/bash --noprofile --norc -c exec -l /bin/zsh
93674 93672 -/bin/zsh
14468 93674 codex resume 01a278eb-95d3-7ee2-af0a-805ac2ad95b1 --dangerously-bypass-approvals-and-sandbox
24344     1 /Users/wenzhang/.codex/bin/codex app-server daemon pid-update-loop
";
    let rows = parse_ps_rows(raw_ps);
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0].0, 4863);
    assert_eq!(rows[0].1, 1);
    assert!(rows[0].2.ends_with("Terminal"));

    let (pid, hint) =
        extract_terminal_hint_from_ps_rows(93670, &rows).expect("detects codex under Ghostty");
    assert_eq!(pid, 14468);
    assert_eq!(hint.harness, Some(HarnessKind::Codex));
    assert_eq!(
        hint.session_id.as_deref(),
        Some("01a278eb-95d3-7ee2-af0a-805ac2ad95b1")
    );

    // Terminal.app (4863) has no running CLI children -> returns None (not Ghostty's codex)
    assert!(extract_terminal_hint_from_ps_rows(4863, &rows).is_none());
}

#[test]
fn scores_chat_composer_above_sidebar_search_and_code_editor_and_focuses_gui_hosts() {
    let sidebar_search = ChatInputCandidate {
        role: "AXTextField".to_string(),
        subrole: "AXSearchField".to_string(),
        label: "Search conversations".to_string(),
        enabled: true,
        x: 20.0,
        y: 80.0,
        width: 210.0,
        height: 28.0,
        win_x: 0.0,
        win_y: 0.0,
        win_w: 1440.0,
        win_h: 900.0,
    };
    let code_editor = ChatInputCandidate {
        role: "AXTextArea".to_string(),
        subrole: String::new(),
        label: "Editor content".to_string(),
        enabled: true,
        x: 280.0,
        y: 120.0,
        width: 650.0,
        height: 600.0,
        win_x: 0.0,
        win_y: 0.0,
        win_w: 1440.0,
        win_h: 900.0,
    };
    let chat_composer = ChatInputCandidate {
        role: "AXTextArea".to_string(),
        subrole: String::new(),
        label: "Ask anything...".to_string(),
        enabled: true,
        x: 960.0,
        y: 760.0,
        width: 440.0,
        height: 84.0,
        win_x: 0.0,
        win_y: 0.0,
        win_w: 1440.0,
        win_h: 900.0,
    };

    assert!(score_chat_input_candidate(&sidebar_search).is_none());
    assert!(score_chat_input_candidate(&code_editor).is_none());
    let integrated_terminal = ChatInputCandidate {
        role: "AXTextArea".to_string(),
        subrole: String::new(),
        label: "Terminal 1, zsh".to_string(),
        enabled: true,
        x: 280.0,
        y: 660.0,
        width: 650.0,
        height: 200.0,
        win_x: 0.0,
        win_y: 0.0,
        win_w: 1440.0,
        win_h: 900.0,
    };
    assert!(score_chat_input_candidate(&integrated_terminal).is_none());
    let composer_score =
        score_chat_input_candidate(&chat_composer).expect("composer should score positively");
    assert!(composer_score >= 200);

    let (cx, cy) = compute_composer_click_point(449.0, 632.0, 758.0, 40.0, 0.0, 25.0, 1280.0, 708.0)
        .expect("valid composer click point");
    assert!((449.0..449.0 + 758.0).contains(&cx));
    assert!((632.0..632.0 + 40.0).contains(&cy));
    assert!(compute_composer_click_point(2000.0, 632.0, 758.0, 40.0, 0.0, 25.0, 1280.0, 708.0).is_none());

    assert!(!is_chat_composer_focused_meta("AXButton", "", "Sidebar", true));
    assert!(!is_chat_composer_focused_meta("AXTextArea", "", "Editor content", true));
    assert!(!is_chat_composer_focused_meta("AXTextArea", "", "Terminal 1, zsh", true));
    assert!(is_chat_composer_focused_meta("AXTextArea", "", "Message input", true));

    // dispatch_feedback calls focus_chat_input for Antigravity & Cursor, but not Ghostty
    let driver = MockDriver::new(true);
    let agy_res = dispatch_feedback(
        &driver,
        DispatchRequest {
            viewed_session_id: "agy-1".to_string(),
            summoned_session_id: Some("agy-1".to_string()),
            summoned_app: Some(FrontmostApp {
                bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
                pid: 777,
                name: "Antigravity".to_string(),
            }),
            formatted_text: "hello".to_string(),
            auto_enter: false,
            force_paste: false,
        },
    );
    assert_eq!(agy_res.status, DispatchStatus::Sent);

    let ghostty_res = dispatch_feedback(
        &driver,
        DispatchRequest {
            viewed_session_id: "codex-1".to_string(),
            summoned_session_id: Some("codex-1".to_string()),
            summoned_app: Some(FrontmostApp {
                bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                pid: 888,
                name: "Ghostty".to_string(),
            }),
            formatted_text: "hello".to_string(),
            auto_enter: false,
            force_paste: false,
        },
    );
    assert_eq!(ghostty_res.status, DispatchStatus::Sent);

    let state = driver.state.lock().unwrap();
    assert_eq!(state.focused_chat_apps, vec![ANTIGRAVITY_BUNDLE_ID.to_string()]);
}

