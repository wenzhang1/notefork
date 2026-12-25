# NoteFork Phased Architecture Refactoring Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Decompose NoteFork's oversized Rust monoliths (`commands.rs`, `macos.rs`, `adapters/codex.rs`, `lib.rs`, `watcher.rs`) and frontend monoliths (`App.tsx`, duplicated highlight/code-block code in `MarkdownReader.tsx` & `FileViewer.tsx`) into focused domain modules with zero runtime behavior changes.

**Architecture:** Keep the existing Tauri 2 + single-crate Rust (`notefork_lib`) + React 19 + Vite + SQLite stack intact. Convert oversized `.rs` files into directory modules (`<name>/mod.rs` + focused submodules + adjacent `tests.rs`) with `pub use` facades to preserve internal import paths, strictly isolate all `unsafe` FFI inside `src-tauri/src/macos/ax.rs`, converge duplicated adapter utilities into `adapters/common.rs`, and extract shared DOM highlighting + domain React hooks on the frontend.

**Tech Stack:** Rust (edition 2021, Tauri 2, rusqlite, notify, serde), TypeScript 5.7, React 19, Vite 6, Vitest 3.

**Spec:** N/A (structural refactoring requested directly from repository audit on 2026-12-24; scope = zero-behavior-change modularization across Phase 1 Rust P0, Phase 2 Rust P1, Phase 3 Frontend P2).

## Global Constraints

- **Zero behavioral change:** All 41 Tauri IPC command names, parameter/return JSON schemas, Tauri event names/payloads (`session-updated`, `overlay-summoned`, `pending-link-candidate`, etc.), SQLite schema, and UI interactions must remain 100% identical.
- **Single Rust crate:** Do NOT introduce a Cargo workspace or split into multiple crates; keep everything inside `src-tauri/src/`.
- **Strict `unsafe` containment:** After Task 2, all `unsafe` blocks and `extern "C"` declarations in the crate must live exclusively inside `src-tauri/src/macos/ax.rs`.
- **Adjacent unit tests:** Move large `#[cfg(test)] mod tests` blocks into sibling `tests.rs` files (`#[cfg(test)] mod tests;`) rather than changing `pub(crate)` internals to `pub` for integration tests.
- **Dual Rust verification:** Every Rust task must pass BOTH `cargo check` (non-test profile, catching stray `#[cfg(test)]` leaks) AND `cargo test` inside `src-tauri/`.
- **Frontend verification:** Every frontend task must pass BOTH `pnpm test` AND `pnpm build` (`tsc --noEmit && vite build`).
- **One commit per task:** Each task produces a self-contained, reviewable commit with all checks green.

## Review Focus

1. **Tauri 2 `#[tauri::command]` hidden macro visibility:** Moving commands from `commands.rs` into `commands/<domain>.rs` can break `tauri::generate_handler![]` if hidden `__cmd__*` macros are not resolved via explicit submodule paths — pinned by explicit `commands::<submod>::<cmd>` paths in `src-tauri/src/lib.rs` and verified by `cargo check` + `cargo test`.
2. **Non-macOS `#[cfg]` gate parity:** `macos.rs` contains both `#[cfg(target_os = "macos")]` and `#[cfg(not(target_os = "macos"))]` `PlatformDriver` implementations and helpers; splitting without preserving exact `#[cfg]` gates breaks cross-platform compilation or dead-code lints — pinned by checking every `#[cfg]` attribute during Task 2 and running `cargo check` + `cargo test`.
3. **Test-only helpers in production files:** `commands.rs` (L598, L1077, L1098) and `macos.rs` (L1556, L2019) contain `#[cfg(test)]` wrapper functions outside `mod tests`; moving them carelessly can break either non-test builds or `tests.rs` — pinned by running both `cargo check` and `cargo test` in Tasks 1 and 2.
4. **Harness-specific edge cases when deduplicating adapters:** `file_stamp`, `decode_file_uri`, `strip_xml_block`, `derive_title`, `append_json_line`, and `summarize_tool*` appear in 2–4 adapters; subtle differences (e.g. max title length, percent-decoding rules, truncation limits) must not be silently overwritten — pinned by line-by-line comparison and parameterized shared helpers + unit tests in Task 3.
5. **DOM highlight `WeakSet` / React stale-closure regressions:** Unifying `MarkdownReader.tsx` and `FileViewer.tsx` highlight code and extracting custom hooks from `App.tsx` can introduce stale refs, duplicate event listeners, or broken text-node splitting — pinned by unit tests in `src/lib/__tests__/domHighlighter.test.ts` and full Vitest regression (`workbench.test.tsx`, `branchAndModals.test.tsx`) in Tasks 7 and 8.

---

## Target Directory Structure

### Backend (`src-tauri/src/`)
```text
src-tauri/src/
├── main.rs                  # Binary entrypoint (unchanged)
├── lib.rs                   # Crate root, module wiring, watcher event router, pub fn run() (~300 lines)
├── state.rs                 # AppState, OverlayState, SessionDetailCache, session cache/window helpers
├── summon.rs                # SummonMatch, window-title/hint scoring, resolve_summon_state (+ tests)
├── tray.rs                  # TrayMenuHandles, tray setup, overlay positioning/toggle/show
├── commands/
│   ├── mod.rs               # Shared command helpers (hide_main_window, normalize_shortcut) + submodule exports
│   ├── sessions.rs          # list_sessions*, get_session_*, get_turn_steps, set_locked_session_cmd
│   ├── annotations.rs       # annotation & bookmark CRUD commands
│   ├── branching.rs         # branch/return/delete-edge, pending links, git commits, worktrees
│   ├── files.rs             # local file/image readers, external URL validation & open
│   ├── dispatch.rs          # dispatch_feedback, window drag, overlay context/hide, accessibility, clipboard
│   ├── system.rs            # preferences, app version, updater commands
│   └── tests.rs             # Existing command & workflow unit tests
├── macos/
│   ├── mod.rs               # Bundle ID constants, TerminalApp, MacOsError, DTOs, PlatformDriver, pub use facade
│   ├── ax.rs                # SOLE unsafe module: AX/CGEvent/CF FFI, CfRef, window focus hint, chat input focus
│   ├── terminal_detect.rs   # ps parsing, process CWD, active terminal session detection, running cmdline check
│   ├── terminal_spawn.rs    # Shell quoting, resume cmd builder, Ghostty/iTerm2/Terminal AppleScript launchers
│   ├── dispatch.rs          # App/harness classification, dispatch target resolution, dispatch_feedback*
│   ├── driver.rs            # MacOsDriver impl (macOS + non-macOS stubs), frontmost app parsing
│   └── tests.rs             # Existing macOS unit tests
├── adapters/
│   ├── mod.rs               # AdapterError, ForkedSessionResult, parse_summary_fast, re-exports
│   ├── common.rs            # Shared file/XML/URI/title/JSONL/markdown-heading/bounded-read utilities (+ tests)
│   ├── codex/
│   │   ├── mod.rs           # CodexIndexedSession, LAZY_STEPS_THRESHOLD_BYTES, pub use facade
│   │   ├── meta.rs          # CachedCodexMeta, titles/subagent IDs, UUID path extraction
│   │   ├── stream.rs        # CodexStreamCursor, FastEnvelope, parse_codex_indexed*, turn steps, summary_fast
│   │   ├── dom.rs           # Full JSONL DOM parsing, WorkingTurn, analyze_records, parse_codex_session
│   │   ├── fork.rs          # fork_codex_session, anchor resolution, session_meta/cwd rewriting
│   │   └── tests.rs         # Existing codex unit tests
│   ├── claude/
│   │   ├── mod.rs           # Claude adapter production code
│   │   └── tests.rs         # Existing claude unit tests
│   ├── cursor.rs            # (or cursor/{mod.rs, tests.rs} if needed; prod ~1,200 -> ~1,150 after common.rs)
│   └── antigravity.rs       # (prod ~847 -> ~760 after common.rs)
├── watcher/
│   ├── mod.rs               # CatalogEntry, WatcherError, WatchRoots, WatcherEvent, pub use facade
│   ├── tailer.rs            # IncrementalTailer
│   ├── discovery.rs         # WatchedRoot, NormalizedRoots, harness path classifiers & transcript discovery
│   ├── indexer.rs           # SessionIndexer (scan_all*, discover_catalog*, scan_page*)
│   ├── debounce.rs          # SessionWatcher, debounce loop, flush_ready_paths
│   └── tests.rs             # Existing watcher unit tests
├── git.rs                   # Unchanged (518 prod lines)
├── models.rs                # Unchanged (484 prod lines)
├── store.rs                 # Unchanged (719 prod lines)
└── updater.rs               # Unchanged (493 prod lines)
```

### Frontend (`src/`)
```text
src/
├── App.tsx                  # Layout & composition shell (~400-600 lines)
├── lib/
│   ├── domHighlighter.ts    # Unified TextSegment / HighlightVariant / clear / collect / apply DOM engine
│   └── __tests__/
│       └── domHighlighter.test.ts
├── components/
│   ├── CodeBlock.tsx        # Unified code block renderer, meta extractor, safe URL/sanitize schema
│   ├── MarkdownReader.tsx   # Consumes domHighlighter.ts + CodeBlock.tsx
│   └── FileViewer.tsx       # Consumes domHighlighter.ts + CodeBlock.tsx
└── hooks/
    ├── useAppearance.ts     # Appearance mode, scheduled theme, code themes, sidebar collapse, popover prefs
    ├── useSessionFeed.ts    # Session list paging, search/filter, detail windowing, turn pagination, lazy steps
    ├── useSessionFeedback.ts# Annotations & bookmarks CRUD, draft selection, dispatch/copy/mismatch flow
    ├── useBranchWorkflow.ts # Branch edges, pending links, return/delete branch, worktree refresh
    ├── useFileTabs.ts       # Opened local file tabs, reveal in Finder, external URL handler
    ├── useAppUpdater.ts     # Silent + manual update check, download, apply, terminal update
    └── useOverlayEvents.ts  # Tauri live event subscriptions + global keyboard shortcuts
```

---

## Phase 1 (P0): Break Up the 4,000+ Line Rust Monoliths

### Task 1: Extract `state.rs` and Split `commands.rs` into `commands/` Submodules

**Files:**
- Create: `src-tauri/src/state.rs`
- Create: `src-tauri/src/commands/mod.rs`
- Create: `src-tauri/src/commands/sessions.rs`
- Create: `src-tauri/src/commands/annotations.rs`
- Create: `src-tauri/src/commands/branching.rs`
- Create: `src-tauri/src/commands/files.rs`
- Create: `src-tauri/src/commands/dispatch.rs`
- Create: `src-tauri/src/commands/system.rs`
- Create: `src-tauri/src/commands/tests.rs`
- Delete: `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/lib.rs` (module declaration, imports, `generate_handler![]`)

**Interfaces:**
- Produces in `crate::state`: `CachedSessionEntry`, `SessionDetailCache`, `OverlayState`, `AppState`, `strip_turn_steps_for_window`, `build_session_window`, `load_turn_steps_cached`, `sort_summaries`, `upsert_session_cache_entry`, `merge_sessions_cache`, `parse_session_summary`, `enrich_summaries_with_roots`, `ensure_initial_scan`, `list_sessions_from_cache`.
- Produces in `crate::commands`: re-exports `crate::state::*` (for backwards compatibility) plus `hide_main_window`, `normalize_shortcut`, and submodules `sessions`, `annotations`, `branching`, `files`, `dispatch`, `system`.
- Updates `lib.rs` `tauri::generate_handler![]` to reference all 41 commands via `commands::<submod>::<cmd>` (preserving exact command names).

- [ ] **Step 1: Verify baseline Rust build & test suite**

Run: `cd src-tauri && cargo check && cargo test`
Expected: PASS (record exact passing test count as baseline).

- [ ] **Step 2: Create `src-tauri/src/state.rs`**

Move `CachedSessionEntry`, `SessionDetailCache`, `strip_turn_steps_for_window`, `build_session_window`, `load_turn_steps_cached`, `OverlayState`, `AppState`, `sort_summaries`, `upsert_session_cache_entry`, `merge_sessions_cache`, `parse_session_summary`, `enrich_summaries`, `enrich_summaries_with_roots`, `ensure_initial_scan`, and `list_sessions_from_cache` from `commands.rs` into `src-tauri/src/state.rs`. Keep all visibility (`pub` / `pub(crate)`) intact.

- [ ] **Step 3: Create `src-tauri/src/commands/` domain submodules**

Split the remaining production code of `commands.rs` into:
- `commands/mod.rs`: `pub mod annotations; pub mod branching; pub mod dispatch; pub mod files; pub mod sessions; pub mod system;`, `#[cfg(test)] mod tests;`, `pub use crate::state::*;`, plus `hide_main_window` and `normalize_shortcut`.
- `commands/sessions.rs`: `list_sessions`, `list_sessions_page`, `get_session_detail`, `get_session_window`, `get_turn_steps`, `set_locked_session_cmd`.
- `commands/annotations.rs`: `list_annotations`, `save_annotation`, `delete_annotation`, `list_bookmarks`, `save_bookmark`, `delete_bookmark`.
- `commands/branching.rs`: `execute_branch_session` (`#[cfg(test)]`), `is_antigravity_cli_session_file`, `execute_branch_session_with_host`, `execute_return_to_branch` (`#[cfg(test)]`), `execute_return_to_branch_with_host` (`#[cfg(test)]`), `execute_return_to_branch_with_source`, `execute_remove_worktree`, `remove_local_session_file_if_allowed`, `execute_delete_branch_edge`, and all branch/pending-link/git/worktree `#[tauri::command]` functions.
- `commands/files.rs`: `encode_base64`, `read_local_image_sync`, `read_local_image`, `percent_decode_path`, `detect_language_from_path`, `read_local_file_sync`, `read_local_file_cmd`, `validate_external_http_url`, `open_external_url_cmd`.
- `commands/dispatch.rs`: `execute_dispatch_feedback`, `dispatch_feedback_cmd`, `start_window_drag_cmd`, `get_overlay_context`, `hide_overlay_cmd`, `open_accessibility_settings_cmd`, `copy_to_clipboard_cmd`.
- `commands/system.rs`: `get_preferences_cmd`, `save_preferences_cmd`, `get_app_version_cmd`, `check_for_update_cmd`, `download_update_cmd`, `apply_update_and_restart_cmd`, `open_release_url_cmd`, `run_update_in_terminal_cmd`.
- `commands/tests.rs`: move `mod tests` body from `commands.rs` L2486–L4466, importing needed helpers via `super::*` and `super::<submod>::*`.
- Delete `src-tauri/src/commands.rs`.

- [ ] **Step 4: Wire `state` and explicit command paths in `src-tauri/src/lib.rs`**

Add `pub mod state;` to `src-tauri/src/lib.rs` and update `tauri::generate_handler![]` to list all 41 commands under their submodules (`commands::sessions::list_sessions`, etc.), verifying all 41 command names are identical.

- [ ] **Step 5: Verify non-test build and full Rust test suite**

Run: `cd src-tauri && cargo check && cargo test`
Expected: `cargo check` succeeds with 0 new warnings; `cargo test` passes with the exact same test count as Step 1.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/src/state.rs src-tauri/src/commands src-tauri/src/lib.rs
git rm src-tauri/src/commands.rs
git commit -m "refactor(rust): extract state module and split commands into domain submodules"
```

---

### Task 2: Split `macos.rs` into `macos/` with Strict `unsafe` Isolation

**Files:**
- Create: `src-tauri/src/macos/mod.rs`
- Create: `src-tauri/src/macos/ax.rs`
- Create: `src-tauri/src/macos/terminal_detect.rs`
- Create: `src-tauri/src/macos/terminal_spawn.rs`
- Create: `src-tauri/src/macos/dispatch.rs`
- Create: `src-tauri/src/macos/driver.rs`
- Create: `src-tauri/src/macos/tests.rs`
- Delete: `src-tauri/src/macos.rs`

**Interfaces:**
- Produces in `crate::macos`: re-exports every existing `pub` and `pub(crate)` item currently exported by `macos.rs` (`*_BUNDLE_ID`, `TerminalApp`, `MacOsError`, `Result`, `DispatchRequest`, `ActiveTerminalHint`, `WindowFocusHint`, `PlatformDriver`, `MacOsDriver`, `ChatInputCandidate`, `compute_composer_click_point`, `is_chat_composer_focused_meta`, `score_chat_input_candidate`, `extract_terminal_hint_*`, `parse_ps_rows`, `detect_ghostty_active_session_hint`, `posix_shell_quote`, `build_shell_resume_command`, `build_ghostty_args`, `is_session_running`, `is_terminal_app`, `is_codex_desktop_app`, `is_claude_desktop_app`, `is_gui_chat_host`, `app_matches_harness`, `default_app_for_harness*`, `resolve_dispatch_target*`, `is_session_mismatch`, `dispatch_feedback*`). Zero changes required in `lib.rs` or `commands/`.

- [ ] **Step 1: Audit all `#[cfg(...)]` attributes and `unsafe` blocks in `src-tauri/src/macos.rs`**

Inspect every `#[cfg(target_os = "macos")]`, `#[cfg(not(target_os = "macos"))]`, `#[cfg(test)]`, and `unsafe` occurrence in `macos.rs` so none are dropped or inverted during the move.

- [ ] **Step 2: Create `src-tauri/src/macos/` submodules**

Split `macos.rs` into:
- `macos/mod.rs`: bundle ID constants, `TerminalApp`, `MacOsError`, `Result`, `DispatchRequest`, `ActiveTerminalHint`, `WindowFocusHint`, `PlatformDriver`, module declarations (`mod ax; mod dispatch; mod driver; mod terminal_detect; mod terminal_spawn; #[cfg(test)] mod tests;`), and `pub use` re-exports.
- `macos/ax.rs`: ALL `extern "C"` blocks (`AX*`, `CG*`, `CF*`), `AxPoint`, `AxSize`, `CfRef` + `Drop`, `ax_*` helpers, `ensure_electron_accessibility`, `read_focused_window_hint_macos`, `ChatInputCandidate`, `is_disallowed_input_label`, `compute_composer_click_point`, `is_chat_composer_focused_meta`, `score_chat_input_candidate`, `read_element_input_meta`, `post_synthetic_click_restoring_cursor`, `ax_first_window`, `search_web_area_text_inputs`, `collect_web_areas_and_native_inputs`, `find_best_chat_input_macos`, `focus_chat_input_macos`, `post_key_event`, plus safe `pub(crate)` wrappers (`is_ax_trusted()`, `send_key_shortcut()`, etc.) so `driver.rs` contains zero `unsafe`.
- `macos/terminal_detect.rs`: `is_uuid_like`, `extract_terminal_hint_candidates_from_ps_rows`, `extract_terminal_hint_from_ps_rows` (`#[cfg(test)]`), `detect_process_cwd`, `ClaudeSessionRegistry`, timestamp/mtime helpers, Claude/Codex/agy activity probes, `enrich_terminal_hint_activity`, `enrich_terminal_hint` (`#[cfg(test)]`), `pick_active_terminal_hint`, `parse_ps_rows`, `detect_ghostty_active_session_hint` (both macOS & non-macOS `#[cfg]` variants), `is_session_running`, `cmdline_matches_session`, `basename`, `tokenize_cmdline`.
- `macos/terminal_spawn.rs`: `run_checked`, `posix_shell_quote`, `build_shell_resume_command`, `build_terminal_shell_line`, `spawn_iterm2_via_applescript`, `spawn_apple_terminal_via_applescript`, `spawn_ghostty_via_applescript`, `build_ghostty_args`.
- `macos/dispatch.rs`: `is_terminal_app`, `is_codex_desktop_app`, `is_claude_desktop_app`, `is_gui_chat_host`, `app_matches_harness`, `default_app_for_harness_with_terminal`, `default_app_for_harness`, `resolve_dispatch_target_with_terminal`, `resolve_dispatch_target`, `is_session_mismatch`, `dispatch_feedback`, `dispatch_feedback_with_hook`.
- `macos/driver.rs`: `MacOsDriver`, `parse_frontmost_output`, and both `#[cfg(target_os = "macos")] impl PlatformDriver for MacOsDriver` and `#[cfg(not(target_os = "macos"))] impl PlatformDriver for MacOsDriver` (calling safe `ax::*` / `terminal_spawn::*` / `terminal_detect::*` helpers).
- `macos/tests.rs`: move `mod tests` body from `macos.rs` L2813–L4052.
- Delete `src-tauri/src/macos.rs`.

- [ ] **Step 3: Verify `unsafe` isolation, non-test build, and full test suite**

Run:
```bash
grep -rn "unsafe" src-tauri/src/
cd src-tauri && cargo check && cargo test
```
Expected: `grep` shows `unsafe` ONLY inside `src-tauri/src/macos/ax.rs` (and zero other `.rs` files); `cargo check` and `cargo test` both pass with identical test count.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/macos
git rm src-tauri/src/macos.rs
git commit -m "refactor(rust): split macos module and isolate unsafe FFI in macos/ax.rs"
```

---

## Phase 2 (P1): Converge Adapters, Split `codex.rs`, Slim `lib.rs` & `watcher.rs`

### Task 3: Extract `adapters/common.rs` to Deduplicate Shared Adapter Utilities

**Files:**
- Create: `src-tauri/src/adapters/common.rs`
- Modify: `src-tauri/src/adapters/mod.rs`
- Modify: `src-tauri/src/adapters/antigravity.rs`
- Modify: `src-tauri/src/adapters/claude.rs`
- Modify: `src-tauri/src/adapters/codex.rs`
- Modify: `src-tauri/src/adapters/cursor.rs`

**Interfaces:**
- Produces in `crate::adapters::common`:
  - `pub fn extract_headings(markdown: &str) -> Vec<String>` (re-exported from `adapters/mod.rs`)
  - `pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()>` (re-exported from `adapters/mod.rs`)
  - `pub fn parse_complete_lines(bytes: &[u8]) -> (Vec<&[u8]>, usize)` (re-exported from `adapters/mod.rs`)
  - `pub(crate) fn file_mtime_rfc3339(path: &Path) -> Option<String>`
  - `pub(crate) fn read_bounded_head_tail(path: &Path) -> Result<(Vec<u8>, Vec<u8>, bool)>`
  - `pub(crate) fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)>`
  - `pub(crate) fn decode_file_uri(uri: &str) -> Option<String>`
  - `pub(crate) fn strip_xml_block(input: &str, open_tag: &str, close_tag: &str) -> String`
  - `pub(crate) fn derive_title(user_text: &str, max_chars: usize) -> String` (preserving exact truncation behavior of each caller)
  - `pub(crate) fn append_json_line(out: &mut String, value: &Value) -> Result<()>`
  - Shared `modified_files` extraction utilities currently living in the second half of `adapters/mod.rs`.

- [ ] **Step 1: Diff every duplicated helper across the 4 adapters**

Read and compare the exact implementations of `file_stamp`, `decode_file_uri`, `strip_xml_block`, `derive_title`, `append_json_line`, and `summarize_tool*` across `antigravity.rs`, `claude.rs`, `codex.rs`, and `cursor.rs`. Only unify functions that are identical or cleanly parameterizable without changing a single edge case.

- [ ] **Step 2: Create `src-tauri/src/adapters/common.rs` and slim `adapters/mod.rs`**

Move shared helpers from `adapters/mod.rs` and the deduplicated helpers into `adapters/common.rs`. Keep `pub use common::{atomic_write, extract_headings, parse_complete_lines, ...};` in `adapters/mod.rs` so external callers remain untouched.

- [ ] **Step 3: Update all 4 adapters to call `super::common::*`**

Replace duplicated definitions in `antigravity.rs`, `claude.rs`, `codex.rs`, and `cursor.rs` with imports from `super::common`.

- [ ] **Step 4: Add unit tests for `adapters::common` helpers (URI decode, XML strip, derive_title edge cases) and run full Rust verification**

Run: `cd src-tauri && cargo check && cargo test`
Expected: PASS (test count >= baseline).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/adapters
git commit -m "refactor(rust): extract shared adapter helpers into adapters/common.rs"
```

---

### Task 4: Split `adapters/codex.rs` into `adapters/codex/` and Detach `claude` Unit Tests

**Files:**
- Create: `src-tauri/src/adapters/codex/mod.rs`
- Create: `src-tauri/src/adapters/codex/meta.rs`
- Create: `src-tauri/src/adapters/codex/stream.rs`
- Create: `src-tauri/src/adapters/codex/dom.rs`
- Create: `src-tauri/src/adapters/codex/fork.rs`
- Create: `src-tauri/src/adapters/codex/tests.rs`
- Delete: `src-tauri/src/adapters/codex.rs`
- Create: `src-tauri/src/adapters/claude/mod.rs`
- Create: `src-tauri/src/adapters/claude/tests.rs`
- Delete: `src-tauri/src/adapters/claude.rs`

**Interfaces:**
- Produces in `crate::adapters::codex`: exact same public surface (`LAZY_STEPS_THRESHOLD_BYTES`, `CodexIndexedSession`, `CodexStreamCursor`, `load_codex_metadata_titles`, `load_codex_subagent_ids`, `extract_codex_uuid_from_path`, `parse_codex_indexed`, `parse_codex_indexed_incremental`, `parse_codex_turn_steps`, `parse_codex_session`, `parse_codex_summary_fast`, `fork_codex_session`, `is_codex_system_preamble`, `strip_codex_image_tags`).
- Produces in `crate::adapters::claude`: exact same public surface as before, with its ~845-line test suite moved to `claude/tests.rs`.

- [ ] **Step 1: Create `src-tauri/src/adapters/codex/` submodules**

Split `codex.rs` cleanly along its natural boundaries:
- `codex/mod.rs`: `LAZY_STEPS_THRESHOLD_BYTES`, `CodexIndexedSession`, submodule declarations, and `pub use` re-exports.
- `codex/meta.rs`: `CachedCodexMeta`, `load_codex_metadata_cached`, `load_codex_metadata_titles`, `load_codex_subagent_ids`, `extract_codex_uuid_from_path`, `format_subagent_title`, `extract_subagent_title_from_meta`, `derive_codex_title`.
- `codex/stream.rs`: `CodexStreamCursor`, `StreamWorkingTurn`, `FastEnvelope`, `FastPayload`, `FastUsage`, `is_codex_system_preamble`, `is_codex_continuation_notice`, `format_codex_question_reply`, `strip_codex_image_tags`, `extract_xml_attr`, `extract_codex_user_text_and_images`, `parse_codex_indexed`, `parse_codex_indexed_incremental`, `fast_anchor_id`, `apply_inline_step_value`, `parse_codex_turn_steps`, `parse_codex_summary_fast`.
- `codex/dom.rs`: `parse_records`, `parse_records_for_display`, `is_ignored_display_line`, `bytes_contains`, `rec_type`, `rec_timestamp`, `record_cwd`, `record_anchor_id`, `record_matches_anchor`, `resolve_anchor_index`, `is_compaction_record`, `Analysis`, `WorkingTurn`, `analyze_records`, `attach_turn_record`, content/reasoning/tool/usage/summary extractors, `parse_codex_session`, `latest_cwd`, `latest_timestamp`.
- `codex/fork.rs`: `fork_codex_session`, `rewrite_session_meta`, `rewrite_record_cwd`.
- `codex/tests.rs`: move existing `mod tests`.
- Delete `src-tauri/src/adapters/codex.rs`.

- [ ] **Step 2: Split `adapters/claude.rs` into `adapters/claude/mod.rs` + `adapters/claude/tests.rs`**

Move `#[cfg(test)] mod tests` into `src-tauri/src/adapters/claude/tests.rs` and replace inline block with `#[cfg(test)] mod tests;`. Delete `src-tauri/src/adapters/claude.rs`.

- [ ] **Step 3: Verify non-test build and full Rust test suite**

Run: `cd src-tauri && cargo check && cargo test`
Expected: PASS with identical or greater test count.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/adapters/codex src-tauri/src/adapters/claude
git rm src-tauri/src/adapters/codex.rs src-tauri/src/adapters/claude.rs
git commit -m "refactor(rust): split codex adapter into submodules and detach claude tests"
```

---

### Task 5: Slim `lib.rs` by Extracting `summon.rs` and `tray.rs`

**Files:**
- Create: `src-tauri/src/summon.rs`
- Create: `src-tauri/src/tray.rs`
- Modify: `src-tauri/src/lib.rs`

**Interfaces:**
- Produces in `crate::summon`: `SummonMatch`, `match_summoned_session`, `match_summoned_session_id`, `resolve_summon_state` (plus unit tests migrated from `lib.rs`).
- Produces in `crate::tray`: `TrayMenuHandles`, `set_tray_update_item_ready` (re-exported as `pub(crate)` from `lib.rs` if `commands/system.rs` references `crate::set_tray_update_item_ready`), `resize_and_center_overlay`, `toggle_overlay`, `show_overlay_for_action`, `setup_tray`.

- [ ] **Step 1: Create `src-tauri/src/summon.rs`**

Move `SummonMatch`, `normalize_title_for_match`, `score_texts_against_sessions`, `match_session_by_window_hint`, `match_summoned_session`, `match_summoned_session_id`, `resolve_summon_state`, and their unit tests from `lib.rs` into `src-tauri/src/summon.rs`.

- [ ] **Step 2: Create `src-tauri/src/tray.rs`**

Move `TrayMenuHandles`, `set_tray_update_item_ready`, `resize_and_center_overlay`, `toggle_overlay`, `show_overlay_for_action`, and `setup_tray` from `lib.rs` into `src-tauri/src/tray.rs`.

- [ ] **Step 3: Update `src-tauri/src/lib.rs`**

Declare `mod summon; mod tray;`, keep `pub(crate) use tray::set_tray_update_item_ready;` (so `commands/system.rs` keeps working unchanged), and verify `lib.rs` is reduced to clean application assembly (~300 lines).

- [ ] **Step 4: Verify non-test build and full Rust test suite**

Run: `cd src-tauri && cargo check && cargo test`
Expected: PASS with identical test count.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/summon.rs src-tauri/src/tray.rs src-tauri/src/lib.rs
git commit -m "refactor(rust): extract summon matching and tray management out of lib.rs"
```

---

### Task 6: Split `watcher.rs` into `watcher/` Submodules

**Files:**
- Create: `src-tauri/src/watcher/mod.rs`
- Create: `src-tauri/src/watcher/tailer.rs`
- Create: `src-tauri/src/watcher/discovery.rs`
- Create: `src-tauri/src/watcher/indexer.rs`
- Create: `src-tauri/src/watcher/debounce.rs`
- Create: `src-tauri/src/watcher/tests.rs`
- Delete: `src-tauri/src/watcher.rs`

**Interfaces:**
- Produces in `crate::watcher`: exact same public surface (`CatalogEntry`, `WatcherError`, `Result`, `WatchRoots`, `WatcherEvent`, `IncrementalTailer`, `SessionIndexer`, `SessionWatcher`). Zero caller changes required.

- [ ] **Step 1: Create `src-tauri/src/watcher/` submodules**

Split `watcher.rs` into:
- `watcher/mod.rs`: `CatalogEntry`, `WatcherError`, `Result`, `WatchRoots`, `WatcherEvent`, submodule declarations, and `pub use` re-exports.
- `watcher/tailer.rs`: `IncrementalTailer`.
- `watcher/discovery.rs`: `WatchedRoot`, `NormalizedRoots`, `is_valid_*_rel`, `discover_cursor_transcripts`, `collect_jsonl_files`, `discover_antigravity_transcripts*`, `extract_antigravity_session_id`, `extract_json_session_id`.
- `watcher/indexer.rs`: `SessionIndexer` (`scan_all*`, `discover_catalog*`, `scan_page*`), `get_or_parse_cached`, `newest_by_mtime`.
- `watcher/debounce.rs`: `SessionWatcher`, `WatcherMsg`, `Drop`, `run_debounce_loop`, `flush_ready_paths`.
- `watcher/tests.rs`: move existing `mod tests` from `watcher.rs` L1130–L2041.
- Delete `src-tauri/src/watcher.rs`.

- [ ] **Step 2: Verify non-test build and full Rust test suite**

Run: `cd src-tauri && cargo check && cargo test`
Expected: PASS with identical test count.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/watcher
git rm src-tauri/src/watcher.rs
git commit -m "refactor(rust): split watcher into discovery, indexer, tailer, and debounce modules"
```

---

## Phase 3 (P2): Frontend Deduplication & `App.tsx` Decomposition

### Task 7: Unify DOM Highlight Engine & Shared CodeBlock/Markdown Helpers

**Files:**
- Create: `src/lib/domHighlighter.ts`
- Create: `src/lib/__tests__/domHighlighter.test.ts`
- Create: `src/components/CodeBlock.tsx`
- Modify: `src/components/MarkdownReader.tsx`
- Modify: `src/components/FileViewer.tsx`

**Interfaces:**
- Produces in `src/lib/domHighlighter.ts`:
  - `export type HighlightVariant = "draft" | "sent" | "bookmark" | "pending";`
  - `export interface TextSegment { node: Text; start: number; end: number; }`
  - `export interface HighlightEngineOptions { markSelector: string; structuralContainers: Set<string>; splitTextNodes: WeakSet<Text>; }`
  - `export function clearDomHighlights(container: HTMLElement, options: HighlightEngineOptions): void`
  - `export function collectDomTextSegments(container: HTMLElement): TextSegment[]`
  - `export function applyDomHighlightRange(container: HTMLElement, segments: TextSegment[], startOffset: number, endOffset: number, variant: HighlightVariant, annotationId: string, options: HighlightEngineOptions): HTMLElement[]`
- Produces in `src/components/CodeBlock.tsx`:
  - `export function safeMarkdownUrlTransform(url: string): string`
  - `export const MARKDOWN_SANITIZE_SCHEMA`
  - `export function extractCodeBlockMeta(children: ReactNode): { language: string; lineCount: number }`
  - `export function CodeBlock({ children }: { children?: ReactNode })`

- [ ] **Step 1: Diff highlight & code-block code between `MarkdownReader.tsx` and `FileViewer.tsx`**

Compare `MarkdownReader.tsx` (L158–L272, L357–L578) against `FileViewer.tsx` (L75–L311, L522–L614) line by line to preserve every CSS class name, `data-*` attribute, whitespace-skip rule, and React-safe DOM cleanup invariant (specifically never calling `container.normalize()`).

- [ ] **Step 2: Write unit tests in `src/lib/__tests__/domHighlighter.test.ts`**

Add tests covering:
- `collectDomTextSegments` across nested inline elements.
- `applyDomHighlightRange` splitting text nodes cleanly and skipping pure-whitespace nodes.
- `clearDomHighlights` restoring original text nodes without throwing when DOM has been mutated by async elements.

- [ ] **Step 3: Run new test to verify it fails before implementation**

Run: `pnpm test src/lib/__tests__/domHighlighter.test.ts`
Expected: FAIL (module not found).

- [ ] **Step 4: Implement `src/lib/domHighlighter.ts` and `src/components/CodeBlock.tsx`, then wire `MarkdownReader.tsx` and `FileViewer.tsx`**

Replace the duplicated implementations in both components with imports from `src/lib/domHighlighter.ts` and `src/components/CodeBlock.tsx`.

- [ ] **Step 5: Verify frontend test suite and TypeScript production build**

Run: `pnpm test && pnpm build`
Expected: All Vitest suites pass and `tsc --noEmit && vite build` succeeds cleanly.

- [ ] **Step 6: Commit**

```bash
git add src/lib/domHighlighter.ts src/lib/__tests__/domHighlighter.test.ts src/components/CodeBlock.tsx src/components/MarkdownReader.tsx src/components/FileViewer.tsx
git commit -m "refactor(ui): unify DOM highlight engine and shared CodeBlock across reader and viewer"
```

---

### Task 8: Extract Domain Hooks from `src/App.tsx`

**Files:**
- Create: `src/hooks/useAppearance.ts`
- Create: `src/hooks/useSessionFeed.ts`
- Create: `src/hooks/useSessionFeedback.ts`
- Create: `src/hooks/useBranchWorkflow.ts`
- Create: `src/hooks/useFileTabs.ts`
- Create: `src/hooks/useAppUpdater.ts`
- Create: `src/hooks/useOverlayEvents.ts`
- Modify: `src/App.tsx`

**Interfaces:**
- Each hook receives explicit typed dependencies (such as `showToast`, `t`, `selectedSession`, `selectedSessionRef`, `api` calls) and returns clean state + stable callbacks.
- `App.tsx` keeps the exact same exported `AppProps`, `App`, `AppErrorBoundary`, and rendered DOM structure/data-testids so every existing integration test in `workbench.test.tsx` and `branchAndModals.test.tsx` continues passing unchanged.

- [ ] **Step 1: Extract independent UI/system hooks first (`useAppearance`, `useAppUpdater`, `useFileTabs`)**

Extract these three low-coupling domains from `src/App.tsx` and run `pnpm test && pnpm build` as an intermediate check.

- [ ] **Step 2: Extract core data & workflow hooks (`useSessionFeed`, `useSessionFeedback`, `useBranchWorkflow`)**

Extract session list/detail/windowing, annotation/bookmark/dispatch workflows, and branch/pending-link/worktree workflows from `src/App.tsx`. Preserve every ref-sync invariant (`latestDetailRequestRef`, scroll restoration, lock behavior).

- [ ] **Step 3: Extract `useOverlayEvents` (Tauri event listeners + global keyboard shortcuts)**

Move the live Tauri event subscriptions (`session-updated`, `overlay-summoned`, `pending-link-candidate`, etc.) and `window` keydown shortcut handler (`Esc`, `Cmd/Ctrl+F`, `Cmd+[`, `Cmd+]`) into `src/hooks/useOverlayEvents.ts`.

- [ ] **Step 4: Verify full frontend test suite and production build**

Run: `pnpm test && pnpm build`
Expected: All existing frontend tests (`workbench.test.tsx`, `branchAndModals.test.tsx`, `anchorEngine.test.ts`, `feedbackFormatter.test.ts`, `tauriApi.test.ts`, `i18n.test.tsx`, `formatters.test.ts`, `domHighlighter.test.ts`) pass and `pnpm build` succeeds with zero TypeScript errors.

- [ ] **Step 5: Commit**

```bash
git add src/hooks src/App.tsx
git commit -m "refactor(ui): decompose App.tsx into focused domain hooks"
```

---

## Final Verification

### Task 9: End-to-End Regression & Structure Metrics Check

**Files:** None (verification only)

- [ ] **Step 1: Run complete Rust and Frontend verification suites**

Run:
```bash
(cd src-tauri && cargo check && cargo test) && pnpm test && pnpm build
```
Expected: All Rust checks/tests, all Vitest suites, and Vite/TypeScript production build pass with exit code 0.

- [ ] **Step 2: Verify file-size & `unsafe` metrics**

Run:
```bash
find src-tauri/src -name "*.rs" -exec wc -l {} + | sort -rn | head -n 20
find src -name "*.ts" -o -name "*.tsx" | xargs wc -l | sort -rn | head -n 20
grep -rn "unsafe" src-tauri/src/
```
Expected:
- Zero 4,000+ line monoliths remain.
- `unsafe` exists solely in `src-tauri/src/macos/ax.rs`.
- `git status` is clean.
