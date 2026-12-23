# Contributing to NoteFork

Thank you for considering contributing to **NoteFork**!

## Development Setup

```sh
git clone https://github.com/wenzhang1/notefork.git
cd notefork
pnpm install
pnpm tauri dev
```

## Core Principles

1. **Never mutate original harness files unintentionally**: NoteFork treats existing Claude Code, Codex, Antigravity, and Cursor transcripts and SQLite databases as strictly read-only (`SQLITE_OPEN_READ_ONLY`). Forks always create brand-new session files atomically, and local file cleanup on branch deletion is strictly opt-in for Claude Code / Codex forks only.
2. **Zero external LLM API/SDK dependencies**: NoteFork is a lightweight local companion that preserves each harness's native prompt caching and context management.
3. **Keep large sessions fast**: Avoid loading entire multi-hundred-MB JSONL files during session listing or rendering unexpanded turns in the DOM.

## Pull Request Checklist

Before opening a pull request, please make sure all checks pass:

```sh
# Frontend unit tests
pnpm test

# TypeScript check + production build
pnpm build

# Rust backend unit tests (zero compiler warnings)
cd src-tauri && cargo test
```

Use clear, conventional commit messages (`feat:`, `fix:`, `perf:`, `docs:`, `refactor:`, `test:`).
