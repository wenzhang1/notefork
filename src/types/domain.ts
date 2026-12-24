export type HarnessKind = "claude" | "codex" | "antigravity" | "cursor";

export interface SessionSummary {
  id: string;
  harness: HarnessKind;
  title: string;
  cwd: string;
  file_path: string;
  updated_at: string;
  turn_count: number;
  last_context_tokens: number | null;
  last_cache_read_tokens: number | null;
  branch_parent_id: string | null;
  branch_label: string | null;
  worktree_path: string | null;
}

export interface ToolCallSummary {
  id: string;
  name: string;
  input_summary: string;
  output_summary: string | null;
  is_error: boolean;
}

export type AssistantBlock =
  | { kind: "text"; text: string; is_intermediate: boolean }
  | { kind: "thinking"; text: string }
  | { kind: "tool_call"; tool_call: ToolCallSummary };

export type FileChangeKind = "created" | "modified" | "deleted";

export interface ModifiedFileSummary {
  path: string;
  display_path: string;
  added_lines: number;
  removed_lines: number;
  kind: FileChangeKind;
  diff_preview?: string | null;
}

export interface OpenLocalFileOptions {
  turnDiff?: string | null;
  turnIndex?: number;
  preferredMode?: "preview" | "source" | "diff";
}

export interface LocalFileContent {
  path: string;
  display_path: string;
  file_name: string;
  language: string;
  is_markdown: boolean;
  content: string;
  line_count: number;
  git_diff: string | null;
}

export interface Turn {
  id: string;
  index: number;
  user_text: string;
  user_images?: string[];
  assistant_blocks: AssistantBlock[];
  assistant_markdown: string;
  headings: string[];
  thinking: string | null;
  tool_calls: ToolCallSummary[];
  modified_files?: ModifiedFileSummary[];
  timestamp: string;
  last_context_tokens: number | null;
  last_cache_read_tokens: number | null;
  total_output_tokens: number | null;
  is_before_compaction: boolean;
  is_truncated: boolean;
  native_anchor_id: string;
  thinking_count?: number;
  tool_call_count?: number;
  steps_lazy?: boolean;
}

export interface TurnOutlineItem {
  id: string;
  index: number;
  user_text: string;
  headings: string[];
  timestamp: string;
  last_context_tokens: number | null;
  last_cache_read_tokens: number | null;
  total_output_tokens: number | null;
  is_before_compaction: boolean;
  is_truncated: boolean;
  native_anchor_id: string;
  thinking_count?: number;
  tool_call_count?: number;
}

export interface SessionWindow {
  summary: SessionSummary;
  total_turns: number;
  window_start: number;
  window_end: number;
  has_earlier: boolean;
  has_later: boolean;
  outline: TurnOutlineItem[];
  turns: Turn[];
  is_git_repo: boolean;
  git_repo_root: string | null;
}

export interface TurnStepsPayload {
  turn_id: string;
  thinkings: string[];
  tool_calls: ToolCallSummary[];
}

export type AnnotationStatus = "draft" | "sent";

export interface Annotation {
  id: string;
  session_id: string;
  turn_id: string;
  quote: string;
  prefix: string;
  suffix: string;
  start_offset: number;
  end_offset: number;
  body: string;
  status: AnnotationStatus;
  batch_id: string | null;
  created_at: string;
  sent_at: string | null;
}

export interface Bookmark {
  id: string;
  session_id: string;
  turn_id: string;
  quote: string;
  prefix: string;
  suffix: string;
  start_offset: number;
  end_offset: number;
  note: string;
  created_at: string;
}

export type BranchKind = "native_fork" | "context_handoff";

export interface BranchEdge {
  child_session_id: string;
  parent_session_id: string;
  parent_turn_id: string;
  parent_turn_index: number;
  harness: HarnessKind;
  branch_kind: BranchKind;
  label: string;
  notes: string;
  worktree_path: string | null;
  git_base_ref: string | null;
  created_at: string;
}

export interface PendingLink {
  id: string;
  parent_session_id: string;
  parent_turn_index: number;
  label: string;
  notes: string;
  created_at: string;
}

export interface WorktreeRecord {
  path: string;
  repo_root: string;
  branch_name: string;
  base_ref: string;
  label: string;
  session_id: string | null;
  created_at: string;
}

export interface GitCommitInfo {
  sha: string;
  short_sha: string;
  subject: string;
  date: string;
}

export type WorktreeBase =
  | { kind: "current_working_tree" }
  | { kind: "commit"; commit: string };

export interface WorktreeStatus {
  path: string;
  is_dirty: boolean;
  changed_files: number;
  exists: boolean;
}

export interface WorktreeView {
  record: WorktreeRecord;
  status: WorktreeStatus;
}

export type DefaultTerminal = "ghostty" | "iterm2" | "terminal";

export interface UserPreferences {
  language: string;
  hotkey: string;
  auto_enter: boolean;
  feedback_template_en: string;
  feedback_template_zh: string;
  hide_dock_icon: boolean;
  default_terminal?: DefaultTerminal | string;
  auto_expand_on_scroll?: boolean;
  hide_on_blur?: boolean;
  window_draggable?: boolean;
  locked_session_id?: string | null;
}

export interface FrontmostApp {
  bundle_id: string;
  pid: number;
  name: string;
}

export type DispatchStatus =
  | "sent"
  | "copied_only"
  | "accessibility_missing"
  | "session_mismatch";

export interface DispatchResult {
  status: DispatchStatus;
  message: string;
  target_app: string | null;
  copied_to_clipboard: boolean;
  batch_id: string | null;
}

export interface SessionDetail {
  summary: SessionSummary;
  turns: Turn[];
  is_git_repo: boolean;
  git_repo_root: string | null;
}

export interface BranchRequest {
  harness: HarnessKind;
  source_session_id: string;
  source_file_path: string;
  source_cwd: string;
  target_turn_id: string;
  target_turn_index: number;
  target_anchor_id: string;
  label: string;
  notes: string;
  excluded_turn_ids: string[];
  selected_turn_ids: string[];
  isolate_worktree: boolean;
  worktree_base: WorktreeBase | null;
  opening_prompt: string | null;
  is_latest_turn: boolean;
  open_in_new_window?: boolean;
}

export interface BranchLaunchResult {
  new_session_id: string | null;
  branch_edge: BranchEdge | null;
  pending_link: PendingLink | null;
  worktree: WorktreeRecord | null;
  handoff_markdown: string | null;
  handoff_exceeds_budget: boolean;
  opening_prompt_copied: boolean;
  accessibility_missing?: boolean;
  message: string;
}

export interface ReturnBranchResult {
  already_running: boolean;
  activated_app: string;
  copied_identifier: string | null;
  message: string;
}

export interface SessionPage {
  sessions: SessionSummary[];
  total: number;
  has_more: boolean;
}

export interface UpdateCheckResult {
  current_version: string;
  latest_version: string;
  has_update: boolean;
  release_url: string;
  release_notes: string;
  asset_name: string | null;
  asset_url: string | null;
  checksums_url: string | null;
  can_auto_update: boolean;
  install_path: string | null;
  install_command: string;
}

export interface UpdateDownloadResult {
  version: string;
  staged_app_path: string;
  target_app_path: string;
  verified_sha256: boolean;
}

export type AppUpdateStatus =
  | "idle"
  | "checking"
  | "up_to_date"
  | "available"
  | "downloading"
  | "ready"
  | "error";

export interface OverlayContext {
  summoned_app: FrontmostApp | null;
  summoned_session_id: string | null;
  summoned_session?: SessionSummary | null;
  session_match_exact?: boolean;
  accessibility_trusted: boolean;
}
