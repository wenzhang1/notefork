## Summary

<!-- Briefly describe what this PR changes and why. -->

## Related Issue

<!-- Closes #123 or Related to #123 (if applicable) -->

## Type of Change

- [ ] Bug fix (`fix:`)
- [ ] New feature (`feat:`)
- [ ] Performance improvement (`perf:`)
- [ ] Refactoring / Maintenance (`refactor:` / `chore:`)
- [ ] Documentation (`docs:`)

## Harnesses / Hosts Affected

- [ ] Claude Code
- [ ] Codex
- [ ] Antigravity
- [ ] Cursor / Grok Build
- [ ] General UI / macOS Overlay

## Verification Checklist

- [ ] `pnpm test` passes locally
- [ ] `pnpm build` (`tsc --noEmit && vite build`) passes cleanly
- [ ] `cd src-tauri && cargo test` passes with zero compiler warnings
- [ ] Existing harness transcripts / SQLite databases remain strictly read-only (`SQLITE_OPEN_READ_ONLY`)
- [ ] Updated `README.md` / `README.zh-CN.md` and i18n (`en.ts` / `zh.ts`) if user-facing behavior changed

## Screenshots / Notes (optional)

<!-- Add before/after screenshots or manual verification notes for UI/UX changes. -->
