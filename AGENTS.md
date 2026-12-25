# AGENTS.md

Guidance for AI coding agents working in the **NoteFork** repository.

## Project Overview

NoteFork is a macOS companion overlay built with **Tauri 2 + Rust** (`src-tauri/`) and **React 19 + TypeScript + Tailwind CSS v4 + Vite** (`src/`). It provides Google Docs-style inline annotations, file/diff viewing, and non-destructive conversation branching for local AI coding harnesses: **Claude Code**, **Codex**, **Antigravity**, and **Cursor / Grok Build**.

## Core Invariants (Non-Negotiable)

1. **Read-only on original harness data**: Existing Claude Code, Codex, Antigravity, and Cursor transcripts and SQLite databases are strictly read-only (`SQLITE_OPEN_READ_ONLY`). Forks must always create brand-new session files atomically (temp file + rename). Deleting local files on branch removal is strictly opt-in and restricted to NoteFork-created Claude Code / Codex forks.
2. **Zero external LLM API/SDK dependencies**: NoteFork is a lightweight local companion; never introduce external LLM SDKs or network calls to model providers.
3. **Keep large sessions fast**: Transcripts can be hundreds of megabytes. Never load full JSONL files during session listing or render unexpanded turns in the DOM. Preserve bounded fast-summary scanning, `memchr` streaming scans, LRU caching, turn-window pagination, and lazy step/image hydration.
4. **Strict `unsafe` FFI isolation**: All `unsafe` blocks and `extern "C"` declarations in Rust **must** live exclusively in `src-tauri/src/macos/ax.rs`. Do not introduce `unsafe` in any other module.
5. **Zero cross-adapter coupling**: Adapters under `src-tauri/src/adapters/{antigravity,claude,codex,cursor}/` must never import from sibling adapters. Place shared parsing/file-change utilities in `adapters/common.rs` and shared prose handoff formatting in `adapters/handoff.rs`.

## Architecture & Module Map

### Rust Backend (`src-tauri/src/`)

- `lib.rs` — Tauri app wiring, plugin setup, window lifecycle, and `generate_handler!`. Keep business logic out of `lib.rs`.
- `state.rs` — `AppState`, `SessionCache`, `SessionSummaryCache`, and global runtime state.
- `models.rs` — Shared IPC/domain data types (`SessionSummary`, `Turn`, `Annotation`, `BranchEdge`, etc.).
- `store.rs` — Local SQLite persistence for annotations, bookmarks, branch edges, pending links, worktrees, and preferences.
- `summon.rs` — Summon host/session matching and terminal/desktop focus resolution.
- `tray.rs` — macOS menu bar tray icon and menu lifecycle.
- `git.rs` — Git repo inspection, branch validation, and worktree creation/cleanup.
- `updater.rs` — GitHub Release version check, SHA-256 verification, and self-update flow.
- `commands/` — Domain-split Tauri IPC handlers (`sessions.rs`, `annotations.rs`, `branching.rs`, `files.rs`, `dispatch.rs`, `system.rs`, `tests.rs`), with `mod.rs` as a thin index/re-export layer.
  - Register IPC commands in `lib.rs` via explicit submodule paths (`commands::<domain>::<fn>`).
- `macos/` — macOS OS integration split by concern:
  - `ax.rs` — Accessibility / CoreGraphics / AppKit FFI (**only** file allowed to contain `unsafe`).
  - `driver.rs` — `OsDriver` trait and `MacOsDriver` implementation.
  - `terminal_detect.rs` — Active terminal/session process & cwd inspection.
  - `terminal_spawn.rs` — Launching terminal tabs/windows and shell quoting.
  - `dispatch.rs` — Clipboard paste / Enter dispatch and target mismatch guard.
  - `tests.rs` — macOS module unit tests.
- `watcher/` — File discovery and live updates: `discovery.rs`, `indexer.rs`, `tailer.rs`, `debounce.rs`, `mod.rs`, `tests.rs`.
- `adapters/` — Symmetrical per-harness adapter directories:
  - `common.rs` — Shared XML stripping, title derivation, URI decoding, atomic writes, and modified-file tracking.
  - `handoff.rs` — Shared deterministic prose-only context handoff builder.
  - `antigravity/` — `mod.rs`, `meta.rs`, `parse.rs`, `tests.rs`
  - `claude/` — `mod.rs`, `parse.rs`, `fork.rs`, `tests.rs`
  - `codex/` — `mod.rs`, `meta.rs`, `stream.rs`, `dom.rs`, `fork.rs`, `tests.rs`
  - `cursor/` — `mod.rs`, `meta.rs`, `parse.rs`, `molten.rs`, `tests.rs`

### Frontend (`src/`)

- `App.tsx` — Top-level layout composition only. Put stateful workflows in domain hooks under `src/hooks/`.
- `hooks/` — Domain hooks: `useAppearance.ts`, `useAppUpdater.ts`, `useBranchWorkflow.ts`, `useFileTabs.ts`, `useOverlayEvents.ts`, `useSessionFeed.ts`, `useSessionFeedback.ts`.
- `components/` — Presentation & interaction components (`MarkdownReader.tsx`, `FileViewer.tsx`, `CodeBlock.tsx`, `DraftCommentsSidebar.tsx`, `BranchTree.tsx`, `BranchModal.tsx`, `SettingsModal.tsx`, `TopBar.tsx`, etc.).
- `lib/` — Pure utilities and engines:
  - `domHighlighter.ts` — Unified DOM highlight & selection anchoring engine shared by `MarkdownReader` and `FileViewer`.
  - `anchorEngine.ts`, `feedbackFormatter.ts`, `formatters.ts`, `codeThemes.ts`, `tauriApi.ts`.
- `i18n/` — Bilingual translations (`en.ts`, `zh.ts`, `index.tsx`).
- `types/domain.ts` — TypeScript mirrors of Rust IPC types.

## Coding Conventions & Gotchas

- **Cross-platform Rust test compilation**: In `src-tauri/src/macos/`, gate helper imports used by macOS-only code AND unit tests with `#[cfg(any(target_os = "macos", test))]` (not just `#[cfg(target_os = "macos")]`) so `cargo test` builds cleanly on non-macOS hosts as well.
- **Shared frontend primitives**: Reuse `src/lib/domHighlighter.ts` and `src/components/CodeBlock.tsx` across `MarkdownReader` and `FileViewer` rather than duplicating highlight or syntax-highlighting logic.
- **Bilingual i18n parity**: Every new user-facing UI string must be added to both `src/i18n/en.ts` and `src/i18n/zh.ts` and typed via `I18nKey`.
- **Tauri `include_image!` rebuild trap**: `tauri::include_image!` does not emit Cargo/rustc dependency tracking for the image file. Whenever an asset is embedded with `include_image!`, also reference it via `include_bytes!` in Rust (e.g., `_TRAY_TEMPLATE_ICON_DEP` in `src-tauri/src/tray.rs`) and add `println!("cargo:rerun-if-changed=...");` in `src-tauri/build.rs`.
- **macOS menu bar icon**: `src-tauri/icons/tray-template.png` is a `44×44 px` (@2x Retina) monochrome alpha-silhouette template registered with `TrayIconBuilder::icon_templated(...)` so macOS automatically adapts to Light/Dark mode and wallpaper vibrancy.
- **Version bumps**: Keep all version locations in sync (plus refresh `src-tauri/Cargo.lock` via `cargo check` and update both READMEs):
  1. `package.json`
  2. `src-tauri/Cargo.toml` (and `src-tauri/Cargo.lock`)
  3. `src-tauri/tauri.conf.json`
  4. `src/components/SettingsModal.tsx` (default `appVersion`)
  5. `src/hooks/useAppUpdater.ts` (initial `appVersion` state)
  6. `README.md` & `README.zh-CN.md`

## Development & Verification Commands

Run all checks locally before committing or opening/updating a PR. Rust builds and tests must produce **zero compiler warnings**.

```sh
# Frontend unit tests (Vitest)
pnpm test

# TypeScript typecheck + production bundle
pnpm build

# Rust backend compile check & unit tests (zero warnings)
cd src-tauri && cargo check && cargo test --lib

# Full local Tauri dev app
pnpm tauri dev
```

### Testing Expectations

- Bug fixes in harness parsers/adapters, watcher discovery/indexing, macOS detection/dispatch, or DOM highlighting should include focused unit tests (red-green TDD preferred) in the corresponding `tests.rs` or `*.test.ts(x)` file.
- Never commit real user transcripts, personal paths, or sensitive data in test fixtures—use minimal synthetic fixtures.

## Git & PR Conventions

- Use [Conventional Commits](https://www.conventionalcommits.org/): `feat:`, `fix:`, `refactor:`, `perf:`, `test:`, `docs:`, `chore:`.
- Keep PRs focused and avoid mixing unrelated changes.
- Never commit `.DS_Store`, temporary scratch files, or build artifacts.
