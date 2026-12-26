<a id="readme-top"></a>

<!-- PROJECT SHIELDS -->
[![Contributors][contributors-shield]][contributors-url]
[![Forks][forks-shield]][forks-url]
[![Stargazers][stars-shield]][stars-url]
[![Issues][issues-shield]][issues-url]
[![MIT License][license-shield]][license-url]
[![macOS][macos-shield]][macos-url]

<!-- PROJECT LOGO -->
<br />
<div align="center">
  <a href="https://github.com/wenzhang1/notefork">
    <img src="src-tauri/icons/128x128.png" alt="NoteFork Logo" width="80" height="80">
  </a>

  <h3 align="center">NoteFork</h3>

  <p align="center">
    Google Docs-style inline commenting &amp; non-destructive conversation branching for Claude Code, Codex, Antigravity, and Cursor.
    <br />
    <strong>English</strong> &middot; <a href="README.zh-CN.md">简体中文</a>
    <br />
    <br />
    <a href="https://github.com/wenzhang1/notefork/issues/new?template=bug_report.yml">Report Bug</a>
    &middot;
    <a href="https://github.com/wenzhang1/notefork/issues/new?template=feature_request.yml">Request Feature</a>
    &middot;
    <a href="CONTRIBUTING.md">Contributing</a>
  </p>

  <br />
  <img src="https://github.com/user-attachments/assets/9cf8622a-13e3-4edd-9eca-4622973f2d6b" alt="NoteFork inline review comments demo" width="100%" />
  <p align="center">
    <sub><code>Option+Space</code> to summon &rarr; highlight &amp; leave inline review comments &rarr; 1-click send back to your terminal</sub>
  </p>
</div>

<!-- TABLE OF CONTENTS -->
<details>
  <summary>Table of Contents</summary>
  <ol>
    <li>
      <a href="#about-the-project">About The Project</a>
      <ul>
        <li><a href="#why-notefork">Why NoteFork?</a></li>
        <li><a href="#supported-harnesses">Supported Harnesses</a></li>
        <li><a href="#built-with">Built With</a></li>
      </ul>
    </li>
    <li>
      <a href="#getting-started">Getting Started</a>
      <ul>
        <li><a href="#prerequisites">Prerequisites</a></li>
        <li><a href="#installation">Installation</a></li>
        <li><a href="#macos-accessibility-permission">macOS Accessibility Permission</a></li>
      </ul>
    </li>
    <li>
      <a href="#usage">Usage</a>
      <ul>
        <li><a href="#inline-review-comments">Inline Review Comments</a></li>
        <li><a href="#non-destructive-branching">Non-Destructive Branching</a></li>
        <li><a href="#development--testing">Development &amp; Testing</a></li>
      </ul>
    </li>
    <li><a href="#roadmap">Roadmap</a></li>
    <li><a href="#contributing">Contributing</a></li>
    <li><a href="#license">License</a></li>
    <li><a href="#contact">Contact</a></li>
    <li><a href="#acknowledgments">Acknowledgments</a></li>
  </ol>
</details>

<!-- ABOUT THE PROJECT -->
## About The Project

**NoteFork** is a lightweight macOS global-hotkey overlay companion built with Tauri 2 and Rust. Instead of replacing your favorite AI coding harness—or breaking its native prompt caching and context management—NoteFork reads local session transcripts non-destructively and layers two missing workflows on top:

1. **Google Docs-Style Inline Commenting**: Highlight any phrase across long AI responses, attach multiple inline comments, and send them back to your active terminal or Antigravity window in one batch (`⌘↵`)—no more repetitive copy-pasting.
2. **History Navigation & Non-Destructive Branching**: Browse a reverse-chronological turn outline with context fullness & cache hit badges, jump back to any historical turn, optionally prune middle turns or isolate code in a `git worktree`, and fork a new parallel branch without losing your original thread.

### Why NoteFork?

- **Preserves native harnesses & prompt caching**: Zero LLM API keys or SDK wrappers—your conversations stay inside Claude Code, Codex, Antigravity, and Cursor.
- **Built for huge real-world logs**: SIMD-prefiltered Rust streaming parser, LRU detail cache, incremental tail parsing, windowed turn loading, and lazy step/image rendering handle 270 MB+ Codex rollouts smoothly.
- **Smart context-aware summon & lock**: Press `Option+Space` inside Ghostty, iTerm2, Terminal.app, Warp, WezTerm, Kitty, Alacritty, VS Code, Antigravity, Cursor, or Claude/Codex Desktop and NoteFork automatically focuses the active session—or lock a session/branch to keep it pinned across switches. Every summon reloads the displayed session's latest content from disk (locked sessions included), and a manual **Refresh** button is always available in the reader. Terminal detection also follows in-TUI `/resume` switches, recognizes the Antigravity **`agy` CLI** (including its last-opened conversation per working directory), and picks the most recently active harness when multiple CLIs share the same terminal window.
- **Focused review, file/diff inspection & bookmarking**: Scope comments to the current turn or all turns, check/uncheck individual drafts before sending, keep sent history with one-click re-queue, save `★` bookmarks on key passages, inspect per-turn **Modified Files** cards, and open local Markdown or code files right inside NoteFork (Preview / Source / Turn Diff / Git Diff) with full syntax highlighting, line numbers, and inline commenting.
- **Clean, customizable overlay**: Light / Dark / Follow System / Time-scheduled appearance modes, 9 per-mode code highlight themes, adjustable overlay opacity (`55%–100%`), collapsible sidebars (`⌘[` / `⌘]`), draggable overlay & comment popover, `Cmd/Ctrl+F` in-page search, external browser link handling, auto-refocusing Antigravity/Cursor chat inputs on send, and earlier turns collapsed by default.
- **Bilingual UI**: Switch between English (default) and 中文 anytime.

### Supported Harnesses

| Harness | Local Transcript Source | Inline Comment Dispatch | Non-Destructive Branching | Git Worktree Isolation |
| :--- | :--- | :--- | :--- | :---: |
| **Claude Code** | `~/.claude/projects/**/*.jsonl` | Clipboard + Auto-paste to active terminal / Claude Desktop | Native JSONL fork (inline `/resume <id>` or new terminal window) | Yes |
| **Codex** | `~/.codex/sessions/**/*.jsonl` + `state_5.sqlite` | Clipboard + Auto-paste to active terminal / Codex Desktop | Native JSONL fork (inline `/resume <id>` or new terminal window) | Yes |
| **Antigravity / agy CLI** | `~/.gemini/antigravity{,-cli}/brain/*/transcript.jsonl` + `conversation_summaries.db` | Clipboard + Auto-paste to Antigravity or terminal-hosted `agy` CLI | Prose context handoff (`Cmd+N` + paste in Antigravity, or new `agy` terminal session) | V2 |
| **Cursor / Grok Build** | `~/.cursor/projects/*/agent-transcripts/*/*.jsonl` + `state.vscdb` | Clipboard + Auto-paste to Cursor | Prose context handoff (`Cmd+N` + paste) | V2 |

<p align="right">(<a href="#readme-top">back to top</a>)</p>

### Built With

* [![Tauri][Tauri-badge]][Tauri-url]
* [![Rust][Rust-badge]][Rust-url]
* [![React][React-badge]][React-url]
* [![TypeScript][TypeScript-badge]][TypeScript-url]
* [![TailwindCSS][Tailwind-badge]][Tailwind-url]
* [![SQLite][SQLite-badge]][SQLite-url]

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- GETTING STARTED -->
## Getting Started

Follow these steps to run NoteFork locally from source on macOS.

### Prerequisites

- **macOS 13+** (Apple Silicon or Intel)
- **Xcode Command Line Tools**:
  ```sh
  xcode-select --install
  ```
- **Rust toolchain** (via [rustup](https://rustup.rs/)):
  ```sh
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```
- **Node.js 20+** and **pnpm**:
  ```sh
  npm install -g pnpm
  ```
- **Terminal app** (optional: **Ghostty**, **iTerm2**, or **Terminal.app** — configurable in Settings for launching new CLI branch windows)

### Installation

#### Quick Install (macOS Prebuilt App)

Install the latest release directly into `/Applications` (auto-detects Apple Silicon vs Intel, verifies SHA256, and clears macOS quarantine):

```sh
curl -fsSL https://raw.githubusercontent.com/wenzhang1/notefork/main/scripts/install.sh | bash
```

Pin a specific release tag:

```sh
curl -fsSL https://raw.githubusercontent.com/wenzhang1/notefork/main/scripts/install.sh | bash -s -- --version v0.1.0
```

Or download `.dmg` installers manually from [GitHub Releases](https://github.com/wenzhang1/notefork/releases).

#### Build from Source

1. Clone the repository:
   ```sh
   git clone https://github.com/wenzhang1/notefork.git
   cd notefork
   ```
2. Install frontend dependencies:
   ```sh
   pnpm install
   ```
3. Launch in development mode:
   ```sh
   pnpm tauri dev
   ```
4. Or build a standalone macOS `.app` / `.dmg` bundle:
   ```sh
   pnpm tauri build
   ```

### macOS Accessibility Permission

To let NoteFork automatically paste compiled feedback into your active terminal or AI desktop app (`Cmd+V` via Accessibility APIs):

1. Open **System Settings → Privacy & Security → Accessibility**.
2. Enable **NoteFork** (or your terminal app when running via `pnpm tauri dev`).
3. If permission is not granted, NoteFork keeps the overlay open, copies your feedback to the clipboard, and displays an inline Accessibility banner without losing any draft comments.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- USAGE EXAMPLES -->
## Usage

### Summon & Navigate

- Press **`Option+Space`** (configurable in **Settings**) from anywhere on macOS to toggle the floating overlay.
- Drag the top bar to reposition the overlay (your position is remembered across summons; toggleable in **Settings**), adjust overall overlay opacity (`55%–100%`), switch between **Light / Dark / System / Scheduled** themes, collapse the left/right sidebars (`⌘[` / `⌘]`), and optionally auto-hide when clicking outside.
- Press **`⌘F` / `Ctrl+F`** anytime to search across conversation turns (auto-expanding matching collapsed turns) or inside open Markdown / Source / Diff file tabs.
- Click any external `http(s)` link to open it in your default browser, or click local Markdown/code paths and per-turn **Modified Files** entries to review them in-session with Preview, Source, and Turn/Git Diff modes.
- When summoned from a supported terminal (**Ghostty**, **iTerm2**, **Terminal.app**, **Warp**, **WezTerm**, **Kitty**, **Alacritty**, **VS Code**) or desktop app (**Antigravity**, **Cursor**, **Claude Desktop**, **Codex Desktop**), NoteFork detects the active session and focuses it automatically. Terminal detection follows in-TUI `/resume` session switches, recognizes the Antigravity `agy` CLI running in a terminal, and chooses the most recently active conversation when several harnesses share the same terminal.
- Every summon reloads the displayed session's content from disk and jumps to the newest turn—even when you continue working in the same session, or the session is locked.
- Use the **Lock** button in the top bar, session picker, or branch tree to pin NoteFork to a specific session/branch even when switching between harnesses. Locking only prevents switching sessions; the locked session's latest content still auto-refreshes.
- Use the **session dropdown** to filter by harness (`All / Claude / Codex / AGY / Cursor`) or search by session title, workspace path, or branch label; click the **ID** button anytime to copy a session ID.
- Use the left **Turn Outline** (newest-first) to inspect token context fullness / cache hit rates and jump to any historical turn. The floating **Refresh** button in the reader forces a fresh reload from disk and jumps to the newest turn; the **Latest** button jumps straight back to the bottom.

### Inline Review Comments & Bookmarks

1. Expand any turn and highlight a sentence or code snippet in the assistant's reply.
2. In the popover, either write a review comment and press **`⌘↵`** to save, or click **`★ Bookmark`** (optional note) to save a quick-jump bookmark.
3. Switch the right sidebar between **`Turn #N`**, **`All Turns`**, and **`Bookmarks`**:
   - **Selective dispatch**: every draft comment has a checkbox (all checked by default) plus a **Select all** toggle—only checked drafts are included when sending or copying, while unchecked drafts stay queued.
   - **Sent history**: dispatched comments remain visible under **Sent Comments** and can be moved back to drafts anytime via **Move to Draft**.
   - **Bookmarks**: click the header `★ N` badge or any inline blue `★` highlight badge in the transcript to jump directly to the **Bookmarks** tab.
4. Optionally add a closing note, then press **`⌘↵`** (or click **Send Feedback**) to format and paste the checked comments back into the target host window.
   - **Auto-press Enter** is off by default so you can always review before submitting.
   - A **Session Mismatch Guard** warns you if you switched to a different session than the one currently active in the same harness.

**Demo — In-Session Diff Viewer & Code Line Comments:**

https://github.com/user-attachments/assets/aab52276-8014-4003-8fc7-59f60d983024

### Non-Destructive Branching

1. Click **Branch from Turn #N** on any turn header.
2. Give the branch a label and optional notes.
3. Choose options as needed:
   - **Inline `/resume` vs New Window** (Claude Code & Codex): by default, NoteFork writes the forked JSONL and pastes `/resume <session_id>` directly into your current CLI dialog; check **Open in new terminal window** to spawn a separate window using your configured default terminal.
   - **Context pruning** (Claude Code & Codex): uncheck noisy middle turns (pre-compaction turns are automatically locked to keep JSONL valid).
   - **Git worktree isolation** (Claude Code & Codex): isolate code changes in a companion worktree from either your current working tree or a recent commit, managed under the **Worktrees** drawer.
   - **Context Handoff** (Antigravity & Cursor): select turns to distill into a new chat (`Cmd+N` + paste) with automatic pending-link association, or fork natively inside the client if you prefer. For `agy` CLI sessions, NoteFork opens a fresh terminal session running `agy` and copies the handoff for `Cmd+V`; **Return to Branch** reopens the conversation via `agy --conversation <id>` or switches to the terminal already running it.
   - **Opening prompt**: copied automatically to clipboard for one-keystroke paste once the new session opens.
4. Track, lock, copy session IDs, return to, or delete branches in the left **Branch Tree** (with optional local session file deletion for Claude Code / Codex and duplicate-writer detection).

**Demo — Non-Destructive Fork & Git Worktree Isolation:**

https://github.com/user-attachments/assets/00fa07d1-c87d-4853-a24f-19007481ba73

### Development & Testing

```sh
# Frontend unit tests (Vitest + React Testing Library)
pnpm test

# TypeScript check + Vite production bundle
pnpm build

# Rust backend unit tests (adapters, SQLite store, git worktrees, watcher, commands)
cd src-tauri && cargo test
```

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- ROADMAP -->
## Roadmap

- [x] V1 Core: macOS global-hotkey overlay (`Option+Space`) & menu bar mode
- [x] V1 Core: Read-only adapters for Claude Code, Codex, Antigravity, and Cursor / Grok Build
- [x] V1 Core: Google Docs-style inline annotations with bidirectional highlight anchoring, per-comment checkboxes, and sent history
- [x] V1 Core: Native JSONL branching (Claude/Codex inline `/resume` & new window), context pruning, git worktree isolation, and branch deletion
- [x] V1 Core: Antigravity & Cursor prose context handoff with pending-link association
- [x] V1 Core: Streaming Rust parser, LRU cache, windowed turns, and lazy step/image loading
- [x] V1 Core: Multi-terminal & Desktop host support (Ghostty, iTerm2, Terminal.app, Warp, WezTerm, Kitty, Alacritty, VS Code, Claude/Codex Desktop)
- [x] V1 Core: Highlight bookmarks (`★`), session/branch locking, draggable overlay, blur auto-hide, and scroll-to-bottom navigation
- [x] V1 Core: GitHub Actions CI + automated macOS `.dmg` releases, one-line install script, and in-app auto-updater (`Restart to Update →` + terminal/command fallback)
- [x] V1 Core: English & 中文 interface toggle
- [x] V0.3: In-session Markdown & code/diff viewer with per-turn Modified Files cards, syntax highlighting, line numbers, and inline file annotations
- [x] V0.3: Light / Dark / System / Time-scheduled themes, 9 per-mode code themes, overlay opacity control, collapsible sidebars (`⌘[` / `⌘]`), draggable comment popover, `Cmd/Ctrl+F` search, and auto-focusing GUI chat inputs on send
- [x] V0.3.1: Live refresh reliability — summon always reloads the active/locked session detail and jumps to the newest turn, a manual **Refresh** button forces a fresh reload from disk, and Claude Code transcripts no longer truncate records appended after `last-prompt` checkpoints
- [x] V0.3.2: Accurate terminal session detection & Antigravity `agy` CLI support — tracks in-TUI `/resume` switches for Claude Code and Codex, scans `~/.gemini/antigravity-cli` transcripts/metadata, detects active `agy` CLI sessions in terminals for summon/feedback/handoff/return, and resolves the right session when multiple harnesses run in the same terminal window
- [x] V0.3.3: Architecture modularization, Cursor long-session deduplication & native macOS menu bar icon — modularized Rust backend (domain command/watcher/macos/adapter submodules with isolated unsafe FFI) and React frontend (unified DOM highlighter & domain hooks), filtered Cursor compaction replay duplicates while preserving in-flight replies and deduplicating multi-path transcripts, and introduced an adaptive monochrome macOS menu bar template icon
- [x] V0.3.4: Codex mid-turn compaction fix, comment popover UX & smoother Accessibility re-grant — preserved post-compaction assistant output, tool calls, and lazy step hydration during mid-turn Codex compactions, fixed comment popover drag release on `mouseup` inside the popover, added a **Copy** button and `Cmd/Ctrl+C` shortcut for selected quotes, and streamlined unsigned-update Accessibility re-grant via automatic stale-TCC cleanup and `AXIsProcessTrustedWithOptions` registration
- [ ] Apple Developer ID code signing & notarization for macOS `.dmg` releases
- [ ] Homebrew Cask distribution (`brew install --cask notefork`)
- [ ] Additional harness adapters (e.g. OpenCode)

See the [open issues](https://github.com/wenzhang1/notefork/issues) for a full list of proposed features and known issues.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- CONTRIBUTING -->
## Contributing

Contributions are what make the open source community such an amazing place to learn, inspire, and create. Any contributions you make are **greatly appreciated**.

Please read [CONTRIBUTING.md](CONTRIBUTING.md) for development guidelines.

1. Fork the Project
2. Create your Feature Branch (`git checkout -b feature/amazing-feature`)
3. Commit your Changes (`git commit -m 'feat: add amazing feature'`)
4. Push to the Branch (`git push origin feature/amazing-feature`)
5. Open a Pull Request

### Top contributors

<a href="https://github.com/wenzhang1/notefork/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=wenzhang1/notefork" alt="contrib.rocks image" />
</a>

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- LICENSE -->
## License

Distributed under the MIT License. See [`LICENSE`](LICENSE) for more information.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- CONTACT -->
## Contact

Zhang Wen - [@wenzhang1](https://github.com/wenzhang1)

Project Link: [https://github.com/wenzhang1/notefork](https://github.com/wenzhang1/notefork)

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- ACKNOWLEDGMENTS -->
## Acknowledgments

* [Tauri](https://v2.tauri.app/)
* [Best-README-Template](https://github.com/othneildrew/Best-README-Template)
* [Img Shields](https://shields.io)
* [Ghostty](https://ghostty.org/)

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- MARKDOWN LINKS & IMAGES -->
[contributors-shield]: https://img.shields.io/github/contributors/wenzhang1/notefork.svg?style=for-the-badge
[contributors-url]: https://github.com/wenzhang1/notefork/graphs/contributors
[forks-shield]: https://img.shields.io/github/forks/wenzhang1/notefork.svg?style=for-the-badge
[forks-url]: https://github.com/wenzhang1/notefork/network/members
[stars-shield]: https://img.shields.io/github/stars/wenzhang1/notefork.svg?style=for-the-badge
[stars-url]: https://github.com/wenzhang1/notefork/stargazers
[issues-shield]: https://img.shields.io/github/issues/wenzhang1/notefork.svg?style=for-the-badge
[issues-url]: https://github.com/wenzhang1/notefork/issues
[license-shield]: https://img.shields.io/github/license/wenzhang1/notefork.svg?style=for-the-badge
[license-url]: https://github.com/wenzhang1/notefork/blob/main/LICENSE
[macos-shield]: https://img.shields.io/badge/macOS-13%2B-000000?style=for-the-badge&logo=apple&logoColor=white
[macos-url]: https://github.com/wenzhang1/notefork/releases
[Tauri-badge]: https://img.shields.io/badge/Tauri%202-24C8D8?style=for-the-badge&logo=tauri&logoColor=white
[Tauri-url]: https://v2.tauri.app/
[Rust-badge]: https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white
[Rust-url]: https://www.rust-lang.org/
[React-badge]: https://img.shields.io/badge/React%2019-20232A?style=for-the-badge&logo=react&logoColor=61DAFB
[React-url]: https://react.dev/
[TypeScript-badge]: https://img.shields.io/badge/TypeScript-3178C6?style=for-the-badge&logo=typescript&logoColor=white
[TypeScript-url]: https://www.typescriptlang.org/
[Tailwind-badge]: https://img.shields.io/badge/Tailwind%20CSS%204-06B6D4?style=for-the-badge&logo=tailwindcss&logoColor=white
[Tailwind-url]: https://tailwindcss.com/
[SQLite-badge]: https://img.shields.io/badge/SQLite-003B57?style=for-the-badge&logo=sqlite&logoColor=white
[SQLite-url]: https://www.sqlite.org/
