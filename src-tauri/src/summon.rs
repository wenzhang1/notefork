use crate::macos::{ActiveTerminalHint, WindowFocusHint, NOTEFORK_BUNDLE_ID};
use crate::models::{FrontmostApp, HarnessKind, SessionSummary};
use crate::state::OverlayState;

#[derive(Debug, Clone)]
pub(crate) struct SummonMatch {
    session: SessionSummary,
    is_exact: bool,
}

fn normalize_title_for_match(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        let mapped = match ch {
            '（' => '(',
            '）' => ')',
            '：' => ':',
            '—' | '–' => '-',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        if mapped == ' ' {
            if !prev_space && !out.ends_with('(') {
                out.push(' ');
                prev_space = true;
            }
        } else {
            // Normalize spacing around parens so `Discussion（copied）` and `Discussion (copied)` match equally.
            if (mapped == '(' || mapped == ')') && out.ends_with(' ') {
                out.pop();
            }
            for lc in mapped.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn score_texts_against_sessions(
    summaries: &[SessionSummary],
    harness: HarnessKind,
    texts: &[String],
    require_unique: bool,
) -> Option<SessionSummary> {
    if texts.is_empty() {
        return None;
    }

    let mut matched_ids: Vec<((u8, usize), &SessionSummary)> = Vec::new();
    for summary in summaries.iter().filter(|s| s.harness == harness) {
        let norm_title = normalize_title_for_match(&summary.title);
        let title_chars = norm_title.chars().count();
        if title_chars < 4 {
            continue;
        }
        let mut best_tier = 0u8;
        for text in texts {
            let tier = if *text == norm_title {
                3
            } else if text.contains(&norm_title) {
                2
            } else if let Some(prefix) = text
                .strip_suffix('…')
                .or_else(|| text.strip_suffix("..."))
                .map(str::trim)
            {
                if prefix.chars().count() >= 10 && norm_title.starts_with(prefix) {
                    1
                } else {
                    0
                }
            } else {
                0
            };
            if tier > best_tier {
                best_tier = tier;
            }
        }
        if best_tier > 0 {
            matched_ids.push(((best_tier, title_chars), summary));
        }
    }

    if matched_ids.is_empty() {
        return None;
    }
    if require_unique && matched_ids.len() > 1 {
        return None;
    }
    matched_ids
        .into_iter()
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, s)| s.clone())
}

fn match_session_by_window_hint(
    summaries: &[SessionSummary],
    harness: HarnessKind,
    hint: &WindowFocusHint,
) -> Option<SessionSummary> {
    // 1. Focused window title (highest confidence; skip generic app names).
    if let Some(ref wt) = hint.window_title {
        let norm = normalize_title_for_match(wt);
        if norm.chars().count() >= 4
            && !matches!(
                norm.as_str(),
                "antigravity"
                    | "cursor"
                    | "grok build"
                    | "codex"
                    | "openai codex"
                    | "claude"
                    | "claude desktop"
            )
        {
            if let Some(hit) = score_texts_against_sessions(summaries, harness, &[norm], false) {
                return Some(hit);
            }
        }
    }

    // 2. High-signal active-pane / selected-item texts (excludes unselected sidebar list items).
    let primary_norm: Vec<String> = hint
        .primary_texts
        .iter()
        .map(|t| normalize_title_for_match(t))
        .filter(|t| t.chars().count() >= 4)
        .collect();
    if let Some(hit) = score_texts_against_sessions(summaries, harness, &primary_norm, false) {
        return Some(hit);
    }

    // 3. Fallback to general visible texts ONLY when a single unique session matches
    //    (prevents unselected sidebar lists containing multiple chats from hijacking the match).
    let visible_norm: Vec<String> = hint
        .visible_texts
        .iter()
        .map(|t| normalize_title_for_match(t))
        .filter(|t| t.chars().count() >= 4)
        .collect();
    score_texts_against_sessions(summaries, harness, &visible_norm, true)
}

pub(crate) fn match_summoned_session(
    effective_app: Option<&FrontmostApp>,
    summaries: &[SessionSummary],
    terminal_hint: Option<&ActiveTerminalHint>,
    window_hint: Option<&WindowFocusHint>,
    cursor_active_id: Option<&str>,
) -> Option<SummonMatch> {
    let app = effective_app?;
    if summaries.is_empty() {
        return None;
    }

    let bid = app.bundle_id.to_ascii_lowercase();
    let name = app.name.to_ascii_lowercase();
    if bid.contains("antigravity") || name.contains("antigravity") {
        if let Some(wh) = window_hint {
            if let Some(exact) = match_session_by_window_hint(summaries, HarnessKind::Antigravity, wh)
            {
                return Some(SummonMatch {
                    session: exact,
                    is_exact: true,
                });
            }
        }
        return summaries
            .iter()
            .find(|s| s.harness == HarnessKind::Antigravity)
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }
    if bid == crate::macos::CURSOR_BUNDLE_ID
        || bid.contains("cursor")
        || name.contains("cursor")
        || name.contains("grok build")
    {
        if let Some(cid) = cursor_active_id {
            if let Some(exact) = summaries
                .iter()
                .find(|s| s.harness == HarnessKind::Cursor && s.id == cid)
            {
                return Some(SummonMatch {
                    session: exact.clone(),
                    is_exact: true,
                });
            }
        }
        if let Some(wh) = window_hint {
            if let Some(exact) = match_session_by_window_hint(summaries, HarnessKind::Cursor, wh) {
                return Some(SummonMatch {
                    session: exact,
                    is_exact: true,
                });
            }
        }
        return summaries
            .iter()
            .find(|s| s.harness == HarnessKind::Cursor)
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }
    if crate::macos::is_codex_desktop_app(app) {
        if let Some(wh) = window_hint {
            if let Some(exact) = match_session_by_window_hint(summaries, HarnessKind::Codex, wh) {
                return Some(SummonMatch {
                    session: exact,
                    is_exact: true,
                });
            }
        }
        return summaries
            .iter()
            .find(|s| s.harness == HarnessKind::Codex)
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }
    if crate::macos::is_claude_desktop_app(app) {
        if let Some(wh) = window_hint {
            if let Some(exact) = match_session_by_window_hint(summaries, HarnessKind::Claude, wh) {
                return Some(SummonMatch {
                    session: exact,
                    is_exact: true,
                });
            }
        }
        return summaries
            .iter()
            .find(|s| s.harness == HarnessKind::Claude)
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }
    if crate::macos::is_terminal_app(app) {
        if let Some(hint) = terminal_hint {
            // 1. Exact session UUID from `codex resume <uuid>`, `claude --resume <id>`, or writer lock
            if let Some(sid) = hint.session_id.as_deref() {
                if let Some(exact) = summaries
                    .iter()
                    .find(|s| s.id == sid && hint.harness.is_none_or(|h| s.harness == h))
                {
                    return Some(SummonMatch {
                        session: exact.clone(),
                        is_exact: true,
                    });
                }
            }
            // 2. Exact harness + cwd match
            if let (Some(h), Some(cwd)) = (hint.harness, hint.cwd.as_deref()) {
                if let Some(by_cwd) = summaries
                    .iter()
                    .find(|s| s.harness == h && s.cwd == cwd)
                {
                    return Some(SummonMatch {
                        session: by_cwd.clone(),
                        is_exact: true,
                    });
                }
            }
            // 3. Newest session for the detected harness (Codex vs Claude)
            if let Some(h) = hint.harness {
                if let Some(by_harness) = summaries.iter().find(|s| s.harness == h) {
                    return Some(SummonMatch {
                        session: by_harness.clone(),
                        is_exact: true,
                    });
                }
            }
        }
        if let Some(wh) = window_hint {
            if let Some(ref wt) = wh.window_title {
                let wt_lc = wt.to_ascii_lowercase();
                if let Some(by_title) = summaries.iter().find(|s| {
                    matches!(s.harness, HarnessKind::Claude | HarnessKind::Codex)
                        && !s.cwd.is_empty()
                        && std::path::Path::new(&s.cwd)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_ascii_lowercase())
                            .is_some_and(|base| base.len() >= 3 && wt_lc.contains(&base))
                }) {
                    return Some(SummonMatch {
                        session: by_title.clone(),
                        is_exact: true,
                    });
                }
            }
        }
        return summaries
            .iter()
            .find(|s| matches!(s.harness, HarnessKind::Claude | HarnessKind::Codex))
            .cloned()
            .map(|session| SummonMatch {
                session,
                is_exact: false,
            });
    }

    None
}

#[allow(dead_code)]
fn match_summoned_session_id(
    effective_app: Option<&FrontmostApp>,
    summaries: &[SessionSummary],
) -> Option<String> {
    match_summoned_session(effective_app, summaries, None, None, None).map(|m| m.session.id)
}

pub(crate) fn resolve_summon_state(
    overlay: &mut OverlayState,
    frontmost: Option<FrontmostApp>,
    cached_summaries: &[SessionSummary],
    terminal_hint: Option<&ActiveTerminalHint>,
    window_hint: Option<&WindowFocusHint>,
    cursor_active_id: Option<&str>,
) -> (Option<FrontmostApp>, Option<String>, Option<SessionSummary>, bool) {
    if let Some(app_info) = frontmost.filter(|a| a.bundle_id != NOTEFORK_BUNDLE_ID) {
        overlay.summoned_app = Some(app_info);
    }
    let matched = match_summoned_session(
        overlay.summoned_app.as_ref(),
        cached_summaries,
        terminal_hint,
        window_hint,
        cursor_active_id,
    );
    let is_exact = matched.as_ref().is_some_and(|m| m.is_exact);
    overlay.session_match_exact = is_exact;
    overlay.summoned_session_id = matched
        .as_ref()
        .filter(|m| m.is_exact)
        .map(|m| m.session.id.clone());
    overlay.summoned_session = matched.map(|m| m.session);
    (
        overlay.summoned_app.clone(),
        overlay.summoned_session_id.clone(),
        overlay.summoned_session.clone(),
        overlay.session_match_exact,
    )
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::macos::{ANTIGRAVITY_BUNDLE_ID, GHOSTTY_BUNDLE_ID};

    fn summary(id: &str, harness: HarnessKind, updated_at: &str) -> SessionSummary {
        SessionSummary {
            id: id.to_string(),
            harness,
            title: id.to_string(),
            cwd: "/tmp".to_string(),
            file_path: format!("/tmp/{id}.jsonl"),
            updated_at: updated_at.to_string(),
            turn_count: 1,
            last_context_tokens: None,
            last_cache_read_tokens: None,
            branch_parent_id: None,
            branch_label: None,
            worktree_path: None,
        }
    }

    #[test]
    fn resolve_summon_state_preserves_app_and_matches_its_harness() {
        let mut agy_orig = summary("agy-orig", HarnessKind::Antigravity, "2026-12-22T03:00:00Z");
        agy_orig.title = "AI Coding Tools Feature Discussion".to_string();
        let mut agy_copy = summary("agy-copy", HarnessKind::Antigravity, "2026-12-22T01:00:00Z");
        agy_copy.title = "AI Coding Tools Feature Discussion（copied）".to_string();

        let cached = vec![
            summary("ghostty-codex", HarnessKind::Codex, "2026-12-22T02:00:00Z"),
            agy_orig,
            agy_copy,
        ];

        let mut overlay = OverlayState {
            summoned_app: Some(FrontmostApp {
                bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
                pid: 100,
                name: "Antigravity".to_string(),
            }),
            summoned_session_id: None,
            summoned_session: None,
            session_match_exact: false,
            current_hotkey: Some("Option+Space".to_string()),
            ..OverlayState::default()
        };

        // Without window hint: mtime fallback does NOT falsely lock summoned_session_id
        let (app_out, sid_out, sess_out, exact_out) = resolve_summon_state(
            &mut overlay,
            Some(FrontmostApp {
                bundle_id: NOTEFORK_BUNDLE_ID.to_string(),
                pid: 200,
                name: "NoteFork".to_string(),
            }),
            &cached,
            None,
            None,
            None,
        );
        assert_eq!(app_out.as_ref().map(|a| a.bundle_id.as_str()), Some(ANTIGRAVITY_BUNDLE_ID));
        assert_eq!(sid_out, None);
        assert!(!exact_out);
        assert_eq!(sess_out.as_ref().map(|s| s.id.as_str()), Some("agy-orig"));

        // With window hint showing the copied chat title: longest match wins ("(copied)" beats base title!)
        let copy_hint = WindowFocusHint {
            window_title: Some("AI Coding Tools Feature Discussion (copied) - Antigravity".to_string()),
            primary_texts: vec![],
            visible_texts: vec![],
        };
        let (_app_c, sid_c, sess_c, exact_c) = resolve_summon_state(
            &mut overlay,
            None,
            &cached,
            None,
            Some(&copy_hint),
            None,
        );
        assert!(exact_c);
        assert_eq!(sid_c.as_deref(), Some("agy-copy"));
        assert_eq!(sess_c.as_ref().map(|s| s.id.as_str()), Some("agy-copy"));

        // When main pane header shows original title while unselected sidebar lists BOTH original and copied,
        // primary_texts wins cleanly and does NOT let unselected sidebar "(copied)" hijack the match!
        let orig_active_hint = WindowFocusHint {
            window_title: Some("Antigravity".to_string()),
            primary_texts: vec!["AI Coding Tools Feature Discussion".to_string()],
            visible_texts: vec![
                "AI Coding Tools Feature Discussion".to_string(),
                "AI Coding Tools Feature Discussion (copied)".to_string(),
            ],
        };
        let (_app_o, sid_o, sess_o, exact_o) = resolve_summon_state(
            &mut overlay,
            None,
            &cached,
            None,
            Some(&orig_active_hint),
            None,
        );
        assert!(exact_o);
        assert_eq!(sid_o.as_deref(), Some("agy-orig"));
        assert_eq!(sess_o.as_ref().map(|s| s.id.as_str()), Some("agy-orig"));

        // Switching frontmost to Ghostty updates both app and matched session.
        let (app_out2, sid_out2, sess_out2, exact_out2) = resolve_summon_state(
            &mut overlay,
            Some(FrontmostApp {
                bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
                pid: 300,
                name: "Ghostty".to_string(),
            }),
            &cached,
            Some(&ActiveTerminalHint {
                harness: Some(HarnessKind::Codex),
                session_id: Some("ghostty-codex".to_string()),
                cwd: None,
            }),
            None,
            None,
        );
        assert_eq!(app_out2.as_ref().map(|a| a.bundle_id.as_str()), Some(GHOSTTY_BUNDLE_ID));
        assert!(exact_out2);
        assert_eq!(sid_out2.as_deref(), Some("ghostty-codex"));
        assert_eq!(sess_out2.as_ref().map(|s| s.id.as_str()), Some("ghostty-codex"));
    }

    #[test]
    fn match_summoned_session_prefers_exact_ghostty_codex_resume_uuid_and_harness_hint() {
        let mut s_claude = summary("claude-newest", HarnessKind::Claude, "2026-12-22T05:00:00Z");
        s_claude.cwd = "/workspace/app".to_string();
        let mut s_codex_a = summary(
            "01a278eb-95d3-7ee2-af0a-805ac2ad95b1",
            HarnessKind::Codex,
            "2026-12-22T03:00:00Z",
        );
        s_codex_a.cwd = "/workspace/sports".to_string();
        let mut s_codex_b = summary(
            "01a29999-95d3-7ee2-af0a-805ac2ad95b1",
            HarnessKind::Codex,
            "2026-12-22T04:00:00Z",
        );
        s_codex_b.cwd = "/workspace/other".to_string();

        let list = vec![s_claude, s_codex_b, s_codex_a];
        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 99,
            name: "Ghostty".to_string(),
        };

        // Even though Claude is newer, exact Codex UUID hint picks the exact Codex session!
        let exact_hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Codex),
            session_id: Some("01a278eb-95d3-7ee2-af0a-805ac2ad95b1".to_string()),
            cwd: None,
        };
        let matched =
            match_summoned_session(Some(&ghostty), &list, Some(&exact_hint), None, None).unwrap();
        assert!(matched.is_exact);
        assert_eq!(matched.session.id, "01a278eb-95d3-7ee2-af0a-805ac2ad95b1");

        // Without UUID, Codex + cwd hint picks the matching Codex session by cwd!
        let cwd_hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Codex),
            session_id: None,
            cwd: Some("/workspace/sports".to_string()),
        };
        let matched_cwd =
            match_summoned_session(Some(&ghostty), &list, Some(&cwd_hint), None, None).unwrap();
        assert!(matched_cwd.is_exact);
        assert_eq!(matched_cwd.session.id, "01a278eb-95d3-7ee2-af0a-805ac2ad95b1");

        // Cursor active composer ID picks older open chat instead of newest Cursor chat!
        let cursor_list = vec![
            summary("cur-newest", HarnessKind::Cursor, "2026-12-22T06:00:00Z"),
            summary("cur-active", HarnessKind::Cursor, "2026-12-22T04:00:00Z"),
        ];
        let cursor_app = FrontmostApp {
            bundle_id: crate::macos::CURSOR_BUNDLE_ID.to_string(),
            pid: 101,
            name: "Grok Build".to_string(),
        };
        let matched_cur = match_summoned_session(
            Some(&cursor_app),
            &cursor_list,
            None,
            None,
            Some("cur-active"),
        )
        .unwrap();
        assert!(matched_cur.is_exact);
        assert_eq!(matched_cur.session.id, "cur-active");
    }

    #[test]
    fn match_summoned_session_uses_exact_claude_session_id_over_newer_same_cwd_session() {
        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 99,
            name: "Ghostty".to_string(),
        };
        // Newer session2 sorts first; session1 is the conversation the user switched back to.
        let mut session2 = summary("session2", HarnessKind::Claude, "2026-12-24T06:00:00Z");
        session2.cwd = "/workspace/notefork".to_string();
        let mut session1 = summary("session1", HarnessKind::Claude, "2026-12-24T05:00:00Z");
        session1.cwd = "/workspace/notefork".to_string();
        let list = vec![session2, session1];

        let hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Claude),
            session_id: Some("session1".to_string()),
            cwd: Some("/workspace/notefork".to_string()),
        };
        let matched =
            match_summoned_session(Some(&ghostty), &list, Some(&hint), None, None).unwrap();
        assert!(matched.is_exact);
        assert_eq!(matched.session.id, "session1");
    }

    #[test]
    fn match_summoned_session_exact_antigravity_hint_selects_cli_session_in_ghostty() {
        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 99,
            name: "Ghostty".to_string(),
        };
        let mut app_session =
            summary("app-session", HarnessKind::Antigravity, "2026-12-24T06:00:00Z");
        app_session.cwd = "/workspace/notefork".to_string();
        let mut cli_session =
            summary("cli-session", HarnessKind::Antigravity, "2026-12-24T05:00:00Z");
        cli_session.cwd = "/workspace/notefork".to_string();
        let list = vec![app_session, cli_session];

        let hint = ActiveTerminalHint {
            harness: Some(HarnessKind::Antigravity),
            session_id: Some("cli-session".to_string()),
            cwd: Some("/workspace/notefork".to_string()),
        };
        let matched =
            match_summoned_session(Some(&ghostty), &list, Some(&hint), None, None).unwrap();
        assert!(matched.is_exact);
        assert_eq!(matched.session.id, "cli-session");
    }

    #[test]
    fn match_summoned_session_id_returns_none_on_cross_harness_or_unrecognized_host() {
        let only_claude = vec![summary("c-1", HarnessKind::Claude, "2026-12-22T02:00:00Z")];
        let only_agy = vec![summary("a-1", HarnessKind::Antigravity, "2026-12-22T02:00:00Z")];
        let both = vec![
            summary("c-1", HarnessKind::Claude, "2026-12-22T02:00:00Z"),
            summary("a-1", HarnessKind::Antigravity, "2026-12-22T01:00:00Z"),
        ];

        let ghostty = FrontmostApp {
            bundle_id: GHOSTTY_BUNDLE_ID.to_string(),
            pid: 1,
            name: "Ghostty".to_string(),
        };
        let agy = FrontmostApp {
            bundle_id: ANTIGRAVITY_BUNDLE_ID.to_string(),
            pid: 2,
            name: "Antigravity".to_string(),
        };
        let finder = FrontmostApp {
            bundle_id: "com.apple.finder".to_string(),
            pid: 3,
            name: "Finder".to_string(),
        };
        let chrome = FrontmostApp {
            bundle_id: "com.google.Chrome".to_string(),
            pid: 4,
            name: "Google Chrome".to_string(),
        };
        let vscode = FrontmostApp {
            bundle_id: "com.microsoft.VSCode".to_string(),
            pid: 5,
            name: "Visual Studio Code".to_string(),
        };
        let iterm2 = FrontmostApp {
            bundle_id: crate::macos::ITERM2_BUNDLE_ID.to_string(),
            pid: 7,
            name: "iTerm2".to_string(),
        };

        assert_eq!(match_summoned_session_id(Some(&ghostty), &only_agy), None);
        assert_eq!(match_summoned_session_id(Some(&agy), &only_claude), None);
        assert_eq!(match_summoned_session_id(Some(&finder), &both), None);
        assert_eq!(match_summoned_session_id(Some(&chrome), &both), None);
        assert_eq!(
            match_summoned_session_id(Some(&vscode), &both).as_deref(),
            Some("c-1")
        );
        assert_eq!(
            match_summoned_session_id(Some(&iterm2), &both).as_deref(),
            Some("c-1")
        );
        assert_eq!(match_summoned_session_id(None, &both), None);

        // Codex Desktop & Claude Desktop match their own harness by window title
        let mut codex_a = summary("cx-a", HarnessKind::Codex, "2026-12-22T02:00:00Z");
        codex_a.title = "Refactor payment service".to_string();
        let mut codex_b = summary("cx-b", HarnessKind::Codex, "2026-12-22T01:00:00Z");
        codex_b.title = "Fix auth token refresh".to_string();
        let mut claude_a = summary("cl-a", HarnessKind::Claude, "2026-12-22T02:00:00Z");
        claude_a.title = "Design GraphQL schema".to_string();
        let desktop_sessions = vec![codex_a, codex_b, claude_a];

        let codex_desktop = FrontmostApp {
            bundle_id: crate::macos::CODEX_DESKTOP_BUNDLE_ID.to_string(),
            pid: 8,
            name: "Codex".to_string(),
        };
        let codex_wh = crate::macos::WindowFocusHint {
            window_title: Some("Fix auth token refresh".to_string()),
            ..Default::default()
        };
        let codex_hit = match_summoned_session(
            Some(&codex_desktop),
            &desktop_sessions,
            None,
            Some(&codex_wh),
            None,
        )
        .expect("matches Codex Desktop by window title");
        assert_eq!(codex_hit.session.id, "cx-b");
        assert!(codex_hit.is_exact);

        let claude_desktop = FrontmostApp {
            bundle_id: crate::macos::CLAUDE_DESKTOP_BUNDLE_ID.to_string(),
            pid: 9,
            name: "Claude".to_string(),
        };
        let claude_wh = crate::macos::WindowFocusHint {
            window_title: Some("Design GraphQL schema".to_string()),
            ..Default::default()
        };
        let claude_hit = match_summoned_session(
            Some(&claude_desktop),
            &desktop_sessions,
            None,
            Some(&claude_wh),
            None,
        )
        .expect("matches Claude Desktop by window title");
        assert_eq!(claude_hit.session.id, "cl-a");
        assert!(claude_hit.is_exact);

        let with_cursor = vec![
            summary("c-1", HarnessKind::Claude, "2026-12-22T02:00:00Z"),
            summary("cur-1", HarnessKind::Cursor, "2026-12-22T01:00:00Z"),
        ];
        let grok_build = FrontmostApp {
            bundle_id: crate::macos::CURSOR_BUNDLE_ID.to_string(),
            pid: 6,
            name: "Grok Build".to_string(),
        };
        assert_eq!(
            match_summoned_session_id(Some(&grok_build), &with_cursor).as_deref(),
            Some("cur-1")
        );
    }
}
