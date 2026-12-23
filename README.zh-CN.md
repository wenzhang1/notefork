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
    <a href="https://github.com/wenzhang1/notefork/issues/new?labels=bug">提交 Bug</a>
    &middot;
    <a href="https://github.com/wenzhang1/notefork/issues/new?labels=enhancement">功能建议</a>
    &middot;
    <a href="CONTRIBUTING.md">参与贡献</a>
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

- **零替代、零 API 密钥**：完全复用 Claude Code、Codex 与 Antigravity 原生客户端和 Prompt Caching。
- **百兆级大日志依然流畅**：Rust SIMD 预过滤流式解析、LRU 详情缓存、增量尾部追加、按窗口分页加载与步骤/图片懒加载，实测 270MB+ Codex 日志热切换毫秒级响应。
- **上下文感知唤起**：在 Antigravity 或 Ghostty（运行 `claude` / `codex`）中按下 `Option+Space`，自动定位并切换到当前正在进行的会话。
- **干净的阅读体验**：支持展示用户上传/粘贴的图片并点击灯箱放大；自动过滤各端 Subagent 子代理会话，折叠系统回调通知，历史轮次默认折叠按需展开。
- **中英双语界面**：默认英文，支持一键切换简体中文。

### 支持的 AI 工具

| AI 工具 | 本地日志源 | 批注回传 | 无损分叉 | Git Worktree 代码隔离 |
| :--- | :--- | :--- | :--- | :---: |
| **Claude Code** | `~/.claude/projects/**/*.jsonl` | 剪贴板 + 自动粘贴至 Ghostty | 原生 JSONL 分叉 + `claude --resume` | 支持 |
| **Codex** | `~/.codex/sessions/**/*.jsonl` + `state_5.sqlite` | 剪贴板 + 自动粘贴至 Ghostty | 原生 JSONL 分叉 + `codex resume` | 支持 |
| **Antigravity** | `~/.gemini/antigravity/brain/*/transcript.jsonl` + `conversation_summaries.db` | 剪贴板 + 自动粘贴至 Antigravity | `/fork`（最新轮）或上下文交接 | 规划中 |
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
- **Ghostty**（可选，推荐安装以支持 Claude Code / Codex 分叉自动拉起）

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

如需使用一键自动粘贴功能（通过 macOS Accessibility API 发送 `Cmd+V` 到 Ghostty 或 Antigravity）：

1. 打开 **系统设置 → 隐私与安全性 → 辅助功能**。
2. 勾选 **NoteFork**（若使用 `pnpm tauri dev` 运行，则勾选对应终端应用）。
3. 未授予权限时会自动降级为「仅复制到剪贴板」，所有草稿批注均不会丢失。

<p align="right">(<a href="#readme-top">返回顶部</a>)</p>

<!-- USAGE EXAMPLES -->
## 使用指南

### 唤起与切换

- 任意界面按 **`Option+Space`**（可在「设置」中自定义）唤出或隐藏悬浮窗。
- 在 **Ghostty** 或 **Antigravity** 中唤出时，NoteFork 会自动识别并切换到当前会话。
- 顶部会话下拉框支持按工具筛选（`全部 / Claude / Codex / AGY`）以及按标题、工作区路径或分支名搜索。
- 左侧「对话大纲」倒序展示全部轮次、上下文 Token 与缓存命中率，点击即直达并展开对应轮次。

### 内联划词批注

1. 在中间阅读区展开目标轮次，划选助手回复中的任意文字或代码片段。
2. 在弹出的批注框中输入修改意见，按 **`⌘↵`** 保存。
3. 可跨多段、多轮次连续添加批注；正文高亮角标与右侧「待发送批注」卡片支持双向点击定位。
4. 可在右侧填写「补充说明」，按 **`⌘↵`** 一键排版并粘贴回原对话窗口。
   - 默认关闭「自动按回车发送」，方便确认后再提交。
   - 内置「会话不一致保护」，防止把 A 会话的批注误贴进 B 会话。

### 无损分叉与代码隔离

1. 点击任意轮次右上角的 **「从第 #N 轮分叉」**。
2. 填写分支名称与可选备注。
3. 按需开启高级选项：
   - **上下文裁剪**（Claude Code / Codex）：勾选剔除走偏的中间轮次（压缩边界前的轮次会自动锁定以保证 JSONL 合法）。
   - **Git Worktree 代码隔离**（Claude Code / Codex）：基于当前工作区或历史提交创建独立工作树，可在顶部「工作树」面板统一查看与清理。
   - **首条提示词**：启动分支时自动复制到剪贴板，会话加载后按 `Cmd+V` 即可发出。
4. 在左侧「分支树」中随时查看并切回任意历史分支，内置重复写入检测，避免同一会话被两个终端同时打开。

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
- [x] V1 核心：Claude Code、Codex、Antigravity 只读适配器与真实标题/图片解析
- [x] V1 核心：Google Docs 式内联批注与双向高亮锚定
- [x] V1 核心：原生 JSONL 分叉（Claude/Codex）、上下文裁剪与 git worktree 代码隔离
- [x] V1 核心：Antigravity `/fork` 与上下文交接、待关联会话提示
- [x] V1 核心：Rust SIMD 流式解析、LRU 缓存、按轮窗口分页与步骤/图片懒加载
- [x] V1 核心：中英双语界面切换
- [ ] GitHub Actions 自动化构建与签名公证的 macOS `.dmg` 发布（Apple Silicon + Intel）
- [ ] Homebrew Cask 分发（`brew install --cask notefork`）
- [ ] Tauri 应用内自动更新
- [ ] 更多终端适配（iTerm2、WezTerm、Warp、Terminal.app）
- [ ] 更多 AI 编程工具适配（Cursor、OpenCode）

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
