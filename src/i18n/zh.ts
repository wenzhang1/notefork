import type { I18nKey } from "./en";

export const zh = {
  // App & TopBar
  "app.name": "NoteFork",
  "topBar.filter.all": "全部",
  "topBar.filter.claude": "Claude",
  "topBar.filter.codex": "Codex",
  "topBar.filter.antigravity": "AGY",
  "topBar.sessionPlaceholder": "选择一个会话...",
  "topBar.searchSessions": "搜索会话...",
  "topBar.noSessions": "未找到会话",
  "topBar.loadingMore": "正在加载更多...",
  "topBar.loadMore": "加载更多 (+10)",
  "topBar.showingCount": "已显示 {shown} / {total} 条",
  "topBar.summonedFrom": "唤起来自 {app}",
  "topBar.langToggle": "EN / 中文",
  "topBar.worktrees": "工作树",
  "topBar.settings": "设置",
  "topBar.hideOverlay": "隐藏 ({key})",

  // Branch Tree
  "branchTree.title": "分支树",
  "branchTree.empty": "暂无分支",
  "branchTree.rootLabel": "主线",
  "branchTree.currentBadge": "当前",
  "branchTree.worktreeBadge": "WT",
  "branchTree.returnToBranch": "回到此分支",
  "branchTree.editMeta": "编辑分支信息",
  "branchTree.kind.native_fork": "原生分叉",
  "branchTree.kind.context_handoff": "上下文交接",
  "branchTree.notesPlaceholder": "分支备注...",

  // Turn Outline
  "turnOutline.title": "对话大纲 ({count})",
  "turnOutline.empty": "该会话暂无对话轮次",
  "turnOutline.searchPlaceholder": "筛选轮次...",
  "turnOutline.compactionBadge": "压缩前",
  "turnOutline.truncatedBadge": "已截断",
  "turnOutline.commentCount": "{count}",
  "turn.ctxBadge": "{ctx} 上下文 · {cache}% 缓存",
  "turn.ctxOnlyBadge": "{ctx} 上下文",
  "turn.tokensTooltip": "最近输入：{input} · 缓存命中：{cache} · 输出：{output}",

  // Markdown Reader
  "reader.empty": "请从顶部栏选择一个会话开始批注或分叉。",
  "reader.loading": "正在加载会话...",
  "reader.loadEarlier": "加载更早轮次 (+{count})",
  "reader.loadNewer": "加载更新轮次 (+{count})",
  "reader.loadingTurns": "正在加载轮次...",
  "reader.loadingSteps": "正在加载步骤...",
  "reader.windowStatus": "当前显示第 {start}–{end} 轮（共 {total} 轮）",
  "reader.expandTurn": "展开第 {index} 轮",
  "reader.collapseTurn": "折叠第 {index} 轮",
  "reader.turnHeader": "第 {index} 轮",
  "reader.userLabel": "用户",
  "reader.assistantLabel": "助手",
  "reader.intermediateSteps": "中间步骤 ({count})",
  "reader.toolCalls": "{count} 次工具调用",
  "reader.toolCallSingle": "1 次工具调用",
  "reader.thinking": "思考过程",
  "reader.toolError": "错误",
  "reader.toolInput": "输入",
  "reader.toolOutput": "输出",
  "reader.branchFromTurn": "从第 {index} 轮分叉",
  "reader.truncatedWarning": "该轮次完整记录不可用，当前显示截断预览。",
  "reader.copyCode": "复制",
  "reader.copied": "已复制",

  // Comment Popover
  "commentPopover.addTitle": "添加批注",
  "commentPopover.editTitle": "编辑批注",
  "commentPopover.placeholder": "输入针对选中内容的修改意见...",
  "commentPopover.save": "保存 (⌘↵)",
  "commentPopover.cancel": "取消 (Esc)",
  "commentPopover.addAction": "+ 添加批注 (⌘↵)",

  // Draft Comments Sidebar
  "draft.title": "待发送批注 ({count})",
  "draft.empty": "在右侧回复中划选任意文本即可添加内联批注。",
  "draft.turnTag": "第 {index} 轮",
  "draft.locate": "定位",
  "draft.edit": "编辑",
  "draft.delete": "删除",
  "draft.extraNoteLabel": "补充说明（可选）",
  "draft.extraNotePlaceholder": "添加整体修改要求或补充说明...",
  "draft.autoEnter": "自动按回车发送",
  "draft.autoEnterHint": "默认仅粘贴不提交；开启后将自动回车提交。",
  "draft.send": "发送批注 (⌘↵)",
  "draft.sendTo": "发送到 {app} (⌘↵)",
  "draft.copyOnly": "复制批注",
  "draft.sentCount": "已发送 {count} 条",

  // Mismatch Guard
  "mismatch.title": "检测到会话不一致",
  "mismatch.message": "当前查看的会话与唤起 NoteFork 时 {app} 所在的会话不同。",
  "mismatch.copyClipboard": "仅复制到剪贴板",
  "mismatch.pasteAnyway": "仍然粘贴",
  "mismatch.cancel": "取消",

  // Accessibility Banner
  "accessibility.title": "自动粘贴需要辅助功能权限",
  "accessibility.message":
    "批注已复制到剪贴板。授予辅助功能权限后，NoteFork 可直接自动粘贴到目标窗口。",
  "accessibility.openSettings": "打开辅助功能设置",
  "accessibility.dismiss": "关闭",

  // Branch Modal
  "branchModal.title": "从第 {index} 轮创建分支",
  "branchModal.defaultLabel": "从第 #{index} 轮分叉",
  "branchModal.label": "分支名称",
  "branchModal.labelPlaceholder": "例如 try-grpc（默认：从第 #{index} 轮分叉）",
  "branchModal.notes": "分支备注（可选）",
  "branchModal.notesPlaceholder": "记录这条分支要探索的方向或目标...",
  "branchModal.pruningTitle": "上下文裁剪（第 1–{index} 轮）",
  "branchModal.compactionLocked": "压缩边界之前的轮次已锁定，以确保 JSONL 结构合法",
  "branchModal.lockedBadge": "已锁定",
  "branchModal.targetTurnBadge": "目标轮次",
  "branchModal.cacheWarning":
    "裁剪中间轮次可精简上下文，但被裁剪轮次之后的 Prompt Cache 将重新计算。",
  "branchModal.handoffTurnsTitle": "选择要纳入 Antigravity 交接的轮次",
  "branchModal.handoffBudgetWarning":
    "当前交接内容超出建议字符预算（{chars} 字符），建议取消勾选较早的轮次。",
  "branchModal.latestForkHint": "从最新一轮分叉时，将向 Antigravity 粘贴 /fork。",
  "branchModal.worktreeToggle": "在独立 git worktree 中隔离代码",
  "branchModal.worktreeDisabledAntigravity":
    "V1 中 worktree 代码隔离仅支持 Claude Code 与 Codex。",
  "branchModal.worktreeNotGitRepo": "当前工作目录不是 Git 仓库。",
  "branchModal.worktreeBaseCurrent": "当前工作区（HEAD + 未提交更改）",
  "branchModal.worktreeBaseCommit": "指定历史 Git 提交",
  "branchModal.worktreeCommitPlaceholder": "选择一个提交...",
  "branchModal.noCommits": "未找到提交记录",
  "branchModal.attachDrafts": "附加 {count} 条待发送批注",
  "branchModal.openingPrompt": "新分支首条提示词（可选）",
  "branchModal.openingPromptPlaceholder":
    "启动分支时会自动复制到剪贴板 — 加载完成后按 Cmd+V 粘贴。",
  "branchModal.launch": "创建并启动分支",
  "branchModal.launching": "启动中...",
  "branchModal.cancel": "取消",

  // Pending Link Banner
  "pendingLink.title": "检测到新的 Antigravity 会话",
  "pendingLink.message": "是否将新创建的 Antigravity 对话关联到分支“{label}”？",
  "pendingLink.selectCandidate": "候选会话",
  "pendingLink.noCandidate": "正在等待新的 Antigravity 对话出现...",
  "pendingLink.confirm": "确认关联",
  "pendingLink.dismiss": "忽略",

  // Worktree Manager
  "worktrees.title": "关联工作树",
  "worktrees.loading": "正在加载工作树...",
  "worktrees.empty": "暂无由 NoteFork 创建的 git worktree。",
  "worktrees.dirty": "有未提交更改（{count} 项）",
  "worktrees.clean": "工作区干净",
  "worktrees.missing": "目录不存在",
  "worktrees.branchLabel": "Git 分支：{branch}",
  "worktrees.baseRef": "基线：{ref}",
  "worktrees.revealFinder": "在访达中显示",
  "worktrees.openGhostty": "在 Ghostty 中打开",
  "worktrees.remove": "移除",
  "worktrees.forceRemove": "强制移除",
  "worktrees.confirmForceRemove":
    "该工作树有 {count} 项未提交更改，确定要强制移除吗？",
  "worktrees.confirmForceRemoveFailed":
    "移除失败。是否仍要强制删除此工作区？",
  "worktrees.close": "关闭",

  // Settings Modal
  "settings.title": "设置",
  "settings.language": "界面语言",
  "settings.languageEn": "English",
  "settings.languageZh": "中文 (Chinese)",
  "settings.hotkey": "全局快捷键",
  "settings.hotkeyHint": "示例：Option+Space、Cmd+Shift+K",
  "settings.hotkeyRequired": "全局快捷键不能为空。",
  "settings.autoEnter": "发送批注时默认自动按回车",
  "settings.hideDockIcon": "隐藏程序坞图标（仅保留菜单栏）",
  "settings.templateEn": "批注发送模板（英文）",
  "settings.templateZh": "批注发送模板（中文）",
  "settings.templateHint": "可用变量：{{items}}、{{note}}",
  "settings.resetTemplates": "恢复默认模板",
  "settings.save": "保存设置",
  "settings.saving": "保存中...",
  "settings.cancel": "取消",

  // Toasts & Common
  "toast.feedbackSent": "批注已粘贴到 {app}。",
  "toast.feedbackCopied": "批注已复制到剪贴板。",
  "toast.openingPromptCopied": "首条提示词已复制 — 会话加载后按 Cmd+V 粘贴。",
  "toast.branchLaunched": "分支已启动。",
  "toast.alreadyRunning": "该分支会话已在运行 — 已切换到 {app}。",
  "toast.settingsSaved": "设置已保存。",
  "toast.worktreeRemoved": "工作树已移除。",
  "toast.branchLinked": "已将 Antigravity 会话关联到分支“{label}”。",
  "toast.error": "操作失败：{error}",
  "common.close": "关闭",
  "common.save": "保存",
  "common.cancel": "取消",
} as const satisfies Record<I18nKey, string>;

// Compile-time check ensuring zh has no extra keys absent from en.
const _assertExactKeys: Record<keyof typeof zh, string> = {} as Record<I18nKey, string>;
void _assertExactKeys;
