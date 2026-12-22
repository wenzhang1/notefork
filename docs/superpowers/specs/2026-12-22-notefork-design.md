# NoteFork — Design Specification (V1)

**Date**: 2026-12-22
**Target Platform**: macOS (single-screen primary workflow)
**Selected Architecture**: Tauri 2 native overlay app (Rust backend + React/TypeScript frontend)
**Scope**: Full Project (V1 targets **Claude Code**, **Codex**, and **Antigravity**)
**Planned Repo Path (post-approval)**: `/Users/wenzhang/workspace/notefork`

---

## 1. Intent & Why

When working intensively with AI coding harnesses (**Antigravity**, **Claude Code**, **Codex**), two daily friction points break flow:

1. **Long-response review friction**: AI replies are frequently hundreds of lines long. Spotting 3–5 separate issues or questions inside one response forces repeated highlight → copy → switch to input box → quote → comment → scroll back up. The goal is **Google-Docs-style inline commenting** directly on any AI response, compiling all comments into one structured follow-up automatically injected back into the active harness.
2. **Linear conversation drift**: After many turns of discussion, the thread becomes messy. Scrolling to find an earlier turning point is slow, and there is no unified way to **branch non-destructively** from a historical turn—preserving the original continuation so you can switch back if the new direction fails—while keeping each branch's **context isolated and transparent**.

### Core Philosophy (Route A: Companion, Never Replacement)
Each AI harness already invests heavily in **prompt caching**, **tool execution loops**, **sandboxing**, and **native context compaction**. Rebuilding a unified chat client on top of raw SDKs/CLIs would throw away those native optimizations. NoteFork is strictly a **lightweight macOS overlay** that watches local session logs non-invasively, adds annotation and tree-branching UX on top, and dispatches actions back into the native harnesses.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals (V1)
- **Zero-friction single-screen overlay**: Summon anywhere on macOS via global hotkey (default `Option + Space`, configurable), review/annotate/branch in a wide ~85% floating panel, and automatically hide + restore focus to the previous window on dispatch or `Esc`.
- **Multi-point inline commenting (Google Docs style)**: Highlight any text span inside any AI response across one or multiple turns, attach comments, edit/reorder them in a draft queue, and auto-paste the structured feedback directly into the remembered terminal/app input box.
- **Turn outline & non-destructive branch tree**:
  - Scannable turn outline (user prompt summary, extracted Markdown headings, context fullness & cache-hit %, comment badges) with instant jump and search.
  - Visual branch tree grouping parent sessions and forked child branches across Claude Code, Codex, and Antigravity.
  - Non-destructive branching from any historical turn (original branch and its subsequent turns remain completely untouched).
- **Per-branch context visibility & isolation**:
  - Each branch runs as its own isolated native session (separate LLM context).
  - Per-turn context fullness & cache-read % visible at a glance, branch-level labels/notes, and optional middle-turn pruning on fork (for JSONL-native harnesses).
- **Opt-in Tier-1 code isolation (`git worktree`)**: Unchecked-by-default toggle when branching in **Claude Code** or **Codex** to isolate disk edits in a new `git worktree`, based on either the current working tree (HEAD + safely copied uncommitted changes) or a selected recent Git commit.
- **Bilingual UI (EN/ZH)**: Built-in English/Chinese UI switcher (**default: English**) plus an editable feedback prompt template in Settings.

### Non-Goals (V1)
- **Not a replacement chat UI**: Live streaming tool execution and command approvals remain in Ghostty (`claude`/`codex`) and `Antigravity.app`.
- **Not a Tier-2 per-turn filesystem time machine**: V1 does not run background hooks to snapshot workspace files on every turn (users rely on Git commits + Tier-1 worktree isolation).
- **Not a zero-click deep Ghostty tab-router**: V1 does not attempt brittle per-tab AXUIElement routing inside Ghostty; it uses safe window-mismatch detection and running-process duplicate-session guards instead.
- **Not a Cursor/Pi/OpenCode adapter in V1**: The Rust `HarnessAdapter` trait is pluggable for future adapters, while V1 ships Claude Code, Codex, and Antigravity.
- **Not a multi-platform app**: V1 targets macOS only.

### Anti-Goals (Failure Modes to Actively Prevent)
- **Never mutate or corrupt original harness files**: Original `.jsonl` and `.db` files are strictly read-only. Forking always creates brand-new files atomically (write `.tmp` → rename).
- **Never spawn duplicate concurrent CLI writers on the same JSONL**: Before running `claude --resume <id>` or `codex resume <id>`, verify no active process is already holding that session ID.
- **Never silently paste into the wrong session window**: If the user switched to a different session inside the overlay than the one active when the overlay was summoned, warn clearly instead of blindly pasting.
- **Never silently destroy prompt cache**: Standard prefix branching preserves exact records up to the branch point; optional middle-turn pruning explicitly warns that cache after the pruned point will recalculate.
- **Never accidentally auto-submit**: Auto-paste defaults to pasting *without* pressing Enter; auto-Enter is an explicit opt-in toggle.
- **Never dirty or mutate the user's primary Git repository**: Worktree creation must never run `git commit`, `git reset`, `git checkout`, or `git stash` in the primary repo.
- **Never require external LLM API keys**: The entire companion runs 100% locally and deterministically.

---

## 3. Verified Local Environment & Harness Contracts

Recon on the target macOS machine confirmed:
- **Apps**: `Ghostty.app`, `Antigravity.app`, `Visual Studio Code.app` (no `tmux`).
- **Toolchains**: Node 24, `pnpm`, `bun`, `cargo`/`rustc`, `python3`.

### 3.1 Claude Code Adapter
- **Storage**: `~/.claude/projects/<encoded-cwd>/<session-id>.jsonl` (where `<encoded-cwd>` replaces `/` with `-`).
- **Schema**: Pure JSONL with `uuid`, `parentUuid`, `sessionId`, `cwd`, `timestamp`, `isSidechain`, `type` (`user`, `assistant`, `system`, `attachment`, `last-prompt`, `api-request*`, `cost-state`, etc.), and `message.usage` (`input_tokens`, `output_tokens`, `cache_creation_input_tokens`, `cache_read_input_tokens`).
- **In-File Branches *(Builder/Author Call)***: A single `.jsonl` can hold abandoned `/rewind` leaves. V1 treats each `.jsonl` as one active path (walking `parentUuid` back from `last-prompt.leafUuid`, falling back to the latest non-sidechain leaf) and represents cross-file forks in the SQLite Branch Tree.
- **Native Branching**: Walk the ancestor chain up to target `uuid` (retaining preceding session-level metadata records up to that point), assign a new UUIDv4 `sessionId`, update `last-prompt.leafUuid`, rewrite `cwd` (and target `<encoded-cwd>` folder) if worktree-isolated, write atomically, and launch `claude --resume <new-id>` in Ghostty.

### 3.2 Codex Adapter
- **Storage**: `~/.codex/sessions/YYYY/MM/DD/rollout-<timestamp>-<session-id>.jsonl`.
- **Schema**: Pure JSONL starting with `type: "session_meta"` (`id`, `session_id`, `parent_thread_id`, `cwd`, `runtime_workspace_roots`, `context_window`, `git`), followed by `turn_context`, `response_item` (`agent_message`, `custom_tool_call`, `custom_tool_call_output`, etc.), `event_msg` (`item_completed`, `task_complete`, `token_count`), and `token_usage_record` (`usage: {input_tokens, cached_input_tokens, output_tokens, total_tokens}`).
- **Native Branching**: Slice from line 0 through the target turn's completion record, assign a new UUIDv4 to `session_meta.payload.id` and `session_meta.payload.session_id`, set `session_meta.payload.parent_thread_id` to the parent session ID, rewrite `cwd` in `session_meta` and `turn_context` if worktree-isolated, write atomically to `~/.codex/sessions/YYYY/MM/DD/rollout-<now>-<new-uuid>.jsonl`, and launch `codex resume <new-uuid>` in Ghostty.

### 3.3 Antigravity Adapter (Explicit V1 Scope Boundary)
- **Storage**: `~/.gemini/antigravity/brain/<conv-id>/.system_generated/logs/transcript.jsonl` + `transcript_full.jsonl` (when `truncated_fields` lists `content`, hydrate full text from the corresponding line in `transcript_full.jsonl`).
- **Schema**: `step_index`, `type` (`USER_INPUT`, `PLANNER_RESPONSE`, `SYSTEM_MESSAGE`, `GENERIC`), `created_at`, `content`, `thinking`, `tool_calls`, `model`, `input_tokens`, `cache_read_tokens`, `output_tokens`.
- **Constraint**: Antigravity's authoritative runtime state lives in binary `~/.gemini/antigravity/conversations/<conv-id>.db` and its internal `ConversationService` is CSRF-scoped to child shells—external apps must not mutate `.db` or probe internal services.
- **V1 Antigravity Capabilities**:
  - **Full**: Real-time log reading, turn outline, token/cache stats, multi-point inline commenting, auto-paste back to `Antigravity.app`.
  - **Branching (No Worktree in V1)**:
    - *At latest turn*: Auto-paste `/fork` into `Antigravity.app` (user confirms/submits, or submits if Auto-Enter toggle is ON).
    - *At historical turn #N*: Compile a **deterministic Context Handoff** payload *(Author Call: user + final assistant prose only, excluding raw tool-call JSON, with per-turn checkboxes and a character-count warning if large—zero LLM API needed)*, switch to `Antigravity.app`, trigger `Cmd+N` (new conversation) and paste the handoff payload.
    - *Pending Branch Linking*: Records a `pending_handoff` link in SQLite. When a new `transcript.jsonl` appears on disk in `~/.gemini/antigravity/brain/`, the UI shows a non-intrusive 1-click banner **"Link new Antigravity chat to branch `<label>`?"** (Confirm / Dismiss) rather than brittle silent guessing.
  - **Return to Branch**: Activates `Antigravity.app`, copies the target conversation's title/ID to clipboard, and shows a toast so the user can jump straight to it in Antigravity's sidebar.
  - **Worktree Isolation**: Disabled for Antigravity in V1 (tooltip explains it is available for Claude Code & Codex).

---

## 4. Approaches Considered & Chosen Approach

| Approach | Summary | Trade-offs | Decision |
| :--- | :--- | :--- | :--- |
| **1. Tauri 2 Native Overlay (Rust + React/TS)** | Menubar-resident macOS app (~40–60MB RAM), global hotkey summons ~85%-width floating panel, Rust handles file watching, JSONL slicing, SQLite, git worktrees, and macOS focus/paste/Ghostty launch. | Initial Rust compile time; one-time macOS Accessibility grant (required by all auto-paste options). Best single-screen Raycast-like feel & minimal idle footprint. | **Selected by user** |
| **2. Electron Overlay (Full-Stack TS)** | Identical UX and features in Node/TS + Electron. | Single language (TS), mature macOS APIs, but 150–250MB+ idle RAM and 100MB+ bundle. | Rejected |
| **3. Local Web Daemon + Standalone Browser Window** | Bun/Node HTTP server + Chrome/Arc `--app` window + external hotkey script. | Fastest UI iteration, but not a true floating panel (`NSPanel`); causes macOS Space jumping on single-screen full-screen workflows. | Rejected |

---

## 5. User Experience & Core Workflows

### 5.1 Overlay Lifecycle (Single-Screen Ergonomics)
- Runs silently in the **macOS menu bar** (hide Dock icon by default; configurable).
- Pressing the global hotkey (default **`Option + Space`**, customizable):
  1. Captures the currently frontmost macOS app (`NSWorkspace.frontmostApplication`: bundle ID, PID, app name) as the **summon target**.
  2. Auto-selects the most recently active session matching that app (e.g., `Antigravity.app` → latest Antigravity transcript; `Ghostty` → latest Claude Code/Codex transcript) and records it as the **summoned session**.
  3. Shows the wide floating overlay (~85% width × 82% height, centered, floating over regular and full-screen spaces).
- Pressing **`Esc`** (with no open modal/popover) or completing a dispatch hides the overlay and restores focus to the summon target (or activates the newly spawned Ghostty window).

### 5.2 Three-Column Wide Workbench Layout

```text
+---------------------------------------------------------------------------------------------------+
| [● All | Claude | Codex | AGY]  Session: Auth Refactor (main)  [EN/中文] [Worktrees] [⚙]   [Esc]   |
+-----------------------+-----------------------------------------------+---------------------------+
| 1. Branch Tree &      | 2. Response Reader & Inline Comments          | 3. Draft Comments (3)     |
|    Turn Outline       |                                               |                           |
|                       |  Turn #4 · Assistant · 48k ctx (92% cache)    |  [1] Turn #4              |
| ▼ Branch Tree         |  ───────────────────────────────────────────  |  > "use Redis sessions"   |
|   ● main (current)    |  Here is the proposed architecture plan...    |  Can we use stateless JWT |
|   ├─ ○ try-grpc [WT]  |  ...                                          |  to avoid Redis?          |
|   └─ ○ simple-sql     |  First, we [use Redis sessions]₁, and then    |  [Edit] [Locate] [Delete] |
|   [↗ Return to Branch]|  process callbacks via an [async queue]₂...   |                           |
|                       |                                               |  [2] Turn #4              |
| ───────────────────── |  ┌─────────────────────────────────────────┐  |  > "async queue"          |
| ▼ Turn Outline (8)    |  │ Selection -> [+ Add Comment (⌘↵)]       │  |  How are retries and      |
|   #1 Analyze auth     |  └─────────────────────────────────────────┘  |  idempotency handled?     |
|   #2 Session options  |                                               |                           |
|   #3 Redis vs JWT     |  [▶ Intermediate steps & 6 tool calls]        |  [3] Turn #2              |
|  ▶#4 Migration plan 💬|                                               |  > "7-day expiry"         |
|   #5 Concurrency lock |  [🌿 Branch from Turn #4]                     |  Change to 24h + refresh  |
|                       |                                               |                           |
|                       |                                               |  ───────────────────────  |
|                       |                                               |  Extra note (optional):   |
|                       |                                               |  [Update plan only first] |
|                       |                                               |                           |
|                       |                                               |  [☐ Auto-press Enter]     |
|                       |                                               |  [Send to Ghostty (⌘↵)]   |
+-----------------------+-----------------------------------------------+---------------------------+
```

### 5.3 Multi-Step Turn Normalization *(Author Calls)*
- **Grouping**: One `Turn` aggregates everything from a single user message up to the final assistant reply before the next user message.
- **Intermediate prose vs. tool calls**: Raw tool invocations/results and thinking traces are collapsed by default into compact pills (`▶ 6 tool calls`). Intermediate assistant narrative prose emitted between tool calls is rendered cleanly in collapsible/subtle step dividers so it remains selectable and commentable when relevant.
- **Token metrics**: Displays the **last API call's input context fullness and cache-read ratio** (e.g., `48k ctx · 92% cache`), since context fullness is what drives branching/hygiene decisions; hovering reveals total turn input/output tokens.

### 5.4 Feature 1: Google-Docs-Style Multi-Point Inline Commenting
1. **Adding & Anchoring Comments**:
   - Highlight text inside any turn → compact inline popover appears near selection (`Cmd+Enter` saves, `Esc` cancels).
   - Persistent soft highlight + superscript index (`₁`, `₂`, ...) links bidirectionally to the right-hand Draft Queue.
   - Anchor stored as `{ turn_id, quote, prefix (32 chars), suffix (32 chars), start_offset, end_offset }` so highlights re-attach reliably across re-renders.
   - Comments accumulate across **one or multiple turns** within the same session.
2. **Feedback Template & Bilingual Support**:
   - UI defaults to **English**, with a 1-click **`EN / 中文`** toggle in the top bar (persisted in SQLite).
   - Assembled feedback uses a clean user-editable template in Settings (shipping concise English and Chinese presets, e.g. quoting each snippet with its turn number + comment + optional closing note).
3. **Safe Auto-Dispatch & Window-Mismatch Guard**:
   - Clicking **Send (`Cmd+Enter`)**:
     - **Session Match Check**: Compares the currently viewed session against the `summoned_session` active when the overlay opened.
       - *If matched*: Saves clipboard (optional restore), puts compiled feedback on pasteboard, hides overlay, activates remembered app, sends `Cmd+V` via macOS Accessibility (`CGEvent`), and *only if* **"Auto-press Enter"** is checked (default **OFF**), sends `Return` after ~120ms debounce. Marks comments as `sent`.
       - *If mismatched* (user browsed to a different session inside the overlay): Shows an inline confirmation bar — **"Viewing a different session than `<Summoned App>`. [Copy to Clipboard] / [Paste Anyway]"** — preventing accidental cross-session injection.
     - **Accessibility Fallback**: If macOS Accessibility permission is not yet granted, copies feedback to clipboard, restores focus, and shows a 1-click button to open `System Settings → Privacy & Security → Accessibility`.

### 5.5 Feature 2: History Outline, Non-Destructive Branching & Context Management
1. **Branch from Turn #N Modal**:
   - **Branch Label**: Optional human name (e.g., `try-grpc`), defaults to `Branch from #N`, plus optional branch goal note.
   - **Context Pruning (Claude Code & Codex only)**: Collapsible checklist of turns `1..N` (all checked by default).
     - Unchecking noisy middle turns removes them from the forked JSONL and displays a clear badge: *"Pruning middle turns cleans context, but prompt cache after the pruned turn will recalculate."*
     - **Post-Compaction Guard *(Author Call)***: If the session contains a native compaction boundary, turns prior to that compaction boundary are locked (non-uncheckable) with an explanatory tooltip so the forked JSONL always stays valid.
   - **Code Isolation Toggle (Tier 1, Claude Code & Codex only, default OFF)**:
     - Checkbox: **`Isolate code in a git worktree`** (enabled when `cwd` is inside a Git repo).
     - Base selector when checked:
       - **(Default) Current working tree** — creates worktree from `HEAD` and safely copies tracked modifications/deletions + non-ignored untracked files into the new worktree (primary repo untouched).
       - **Recent Git commit** — dropdown populated from `git log -n 20 --oneline`.
   - **Optional Opening Prompt / Attach Draft Comments**:
     - When provided, upon launching the new branch, NoteFork **copies the opening prompt to the clipboard** and displays a lightweight toast (*"Opening prompt copied — press Cmd+V once the session loads"*). Zero TUI startup timing races, and 100% consistent with the no-auto-submit anti-goal.
2. **Launching & Returning to Branches**:
   - **Spawn (Claude Code / Codex)**: Atomically writes forked JSONL, records the `BranchEdge` in SQLite, and launches Ghostty into `<target_cwd>` wrapped in the user's login shell (`zsh -ic "claude --resume <new-id>; exec zsh"` / `zsh -ic "codex resume <new-id>; exec zsh"`).
   - **"Return to Branch" (Duplicate-Writer Guard)**:
     - For **Claude Code / Codex**: Scans active OS processes (`claude` / `codex` command lines) to check if `<session_id>` is already open.
       - *Not running*: Spawns Ghostty with `resume` in that branch's `cwd`/worktree.
       - *Already running*: Activates `Ghostty.app` and shows a non-blocking toast (*"This branch session is already running in Ghostty — switched to Ghostty to avoid duplicate writers"*) rather than opening a conflicting writer.
     - For **Antigravity**: Activates `Antigravity.app` and copies the conversation title/ID with a toast.
   - **Worktree Manager**: Popover listing all companion-created worktrees, dirty/clean Git status, linked branch name, "Reveal in Finder / Open in Ghostty", and safe `git worktree remove` cleanup.

---

## 6. System Architecture & Data Model

### 6.1 Module Layout (Tauri 2)
- **Frontend (`src/`, React 19 + TypeScript + Tailwind + lightweight i18n)**:
  - `BranchTree`, `TurnOutline`, `MarkdownReader` (with selection anchor engine + collapsible tool pills), `DraftCommentsSidebar`, `BranchModal`, `WorktreeManager`, `SettingsModal`.
- **Rust Backend (`src-tauri/src/`)**:
  - `adapters/`: `HarnessAdapter` trait + `claude.rs`, `codex.rs`, `antigravity.rs`. Strictly read-only on original files; atomic write-then-rename for forked files.
  - `watcher/`: Debounced `notify` filesystem watcher + per-file byte-offset incremental tailing so 50MB+ JSONLs never stall the UI.
  - `store/`: Local SQLite at `~/Library/Application Support/notefork/state.db` storing `branch_edges`, `pending_links`, `annotations`, `worktrees`, and `preferences`.
  - `git/`: Repo detection, `git log -n 20`, worktree creation (`~/.local/share/notefork/worktrees/<repo>-<slug>`), safe dirty working-tree file sync, status check, and safe `git worktree remove`.
  - `macos/`: Global hotkey registration, floating panel (`NSPanel`/always-on-top over full-screen), frontmost app capture/restore, Accessibility permission check & `Cmd+V` (+ optional `Return`) injection, active `claude`/`codex` session process detection, and Ghostty launch (`open -na Ghostty.app --args --working-directory=... -e ...`).

### 6.2 Core Normalized Data Model
- `SessionSummary`: `{ id, harness, title, cwd, file_path, updated_at, turn_count, last_context_tokens, last_cache_read_tokens, branch_parent_id?, branch_label?, worktree_path? }`
- `Turn`: `{ id, index, user_text, assistant_blocks[], assistant_markdown, headings[], thinking?, tool_calls[], timestamp, last_context_tokens?, last_cache_read_tokens?, total_output_tokens?, is_before_compaction, native_anchor_id }`
- `Annotation`: `{ id, session_id, turn_id, quote, prefix, suffix, start_offset, end_offset, body, status: "draft" | "sent", batch_id?, created_at, sent_at? }`
- `BranchEdge`: `{ child_session_id, parent_session_id, parent_turn_id, parent_turn_index, harness, branch_kind: "native_fork" | "context_handoff", label, notes, worktree_path?, git_base_ref?, created_at }`
- `PendingLink` (Antigravity handoff): `{ id, parent_session_id, parent_turn_index, label, notes, created_at }`

---

## 7. Decisions Made vs. Left to the Builder

### Locked Decisions
- Tauri 2 native macOS menu-bar floating overlay (~85% width, global hotkey, hide & focus return).
- V1 adapters: Claude Code, Codex, Antigravity (Ghostty terminal); Antigravity has full reading/commenting/auto-paste + handoff branching, without worktree isolation in V1.
- Window-mismatch guard on Send; active-process duplicate-writer guard on Return-to-Branch.
- Opening prompt on branch creation copies to clipboard with toast (no fragile TUI keystroke racing, no accidental auto-submit).
- Tier-1 opt-in `git worktree` isolation (current working tree or recent Git commit) for Claude Code & Codex.
- Bilingual UI (`EN / 中文` switcher, default **English**) + customizable feedback prompt template.

### Explicitly Left to the Builder
- Exact Rust crates (`rusqlite` vs `sqlx`, `notify`, `tauri-plugin-global-shortcut`, `tauri-nspanel` / `objc2` vs `osascript` helpers, `sysinfo` / `ps` for process detection).
- Exact frontend libraries (Markdown renderer, syntax highlighter, virtual scroller, lightweight i18n dictionary structure, Tailwind styling & macOS light/dark theme tokens).
- Exact SQLite migration runner and unit/integration test fixtures (using anonymized synthetic Claude Code, Codex, and Antigravity JSONL fixtures).
