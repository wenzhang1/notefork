use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

pub const DEFAULT_FEEDBACK_TEMPLATE_EN: &str =
    "Please address the following inline review comments:\n\n{{items}}\n\n{{note}}";
pub const DEFAULT_FEEDBACK_TEMPLATE_ZH: &str =
    "请针对以下内联批注进行调整：\n\n{{items}}\n\n{{note}}";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    Claude,
    Codex,
    Antigravity,
    Cursor,
}

impl HarnessKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            HarnessKind::Claude => "claude",
            HarnessKind::Codex => "codex",
            HarnessKind::Antigravity => "antigravity",
            HarnessKind::Cursor => "cursor",
        }
    }
}

impl fmt::Display for HarnessKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for HarnessKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "claude" => Ok(HarnessKind::Claude),
            "codex" => Ok(HarnessKind::Codex),
            "antigravity" => Ok(HarnessKind::Antigravity),
            "cursor" => Ok(HarnessKind::Cursor),
            other => Err(format!("unknown harness kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: String,
    pub harness: HarnessKind,
    pub title: String,
    pub cwd: String,
    pub file_path: String,
    pub updated_at: String,
    pub turn_count: usize,
    pub last_context_tokens: Option<u64>,
    pub last_cache_read_tokens: Option<u64>,
    pub branch_parent_id: Option<String>,
    pub branch_label: Option<String>,
    pub worktree_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolCallSummary {
    pub id: String,
    pub name: String,
    pub input_summary: String,
    pub output_summary: Option<String>,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssistantBlock {
    Text { text: String, is_intermediate: bool },
    Thinking { text: String },
    ToolCall { tool_call: ToolCallSummary },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    Created,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModifiedFileSummary {
    pub path: String,
    pub display_path: String,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub kind: FileChangeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_preview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalFileContent {
    pub path: String,
    pub display_path: String,
    pub file_name: String,
    pub language: String,
    pub is_markdown: bool,
    pub content: String,
    pub line_count: usize,
    pub git_diff: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Turn {
    pub id: String,
    pub index: usize,
    pub user_text: String,
    #[serde(default)]
    pub user_images: Vec<String>,
    pub assistant_blocks: Vec<AssistantBlock>,
    pub assistant_markdown: String,
    pub headings: Vec<String>,
    pub thinking: Option<String>,
    pub tool_calls: Vec<ToolCallSummary>,
    #[serde(default)]
    pub modified_files: Vec<ModifiedFileSummary>,
    pub timestamp: String,
    pub last_context_tokens: Option<u64>,
    pub last_cache_read_tokens: Option<u64>,
    pub total_output_tokens: Option<u64>,
    pub is_before_compaction: bool,
    pub is_truncated: bool,
    pub native_anchor_id: String,
    #[serde(default)]
    pub thinking_count: usize,
    #[serde(default)]
    pub tool_call_count: usize,
    #[serde(default)]
    pub steps_lazy: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationStatus {
    Draft,
    Sent,
}

impl AnnotationStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            AnnotationStatus::Draft => "draft",
            AnnotationStatus::Sent => "sent",
        }
    }
}

impl fmt::Display for AnnotationStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AnnotationStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "draft" => Ok(AnnotationStatus::Draft),
            "sent" => Ok(AnnotationStatus::Sent),
            other => Err(format!("unknown annotation status: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Annotation {
    pub id: String,
    pub session_id: String,
    pub turn_id: String,
    pub quote: String,
    pub prefix: String,
    pub suffix: String,
    pub start_offset: usize,
    pub end_offset: usize,
    pub body: String,
    pub status: AnnotationStatus,
    pub batch_id: Option<String>,
    pub created_at: String,
    pub sent_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Bookmark {
    pub id: String,
    pub session_id: String,
    pub turn_id: String,
    pub quote: String,
    pub prefix: String,
    pub suffix: String,
    pub start_offset: usize,
    pub end_offset: usize,
    pub note: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BranchKind {
    NativeFork,
    ContextHandoff,
}

impl BranchKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            BranchKind::NativeFork => "native_fork",
            BranchKind::ContextHandoff => "context_handoff",
        }
    }
}

impl fmt::Display for BranchKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BranchKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "native_fork" => Ok(BranchKind::NativeFork),
            "context_handoff" => Ok(BranchKind::ContextHandoff),
            other => Err(format!("unknown branch kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BranchEdge {
    pub child_session_id: String,
    pub parent_session_id: String,
    pub parent_turn_id: String,
    pub parent_turn_index: usize,
    pub harness: HarnessKind,
    pub branch_kind: BranchKind,
    pub label: String,
    pub notes: String,
    pub worktree_path: Option<String>,
    pub git_base_ref: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingLink {
    pub id: String,
    pub parent_session_id: String,
    pub parent_turn_index: usize,
    pub label: String,
    pub notes: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeRecord {
    pub path: String,
    pub repo_root: String,
    pub branch_name: String,
    pub base_ref: String,
    pub label: String,
    pub session_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitCommitInfo {
    pub sha: String,
    pub short_sha: String,
    pub subject: String,
    pub date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", content = "commit", rename_all = "snake_case")]
pub enum WorktreeBase {
    CurrentWorkingTree,
    Commit(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeStatus {
    pub path: String,
    pub is_dirty: bool,
    pub changed_files: usize,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorktreeView {
    pub record: WorktreeRecord,
    pub status: WorktreeStatus,
}

fn default_terminal_pref() -> String {
    "ghostty".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserPreferences {
    pub language: String,
    pub hotkey: String,
    pub auto_enter: bool,
    pub feedback_template_en: String,
    pub feedback_template_zh: String,
    pub hide_dock_icon: bool,
    #[serde(default = "default_terminal_pref")]
    pub default_terminal: String,
    #[serde(default)]
    pub auto_expand_on_scroll: bool,
    #[serde(default = "default_true")]
    pub hide_on_blur: bool,
    #[serde(default = "default_true")]
    pub window_draggable: bool,
    #[serde(default)]
    pub locked_session_id: Option<String>,
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            language: "en".to_string(),
            hotkey: "Option+Space".to_string(),
            auto_enter: false,
            feedback_template_en: DEFAULT_FEEDBACK_TEMPLATE_EN.to_string(),
            feedback_template_zh: DEFAULT_FEEDBACK_TEMPLATE_ZH.to_string(),
            hide_dock_icon: true,
            default_terminal: default_terminal_pref(),
            auto_expand_on_scroll: false,
            hide_on_blur: true,
            window_draggable: true,
            locked_session_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FrontmostApp {
    pub bundle_id: String,
    pub pid: i32,
    pub name: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DispatchStatus {
    Sent,
    CopiedOnly,
    AccessibilityMissing,
    SessionMismatch,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DispatchResult {
    pub status: DispatchStatus,
    pub message: String,
    pub target_app: Option<String>,
    pub copied_to_clipboard: bool,
    pub batch_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionPage {
    pub sessions: Vec<SessionSummary>,
    pub total: usize,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionDetail {
    pub summary: SessionSummary,
    pub turns: Vec<Turn>,
    pub is_git_repo: bool,
    pub git_repo_root: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnOutlineItem {
    pub id: String,
    pub index: usize,
    pub user_text: String,
    pub headings: Vec<String>,
    pub timestamp: String,
    pub last_context_tokens: Option<u64>,
    pub last_cache_read_tokens: Option<u64>,
    pub total_output_tokens: Option<u64>,
    pub is_before_compaction: bool,
    pub is_truncated: bool,
    pub native_anchor_id: String,
    pub thinking_count: usize,
    pub tool_call_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionWindow {
    pub summary: SessionSummary,
    pub total_turns: usize,
    pub window_start: usize,
    pub window_end: usize,
    pub has_earlier: bool,
    pub has_later: bool,
    pub outline: Vec<TurnOutlineItem>,
    pub turns: Vec<Turn>,
    pub is_git_repo: bool,
    pub git_repo_root: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnStepsPayload {
    pub turn_id: String,
    pub thinkings: Vec<String>,
    pub tool_calls: Vec<ToolCallSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BranchRequest {
    pub harness: HarnessKind,
    pub source_session_id: String,
    pub source_file_path: String,
    pub source_cwd: String,
    pub target_turn_id: String,
    pub target_turn_index: usize,
    pub target_anchor_id: String,
    pub label: String,
    pub notes: String,
    pub excluded_turn_ids: Vec<String>,
    pub selected_turn_ids: Vec<String>,
    pub isolate_worktree: bool,
    pub worktree_base: Option<WorktreeBase>,
    pub opening_prompt: Option<String>,
    pub is_latest_turn: bool,
    #[serde(default)]
    pub open_in_new_window: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BranchLaunchResult {
    pub new_session_id: Option<String>,
    pub branch_edge: Option<BranchEdge>,
    pub pending_link: Option<PendingLink>,
    pub worktree: Option<WorktreeRecord>,
    pub handoff_markdown: Option<String>,
    pub handoff_exceeds_budget: bool,
    pub opening_prompt_copied: bool,
    #[serde(default)]
    pub accessibility_missing: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReturnBranchResult {
    pub already_running: bool,
    pub activated_app: String,
    pub copied_identifier: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OverlayContext {
    pub summoned_app: Option<FrontmostApp>,
    pub summoned_session_id: Option<String>,
    #[serde(default)]
    pub summoned_session: Option<SessionSummary>,
    #[serde(default)]
    pub session_match_exact: bool,
    pub accessibility_trusted: bool,
}
