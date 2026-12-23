export const en = {
  // App & TopBar
  "app.name": "NoteFork",
  "topBar.filter.all": "All",
  "topBar.filter.claude": "Claude",
  "topBar.filter.codex": "Codex",
  "topBar.filter.antigravity": "AGY",
  "topBar.sessionPlaceholder": "Select a session...",
  "topBar.searchSessions": "Search sessions...",
  "topBar.noSessions": "No sessions found",
  "topBar.loadingMore": "Loading more...",
  "topBar.loadMore": "Load more (+10)",
  "topBar.showingCount": "Showing {shown} of {total}",
  "topBar.summonedFrom": "Summoned from {app}",
  "topBar.langToggle": "EN / 中文",
  "topBar.worktrees": "Worktrees",
  "topBar.settings": "Settings",
  "topBar.hideOverlay": "Hide ({key})",

  // Branch Tree
  "branchTree.title": "Branch Tree",
  "branchTree.empty": "No branches yet",
  "branchTree.rootLabel": "main",
  "branchTree.currentBadge": "current",
  "branchTree.worktreeBadge": "WT",
  "branchTree.returnToBranch": "Return to Branch",
  "branchTree.editMeta": "Edit branch info",
  "branchTree.kind.native_fork": "Native Fork",
  "branchTree.kind.context_handoff": "Context Handoff",
  "branchTree.notesPlaceholder": "Branch notes...",

  // Turn Outline
  "turnOutline.title": "Turn Outline ({count})",
  "turnOutline.empty": "No turns in this session",
  "turnOutline.searchPlaceholder": "Filter turns...",
  "turnOutline.compactionBadge": "Pre-compaction",
  "turnOutline.truncatedBadge": "Truncated",
  "turnOutline.commentCount": "{count}",
  "turn.ctxBadge": "{ctx} ctx · {cache}% cache",
  "turn.ctxOnlyBadge": "{ctx} ctx",
  "turn.tokensTooltip": "Last input: {input} · Cache read: {cache} · Output: {output}",

  // Markdown Reader
  "reader.empty": "Select a session from the top bar to begin reviewing.",
  "reader.loading": "Loading session...",
  "reader.loadEarlier": "Load earlier turns (+{count})",
  "reader.loadNewer": "Load newer turns (+{count})",
  "reader.loadingTurns": "Loading turns...",
  "reader.loadingSteps": "Loading steps...",
  "reader.windowStatus": "Showing turns #{start}–#{end} of {total}",
  "reader.expandTurn": "Expand Turn #{index}",
  "reader.collapseTurn": "Collapse Turn #{index}",
  "reader.turnHeader": "Turn #{index}",
  "reader.userLabel": "You",
  "reader.assistantLabel": "Assistant",
  "reader.intermediateSteps": "Intermediate steps ({count})",
  "reader.toolCalls": "{count} tool calls",
  "reader.toolCallSingle": "1 tool call",
  "reader.thinking": "Thinking",
  "reader.toolError": "Error",
  "reader.toolInput": "Input",
  "reader.toolOutput": "Output",
  "reader.branchFromTurn": "Branch from Turn #{index}",
  "reader.truncatedWarning":
    "Full transcript content was unavailable for this turn; displaying truncated preview.",
  "reader.copyCode": "Copy",
  "reader.copied": "Copied",

  // Comment Popover
  "commentPopover.addTitle": "Add Comment",
  "commentPopover.editTitle": "Edit Comment",
  "commentPopover.placeholder": "Write your inline review comment...",
  "commentPopover.save": "Save (⌘↵)",
  "commentPopover.cancel": "Cancel (Esc)",
  "commentPopover.addAction": "+ Add Comment (⌘↵)",

  // Draft Comments Sidebar
  "draft.title": "Draft Comments ({count})",
  "draft.empty": "Highlight any text in a response to attach an inline comment.",
  "draft.turnTag": "Turn #{index}",
  "draft.locate": "Locate",
  "draft.edit": "Edit",
  "draft.delete": "Delete",
  "draft.extraNoteLabel": "Extra note (optional)",
  "draft.extraNotePlaceholder": "Add overall guidance or closing instructions...",
  "draft.autoEnter": "Auto-press Enter",
  "draft.autoEnterHint": "Paste only by default; enable to submit immediately.",
  "draft.send": "Send Feedback (⌘↵)",
  "draft.sendTo": "Send to {app} (⌘↵)",
  "draft.copyOnly": "Copy Feedback",
  "draft.sentCount": "{count} sent",

  // Mismatch Guard
  "mismatch.title": "Session mismatch detected",
  "mismatch.message":
    "You are viewing a different session than {app} had active when NoteFork opened.",
  "mismatch.copyClipboard": "Copy to Clipboard",
  "mismatch.pasteAnyway": "Paste Anyway",
  "mismatch.cancel": "Cancel",

  // Accessibility Banner
  "accessibility.title": "Accessibility permission required for auto-paste",
  "accessibility.message":
    "Feedback was copied to your clipboard. Grant Accessibility access to let NoteFork paste directly.",
  "accessibility.openSettings": "Open Accessibility Settings",
  "accessibility.dismiss": "Dismiss",

  // Branch Modal
  "branchModal.title": "Branch from Turn #{index}",
  "branchModal.defaultLabel": "Branch from #{index}",
  "branchModal.label": "Branch label",
  "branchModal.labelPlaceholder": "e.g. try-grpc (default: Branch from #{index})",
  "branchModal.notes": "Branch notes (optional)",
  "branchModal.notesPlaceholder": "What hypothesis or goal is this branch exploring?",
  "branchModal.pruningTitle": "Context pruning (turns 1–{index})",
  "branchModal.compactionLocked": "Locked before compaction boundary to keep JSONL valid",
  "branchModal.lockedBadge": "locked",
  "branchModal.targetTurnBadge": "target",
  "branchModal.cacheWarning":
    "Pruning middle turns cleans context, but prompt cache after the pruned turn will recalculate.",
  "branchModal.handoffTurnsTitle": "Include turns in Antigravity handoff",
  "branchModal.handoffBudgetWarning":
    "Selected handoff exceeds recommended character budget ({chars} chars). Consider unchecking earlier turns.",
  "branchModal.latestForkHint":
    "Branching from the latest Antigravity turn will paste /fork into Antigravity.",
  "branchModal.worktreeToggle": "Isolate code in a git worktree",
  "branchModal.worktreeDisabledAntigravity":
    "Worktree isolation is available for Claude Code and Codex in V1.",
  "branchModal.worktreeNotGitRepo":
    "Source directory is not a Git repository.",
  "branchModal.worktreeBaseCurrent": "Current working tree (HEAD + uncommitted changes)",
  "branchModal.worktreeBaseCommit": "Recent Git commit",
  "branchModal.worktreeCommitPlaceholder": "Select a commit...",
  "branchModal.noCommits": "No commits found",
  "branchModal.attachDrafts": "Attach {count} draft comment(s)",
  "branchModal.openingPrompt": "Opening prompt (optional)",
  "branchModal.openingPromptPlaceholder":
    "Copied to clipboard when the branch opens — press Cmd+V to send.",
  "branchModal.launch": "Launch Branch",
  "branchModal.launching": "Launching...",
  "branchModal.cancel": "Cancel",

  // Pending Link Banner
  "pendingLink.title": "New Antigravity session detected",
  "pendingLink.message": "Link new Antigravity chat to branch \"{label}\"?",
  "pendingLink.selectCandidate": "Candidate session",
  "pendingLink.noCandidate": "Waiting for a new Antigravity chat to appear...",
  "pendingLink.confirm": "Link Branch",
  "pendingLink.dismiss": "Dismiss",

  // Worktree Manager
  "worktrees.title": "Companion Worktrees",
  "worktrees.loading": "Loading worktrees...",
  "worktrees.empty": "No NoteFork-managed worktrees yet.",
  "worktrees.dirty": "Dirty ({count} changed)",
  "worktrees.clean": "Clean",
  "worktrees.missing": "Directory missing",
  "worktrees.branchLabel": "Git branch: {branch}",
  "worktrees.baseRef": "Base: {ref}",
  "worktrees.revealFinder": "Reveal in Finder",
  "worktrees.openGhostty": "Open in Ghostty",
  "worktrees.remove": "Remove",
  "worktrees.forceRemove": "Force Remove",
  "worktrees.confirmForceRemove":
    "Worktree has {count} uncommitted change(s). Force remove anyway?",
  "worktrees.confirmForceRemoveFailed":
    "Removal failed. Force remove this worktree anyway?",
  "worktrees.close": "Close",

  // Settings Modal
  "settings.title": "Settings",
  "settings.language": "Interface language",
  "settings.languageEn": "English",
  "settings.languageZh": "中文 (Chinese)",
  "settings.hotkey": "Global hotkey",
  "settings.hotkeyHint": "Example: Option+Space, Cmd+Shift+K",
  "settings.hotkeyRequired": "Global hotkey cannot be empty.",
  "settings.autoEnter": "Default Auto-press Enter on dispatch",
  "settings.hideDockIcon": "Hide Dock icon (menu bar only)",
  "settings.templateEn": "Feedback template (English)",
  "settings.templateZh": "Feedback template (中文)",
  "settings.templateHint": "Available variables: {{items}}, {{note}}",
  "settings.resetTemplates": "Reset defaults",
  "settings.save": "Save Settings",
  "settings.saving": "Saving...",
  "settings.cancel": "Cancel",

  // Toasts & Common
  "toast.feedbackSent": "Feedback pasted into {app}.",
  "toast.feedbackCopied": "Feedback copied to clipboard.",
  "toast.openingPromptCopied": "Opening prompt copied — press Cmd+V once the session loads.",
  "toast.branchLaunched": "Branch launched.",
  "toast.alreadyRunning": "Branch session is already running — focused {app}.",
  "toast.settingsSaved": "Settings saved.",
  "toast.worktreeRemoved": "Worktree removed.",
  "toast.branchLinked": "Linked Antigravity session to branch \"{label}\".",
  "toast.error": "Action failed: {error}",
  "common.close": "Close",
  "common.save": "Save",
  "common.cancel": "Cancel",
} as const;

export type I18nKey = keyof typeof en;
