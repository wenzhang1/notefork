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
    面向 Claude Code、Codex、Antigravity 与 Cursor 的 macOS 悬浮伴侣：像 Google Docs 一样划词批注，无损回溯并分叉对话。
    <br />
    <a href="README.md">English</a> &middot; <strong>简体中文</strong>
    <br />
    <br />
    <a href="https://github.com/wenzhang1/notefork/issues/new?template=bug_report.yml">提交 Bug</a>
    &middot;
    <a href="https://github.com/wenzhang1/notefork/issues/new?template=feature_request.yml">功能建议</a>
    &middot;
    <a href="CONTRIBUTING.md">参与贡献</a>
  </p>

  <br />
  <img src="https://github.com/user-attachments/assets/9cf8622a-13e3-4edd-9eca-4622973f2d6b" alt="NoteFork 内联划词批注演示" width="100%" />
  <p align="center">
    <sub><code>Option+Space</code> 呼出 &rarr; 像 Google Docs 一样划词写多条批注 &rarr; 一键结构化回传终端</sub>
  </p>
</div>

<!-- TABLE OF CONTENTS -->
<details>
  <summary>目录</summary>
  <ol>
    <li>
      <a href="#关于项目">关于项目</a>
      <ul>
        <li><a href="#核心特性">核心特性</a></li>
        <li><a href="#支持的-ai-工具">支持的 AI 工具</a></li>
        <li><a href="#技术栈">技术栈</a></li>
      </ul>
    </li>
    <li>
      <a href="#快速开始">快速开始</a>
      <ul>
        <li><a href="#环境依赖">环境依赖</a></li>
        <li><a href="#安装与运行">安装与运行</a></li>
        <li><a href="#macos-辅助功能权限">macOS 辅助功能权限</a></li>
      </ul>
    </li>
    <li>
      <a href="#使用指南">使用指南</a>
      <ul>
        <li><a href="#内联划词批注">内联划词批注</a></li>
        <li><a href="#无损分叉与代码隔离">无损分叉与代码隔离</a></li>
        <li><a href="#开发与测试">开发与测试</a></li>
      </ul>
    </li>
    <li><a href="#路线图">路线图</a></li>
    <li><a href="#参与贡献">参与贡献</a></li>
    <li><a href="#开源协议">开源协议</a></li>
    <li><a href="#联系方式">联系方式</a></li>
    <li><a href="#致谢">致谢</a></li>
  </ol>
</details>

<!-- ABOUT THE PROJECT -->
## 关于项目

**NoteFork** 是一款基于 Tauri 2 + Rust 打造的轻量级 macOS 全局快捷键悬浮伴侣工具。它**不替代**你正在使用的 AI 编程工具，也不破坏各工具原生的 Prompt Cache 与上下文管理机制，而是通过只读解析本地会话日志，补齐两项高频刚需能力：

1. **Google Docs 式内联批注**：在很长的 AI 回复中直接划选多处段落添加批注，一键汇总并自动粘贴回当前终端或 Antigravity 输入框（`⌘↵`），告别反复复制粘贴。
2. **对话大纲回溯与无损分叉**：按倒序快速浏览历史轮次、上下文占用和缓存命中率，随时回到任意一轮开出一条并行分支（可选裁剪中间轮次或 `git worktree` 代码隔离），原分支完整保留、随时可切回。

### 核心特性

- **零替代、零 API 密钥**：完全复用 Claude Code、Codex、Antigravity 与 Cursor 原生客户端和 Prompt Caching。
- **百兆级大日志依然流畅**：Rust SIMD 预过滤流式解析、LRU 详情缓存、增量尾部追加、按窗口分页加载与步骤/图片懒加载，实测 270MB+ Codex 日志热切换毫秒级响应。
- **上下文感知唤起与会话锁定**：在 Ghostty、iTerm2、Terminal.app、Warp、WezTerm、Kitty、Alacritty、VS Code、Antigravity、Cursor 或 Claude/Codex Desktop 中按下 `Option+Space`，自动定位到当前会话；也可以一键锁定指定会话或分支，跨工具切窗不跑偏。每次唤起都会从磁盘重新加载当前会话的最新内容（锁定会话同样刷新），阅读区还提供手动 **刷新** 按钮。终端检测还能跟随 TUI 内的 `/resume` 会话切换、识别在终端中运行的 Antigravity **`agy` CLI**（按工作目录跟踪最近打开的会话），并在多个 CLI 同时运行于同一终端窗口时选中最近活跃的那个会话。
- **精细批注、文件/Diff 审阅与书签导航**：右侧栏支持「当前轮 / 全部轮次 / 书签」三标签切换，待发送批注支持勾选发送与已发送历史转回；每轮自动汇总「修改的文件」卡片，支持在会话内直接打开 Markdown 与代码文件（预览 / 源码 / 本轮 Diff / Git Diff）并划词添加批注或书签。
- **清爽可定制的悬浮体验**：支持日间 / 夜间 / 跟随系统 / 按时间段自动切换主题、9 套分模式代码高亮主题、整体浮层透明度调节（`55%–100%`）、左右侧边栏折叠（`⌘[` / `⌘]`）、浮层与批注框自由拖动、`⌘F` 页内搜索、外链外部浏览器打开以及 Antigravity/Cursor 失焦自动重新聚焦输入框。
- **中英双语界面**：默认英文，支持一键切换简体中文。

### 支持的 AI 工具

| AI 工具 | 本地日志源 | 批注回传 | 无损分叉 | Git Worktree 代码隔离 |
| :--- | :--- | :--- | :--- | :---: |
| **Claude Code** | `~/.claude/projects/**/*.jsonl` | 剪贴板 + 自动粘贴至唤起终端 / Claude Desktop | 原生 JSONL 分叉（默认当前窗口 `/resume <id>`，可选新终端打开） | 支持 |
| **Codex** | `~/.codex/sessions/**/*.jsonl` + `state_5.sqlite` | 剪贴板 + 自动粘贴至唤起终端 / Codex Desktop | 原生 JSONL 分叉（默认当前窗口 `/resume <id>`，可选新终端打开） | 支持 |
| **Antigravity / agy CLI** | `~/.gemini/antigravity{,-cli}/brain/*/transcript.jsonl` + `conversation_summaries.db` | 剪贴板 + 自动粘贴至 Antigravity 或终端中的 `agy` CLI | 上下文交接（Antigravity 用 `Cmd+N` + 粘贴，`agy` CLI 新开终端会话） | 规划中 |
| **Cursor / Grok Build** | `~/.cursor/projects/*/agent-transcripts/*/*.jsonl` + `state.vscdb` | 剪贴板 + 自动粘贴至 Cursor | 上下文交接（`Cmd+N` + 粘贴） | 规划中 |

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

### 技术栈

* [![Tauri][Tauri-badge]][Tauri-url]
* [![Rust][Rust-badge]][Rust-url]
* [![React][React-badge]][React-url]
* [![TypeScript][TypeScript-badge]][TypeScript-url]
* [![TailwindCSS][Tailwind-badge]][Tailwind-url]
* [![SQLite][SQLite-badge]][SQLite-url]

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- GETTING STARTED -->
## 快速开始

### 环境依赖

- **macOS 13+**（支持 Apple Silicon 与 Intel）
- **Xcode Command Line Tools**：
  ```sh
  xcode-select --install
  ```
- **Rust 工具链**（通过 [rustup](https://rustup.rs/) 安装）：
  ```sh
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```
- **Node.js 20+** 与 **pnpm**：
  ```sh
  npm install -g pnpm
  ```
- **终端应用**（可选：**Ghostty**、**iTerm2** 或 **Terminal.app**，可在设置中选择默认终端用于新窗口拉起分支）

### 安装与运行

#### 一键安装（macOS 预编译版，推荐）

直接从 GitHub Releases 下载并安装到 `/Applications`（自动识别 Apple Silicon / Intel、校验 SHA256 并自动清理 macOS 隔离属性）：

```sh
curl -fsSL https://raw.githubusercontent.com/wenzhang1/notefork/main/scripts/install.sh | bash
```

如需固定指定版本：

```sh
curl -fsSL https://raw.githubusercontent.com/wenzhang1/notefork/main/scripts/install.sh | bash -s -- --version v0.1.0
```

也可前往 [GitHub Releases](https://github.com/wenzhang1/notefork/releases) 手动下载 `.dmg` 安装包。

#### 从源码构建

1. 克隆仓库：
   ```sh
   git clone https://github.com/wenzhang1/notefork.git
   cd notefork
   ```
2. 安装前端依赖：
   ```sh
   pnpm install
   ```
3. 启动开发模式：
   ```sh
   pnpm tauri dev
   ```
4. 或打包本地 macOS `.app` / `.dmg` 安装包：
   ```sh
   pnpm tauri build
   ```

### macOS 辅助功能权限

如需使用一键自动粘贴功能（通过 macOS Accessibility API 发送 `Cmd+V` 到当前终端或 AI 桌面客户端）：

1. 打开 **系统设置 → 隐私与安全性 → 辅助功能**。
2. 勾选 **NoteFork**（若使用 `pnpm tauri dev` 运行，则勾选对应终端应用）。
3. 未授予权限时浮层不会关闭，内容会自动复制到剪贴板并弹出权限引导条，所有待发送批注均完整保留。

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- USAGE EXAMPLES -->
## 使用指南

### 唤起与切换

- 任意界面按 **`Option+Space`**（可在「设置」中自定义）唤出或隐藏悬浮窗。
- 拖动顶部栏空白区域即可自由移动浮层（会自动记住位置，可在设置中开关），支持调节整体浮层透明度（`55%–100%`）、切换「日间 / 夜间 / 跟随系统 / 按时间段」主题、折叠左右侧边栏（`⌘[` / `⌘]`）以及配置「点击浮层外部自动关闭」。
- 随时按 **`⌘F` / `Ctrl+F`** 在会话内容（自动展开命中的折叠轮次）或已打开的 Markdown / 源码 / Diff 文件标签页中进行页内搜索。
- 点击外部 `http(s)` 链接会直接在系统默认浏览器中打开；点击对话中的本地 Markdown/代码路径或每轮「修改的文件」卡片，即可在会话内以预览、源码或本轮/Git Diff 模式审阅并划词批注。
- 在支持的终端（**Ghostty**、**iTerm2**、**Terminal.app**、**Warp**、**WezTerm**、**Kitty**、**Alacritty**、**VS Code**）或桌面客户端（**Antigravity**、**Cursor**、**Claude Desktop**、**Codex Desktop**）中唤出时，NoteFork 会自动识别并切换到当前会话。终端检测会跟随 TUI 内的 `/resume` 会话切换、识别终端中运行的 Antigravity `agy` CLI，并在多个工具同时运行于同一终端时选择最近活跃的会话。
- 每次唤起都会从磁盘重新加载当前会话的内容并跳转到最新轮次——即使你仍在同一个会话里继续工作，或该会话已被锁定。
- 点击顶部栏、会话列表或分支树上的 **锁定** 按钮，即可固定停留在当前会话/分支，切换其他工具再呼出也不会跳转。锁定只阻止切换会话，锁定会话的最新内容仍会自动刷新。
- 顶部会话下拉框支持按工具筛选（`全部 / Claude / Codex / AGY / Cursor`）以及按标题、工作区路径或分支名搜索；点击 **`ID`** 按钮可一键复制会话 ID。
- 左侧「对话大纲」倒序展示全部轮次、上下文 Token 与缓存命中率；阅读区右下角提供悬浮的 **刷新** 与 **回到底部** 按钮——「刷新」会强制从磁盘重新读取会话最新内容并跳到最新轮，「回到底部」一键返回底部。

### 内联划词批注与书签

1. 在中间阅读区展开目标轮次，划选助手回复中的任意文字或代码片段。
2. 在弹窗中输入修改意见按 **`⌘↵`** 保存为批注，或点击 **`★ 加为书签`**（备注可选）收藏重要段落。
3. 右侧栏支持 **`当前轮`**、**`全部轮次`**、**`书签`** 三个标签页切换：
   - **勾选发送**：每条待发送批注均带勾选框（默认全选），并支持一键全选/取消；发送与复制仅包含勾选的批注，未勾选的会继续保留在待发送队列。
   - **已发送历史**：发送后的批注会保留在「已发送批注」区域，并支持一键「转回待发」重新编辑或重发。
   - **书签快速跳转**：点击侧栏顶部 `★ N` 徽标或正文中蓝色 `★` 书签角标，都会直接切到「书签」栏并高亮定位。
4. 可在右侧填写「补充说明」，按 **`⌘↵`** 一键排版并粘贴回目标宿主窗口。
   - 默认关闭「自动按回车发送」，方便确认后再提交。
   - 内置「会话不一致保护」，防止同一工具内把 A 会话的批注误贴进 B 会话。

**演示 —— 会话内 Diff 预览与代码行批注：**

https://github.com/user-attachments/assets/aab52276-8014-4003-8fc7-59f60d983024

### 无损分叉与代码隔离

1. 点击任意轮次右上角的 **「从第 #N 轮分叉」**。
2. 填写分支名称与可选备注。
3. 按需开启高级选项：
   - **当前窗口 `/resume` 或新终端打开**（Claude Code / Codex）：默认直接向当前对话框粘贴 `/resume <session_id>` 切换分支；勾选「在新终端窗口中打开」则使用设置中的默认终端拉起独立窗口。
   - **上下文裁剪**（Claude Code / Codex）：勾选剔除走偏的中间轮次（压缩边界前的轮次会自动锁定以保证 JSONL 合法）。
   - **Git Worktree 代码隔离**（Claude Code / Codex）：基于当前工作区或历史提交创建独立工作树，可在顶部「工作树」面板统一查看与清理。
   - **上下文交接**（Antigravity / Cursor）：勾选需保留的轮次粘贴至新对话（`Cmd+N` + 粘贴）并自动检测关联，也可按提示在客户端内手动 Fork。对 `agy` CLI 会话，NoteFork 会新开一个运行 `agy` 的终端窗口并复制交接内容，按 `Cmd+V` 粘贴即可；「回到此分支」会通过 `agy --conversation <id>` 打开对应会话，或切回已在运行它的终端。
   - **首条提示词**：启动分支时自动复制到剪贴板，会话加载后按 `Cmd+V` 即可发出。
4. 在左侧「分支树」中随时切换、锁定、复制 ID、回到分支或删除分支（Claude Code / Codex 删除时可选是否同时删除本地会话文件，Antigravity / Cursor 始终只读），内置重复写入检测避免冲突。

**演示 —— 无损会话分叉与 Git Worktree 代码隔离：**

https://github.com/user-attachments/assets/00fa07d1-c87d-4853-a24f-19007481ba73

### 开发与测试

```sh
# 前端单元测试（Vitest + React Testing Library）
pnpm test

# TypeScript 类型检查 + Vite 生产构建
pnpm build

# Rust 后端单元测试（各端解析器、SQLite、git worktree、文件监听、命令层）
cd src-tauri && cargo test
```

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- ROADMAP -->
## 路线图

- [x] V1 核心：macOS 全局快捷键悬浮窗（`Option+Space`）与菜单栏常驻模式
- [x] V1 核心：Claude Code、Codex、Antigravity 与 Cursor / Grok Build 只读适配器与真实标题/图片解析
- [x] V1 核心：Google Docs 式内联批注、双向高亮锚定、勾选发送与已发送历史
- [x] V1 核心：原生 JSONL 分叉（Claude/Codex 当前窗口 `/resume` 及新终端打开）、上下文裁剪、git worktree 代码隔离与分支删除
- [x] V1 核心：Antigravity 与 Cursor 上下文交接与待关联会话提示
- [x] V1 核心：Rust SIMD 流式解析、LRU 缓存、按轮窗口分页与步骤/图片懒加载
- [x] V1 核心：多终端与桌面端适配（Ghostty、iTerm2、Terminal.app、Warp、WezTerm、Kitty、Alacritty、VS Code、Claude/Codex Desktop）
- [x] V1 核心：划词书签（`★`）、会话/分支锁定、浮层拖动、失焦自动隐藏与回到底部导航
- [x] V1 核心：GitHub Actions CI + macOS `.dmg` 自动发布、一键安装脚本与应用内自动更新（`重启并更新 →` + 终端/命令兜底）
- [x] V1 核心：中英双语界面切换
- [x] V0.3：会话内 Markdown 与代码/Diff 预览器、每轮「修改的文件」卡片、语法高亮、行号与文件内联批注
- [x] V0.3：日间/夜间/跟随系统/按时间段外观主题、9 套分模式代码主题、浮层透明度调节、左右栏折叠（`⌘[` / `⌘]`）、批注框拖动、`⌘F` 页内搜索与 GUI 输入框失焦自动聚焦
- [x] V0.3.1：实时刷新可靠性修复 —— 呼出时始终重新加载当前/锁定会话详情并跳转到最新轮次，新增阅读区 **刷新** 按钮强制从磁盘重新读取，修复 Claude Code 在 `last-prompt` 快照之后追加记录被截断的问题
- [x] V0.3.2：终端会话精准识别与 Antigravity `agy` CLI 支持 —— 跟随 Claude Code / Codex 在 TUI 内 `/resume` 切换后的当前会话，扫描 `~/.gemini/antigravity-cli` 的会话日志与元数据，识别终端中的 `agy` CLI 活跃会话并支持唤起定位、批注回传、上下文交接与回到分支，在同一终端运行多个工具时选中最近活跃的会话
- [x] V0.3.3：架构模块化重构、Cursor 长对话去重与原生 macOS 状态栏图标 —— 拆分 Rust 后端（命令/监听/macOS 底层 FFI 隔离/四端对称适配器子模块）与前端（统一 DOM 高亮引擎与领域 Hooks），修复 Cursor 上下文压缩导致的重复 user 轮次与多路径会话重复，并升级为自适应深浅色模式的 macOS 单色模板状态栏图标
- [x] V0.3.4：Codex 轮中压缩解析修复、批注弹窗体验升级与更新后辅助功能重授优化 —— 修复 Codex 轮次中途触发压缩后丢弃后续回复与工具调用的问题并优化跨压缩步骤懒加载，修复拖动批注弹窗松手无法放下的问题，为批注弹窗新增选中文本「复制」按钮与 `⌘C / Ctrl+C` 快捷复制，并在未签名版本升级时自动清理失效 TCC 僵尸条目与一键自动注册辅助功能列表
- [ ] Apple Developer ID 签名与公证的 macOS `.dmg` 发布
- [ ] Homebrew Cask 分发（`brew install --cask notefork`）
- [ ] 更多 AI 编程工具适配（如 OpenCode）

更多计划与已知问题请查看 [Issues](https://github.com/wenzhang1/notefork/issues)。

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- CONTRIBUTING -->
## 参与贡献

欢迎任何形式的贡献！提交 PR 前请先阅读 [CONTRIBUTING.md](CONTRIBUTING.md)。

1. Fork 本仓库
2. 创建特性分支（`git checkout -b feature/amazing-feature`）
3. 提交更改（`git commit -m 'feat: add amazing feature'`）
4. 推送分支（`git push origin feature/amazing-feature`）
5. 发起 Pull Request

### 贡献者

<a href="https://github.com/wenzhang1/notefork/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=wenzhang1/notefork" alt="contrib.rocks image" />
</a>

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- LICENSE -->
## 开源协议

基于 MIT 协议开源，详见 [`LICENSE`](LICENSE)。

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- CONTACT -->
## 联系方式

Zhang Wen - [@wenzhang1](https://github.com/wenzhang1)

项目地址：[https://github.com/wenzhang1/notefork](https://github.com/wenzhang1/notefork)

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- ACKNOWLEDGMENTS -->
## 致谢

* [Tauri](https://v2.tauri.app/)
* [Best-README-Template](https://github.com/othneildrew/Best-README-Template)
* [Img Shields](https://shields.io)
* [Ghostty](https://ghostty.org/)

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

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
