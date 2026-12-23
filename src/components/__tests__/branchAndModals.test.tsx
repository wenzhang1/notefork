import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  Annotation,
  BranchEdge,
  BranchLaunchResult,
  GitCommitInfo,
  OverlayContext,
  PendingLink,
  SessionDetail,
  SessionSummary,
  UserPreferences,
  WorktreeView,
} from "../../types/domain";
import { I18nProvider } from "../../i18n";

const { mockInvoke, mockListen, mockIsTauri } = vi.hoisted(() => ({
  mockInvoke: vi.fn(),
  mockListen: vi.fn(),
  mockIsTauri: vi.fn(() => true),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: mockInvoke,
  isTauri: mockIsTauri,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: mockListen,
}));

import { App } from "../../App";

type ListenerHandler = (event: { payload: unknown }) => void;

const basePrefs: UserPreferences = {
  language: "en",
  hotkey: "Option+Space",
  auto_enter: false,
  feedback_template_en:
    "Please address the following inline review comments:\n\n{{items}}\n\n{{note}}",
  feedback_template_zh:
    "请针对以下内联批注进行调整：\n\n{{items}}\n\n{{note}}",
  hide_dock_icon: true,
};

const claudeSession: SessionSummary = {
  id: "sess-claude",
  harness: "claude",
  title: "Auth Refactor",
  cwd: "/Users/dev/project",
  file_path: "/Users/dev/.claude/projects/project/sess-claude.jsonl",
  updated_at: "2026-12-22T10:00:00Z",
  turn_count: 3,
  last_context_tokens: 52000,
  last_cache_read_tokens: 46000,
  branch_parent_id: null,
  branch_label: "main",
  worktree_path: null,
};

const codexSession: SessionSummary = {
  id: "sess-codex",
  harness: "codex",
  title: "Codex CLI Task",
  cwd: "/Users/dev/project",
  file_path: "/Users/dev/.codex/sessions/sess-codex.jsonl",
  updated_at: "2026-12-22T10:00:30Z",
  turn_count: 1,
  last_context_tokens: 15000,
  last_cache_read_tokens: 12000,
  branch_parent_id: null,
  branch_label: null,
  worktree_path: null,
};

const agySession: SessionSummary = {
  id: "sess-agy-parent",
  harness: "antigravity",
  title: "AGY Design Chat",
  cwd: "/Users/dev/project",
  file_path: "/Users/dev/.gemini/antigravity/sess-agy-parent.json",
  updated_at: "2026-12-22T10:01:00Z",
  turn_count: 2,
  last_context_tokens: 18000,
  last_cache_read_tokens: null,
  branch_parent_id: null,
  branch_label: null,
  worktree_path: null,
};

const agyCandidateSession: SessionSummary = {
  id: "sess-agy-new",
  harness: "antigravity",
  title: "AGY New Branch Chat",
  cwd: "/Users/dev/project",
  file_path: "/Users/dev/.gemini/antigravity/sess-agy-new.json",
  updated_at: "2026-12-22T10:06:00Z",
  turn_count: 1,
  last_context_tokens: 4000,
  last_cache_read_tokens: null,
  branch_parent_id: null,
  branch_label: null,
  worktree_path: null,
};

const claudeDetail: SessionDetail = {
  summary: claudeSession,
  is_git_repo: true,
  git_repo_root: "/Users/dev/project",
  turns: [
    {
      id: "turn-1",
      index: 1,
      user_text: "Early compacted exploration",
      assistant_blocks: [
        { kind: "text", text: "Initial discovery before compaction.", is_intermediate: false },
      ],
      assistant_markdown: "Initial discovery before compaction.",
      headings: [],
      thinking: null,
      tool_calls: [],
      timestamp: "2026-12-22T09:50:00Z",
      last_context_tokens: 12000,
      last_cache_read_tokens: 8000,
      total_output_tokens: 300,
      is_before_compaction: true,
      is_truncated: false,
      native_anchor_id: "uuid-1",
    },
    {
      id: "turn-2",
      index: 2,
      user_text: "Try Redis session store",
      assistant_blocks: [
        { kind: "text", text: "Redis adds revocation support cleanly.", is_intermediate: false },
      ],
      assistant_markdown: "Redis adds revocation support cleanly.",
      headings: [],
      thinking: null,
      tool_calls: [],
      timestamp: "2026-12-22T09:55:00Z",
      last_context_tokens: 32000,
      last_cache_read_tokens: 28000,
      total_output_tokens: 420,
      is_before_compaction: false,
      is_truncated: false,
      native_anchor_id: "uuid-2",
    },
    {
      id: "turn-3",
      index: 3,
      user_text: "Compare JWT vs gRPC gateway",
      assistant_blocks: [
        { kind: "text", text: "Here is the comparison matrix.", is_intermediate: false },
      ],
      assistant_markdown: "Here is the comparison matrix.",
      headings: [],
      thinking: null,
      tool_calls: [],
      timestamp: "2026-12-22T10:00:00Z",
      last_context_tokens: 52000,
      last_cache_read_tokens: 46000,
      total_output_tokens: 610,
      is_before_compaction: false,
      is_truncated: false,
      native_anchor_id: "uuid-3",
    },
  ],
};

const agyDetail: SessionDetail = {
  summary: agySession,
  is_git_repo: true,
  git_repo_root: "/Users/dev/project",
  turns: [
    {
      id: "agy-t1",
      index: 1,
      user_text: "Sketch API contract",
      assistant_blocks: [{ kind: "text", text: "Draft v1 contract.", is_intermediate: false }],
      assistant_markdown: "Draft v1 contract.",
      headings: [],
      thinking: null,
      tool_calls: [],
      timestamp: "2026-12-22T10:00:00Z",
      last_context_tokens: 9000,
      last_cache_read_tokens: null,
      total_output_tokens: 200,
      is_before_compaction: false,
      is_truncated: false,
      native_anchor_id: "agy-anchor-1",
    },
    {
      id: "agy-t2",
      index: 2,
      user_text: "Refine error codes",
      assistant_blocks: [{ kind: "text", text: "Updated error taxonomy.", is_intermediate: false }],
      assistant_markdown: "Updated error taxonomy.",
      headings: [],
      thinking: null,
      tool_calls: [],
      timestamp: "2026-12-22T10:01:00Z",
      last_context_tokens: 18000,
      last_cache_read_tokens: null,
      total_output_tokens: 280,
      is_before_compaction: false,
      is_truncated: false,
      native_anchor_id: "agy-anchor-2",
    },
  ],
};

const codexDetail: SessionDetail = {
  summary: codexSession,
  is_git_repo: true,
  git_repo_root: "/Users/dev/project",
  turns: [
    {
      id: "codex-t1",
      index: 1,
      user_text: "Audit rate limiter",
      assistant_blocks: [{ kind: "text", text: "Token bucket summary.", is_intermediate: false }],
      assistant_markdown: "Token bucket summary.",
      headings: [],
      thinking: null,
      tool_calls: [],
      timestamp: "2026-12-22T10:00:30Z",
      last_context_tokens: 15000,
      last_cache_read_tokens: 12000,
      total_output_tokens: 240,
      is_before_compaction: false,
      is_truncated: false,
      native_anchor_id: "codex-anchor-1",
    },
  ],
};

const sampleCommits: GitCommitInfo[] = [
  {
    sha: "abc1234567890",
    short_sha: "abc1234",
    subject: "feat: add auth middleware",
    date: "2026-12-22T09:00:00Z",
  },
  {
    sha: "def9876543210",
    short_sha: "def9876",
    subject: "chore: bootstrap repo",
    date: "2026-12-21T18:00:00Z",
  },
];

const sampleDraft: Annotation = {
  id: "ann-draft-1",
  session_id: "sess-claude",
  turn_id: "turn-3",
  quote: "comparison matrix",
  prefix: "Here is the ",
  suffix: ".",
  start_offset: 12,
  end_offset: 29,
  body: "Benchmark tail latency too",
  status: "draft",
  batch_id: null,
  created_at: "2026-12-22T10:02:00Z",
  sent_at: null,
};

const samplePendingLink: PendingLink = {
  id: "pending-1",
  parent_session_id: "sess-agy-parent",
  parent_turn_index: 1,
  label: "explore-graphql",
  notes: "Compare schema ergonomics",
  created_at: "2026-12-22T10:04:00Z",
};

const dirtyWorktree: WorktreeView = {
  record: {
    path: "/Users/dev/.notefork/worktrees/try-grpc",
    repo_root: "/Users/dev/project",
    branch_name: "notefork/try-grpc",
    base_ref: "HEAD",
    label: "try-grpc",
    session_id: "sess-grpc",
    created_at: "2026-12-22T10:02:00Z",
  },
  status: {
    path: "/Users/dev/.notefork/worktrees/try-grpc",
    is_dirty: true,
    changed_files: 3,
    exists: true,
  },
};

const missingWorktree: WorktreeView = {
  record: {
    path: "/Users/dev/.notefork/worktrees/old-exp",
    repo_root: "/Users/dev/project",
    branch_name: "notefork/old-exp",
    base_ref: "abc1234",
    label: "old-exp",
    session_id: null,
    created_at: "2026-12-21T10:00:00Z",
  },
  status: {
    path: "/Users/dev/.notefork/worktrees/old-exp",
    is_dirty: false,
    changed_files: 0,
    exists: false,
  },
};

const defaultOverlayContext: OverlayContext = {
  summoned_app: {
    bundle_id: "com.mitchellh.ghostty",
    pid: 4242,
    name: "Ghostty",
  },
  summoned_session_id: "sess-claude",
  accessibility_trusted: true,
};

let eventHandlers: Record<string, ListenerHandler>;

interface MockBackendState {
  sessions: SessionSummary[];
  edges: BranchEdge[];
  pendingLinks: PendingLink[];
  worktrees: WorktreeView[];
  commits: GitCommitInfo[];
  prefs: UserPreferences;
  annotationsBySession: Record<string, Annotation[]>;
  overlayContext: OverlayContext;
  branchResult: BranchLaunchResult;
}

function createMockBackend(overrides: Partial<MockBackendState> = {}): MockBackendState {
  const state: MockBackendState = {
    sessions: [claudeSession, agySession],
    edges: [],
    pendingLinks: [],
    worktrees: [dirtyWorktree, missingWorktree],
    commits: sampleCommits,
    prefs: { ...basePrefs },
    annotationsBySession: {
      "sess-claude": [sampleDraft],
      "sess-agy-parent": [],
    },
    overlayContext: defaultOverlayContext,
    branchResult: {
      new_session_id: "sess-forked-1",
      branch_edge: {
        child_session_id: "sess-forked-1",
        parent_session_id: "sess-claude",
        parent_turn_id: "turn-3",
        parent_turn_index: 3,
        harness: "claude",
        branch_kind: "native_fork",
        label: "try-grpc",
        notes: "",
        worktree_path: null,
        git_base_ref: null,
        created_at: "2026-12-22T10:10:00Z",
      },
      pending_link: null,
      worktree: null,
      handoff_markdown: null,
      handoff_exceeds_budget: false,
      opening_prompt_copied: true,
      message:
        "Branch launched in Ghostty. Opening prompt copied — press Cmd+V once the session loads.",
    },
    ...overrides,
  };

  mockInvoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case "list_sessions":
        return state.sessions;
      case "list_sessions_page": {
        const harness = (args?.harness as string | null | undefined) ?? null;
        const offset = Number(args?.offset ?? 0);
        const limit = Number(args?.limit ?? 10);
        const filtered = harness
          ? state.sessions.filter((s) => s.harness === harness)
          : state.sessions;
        const slice = filtered.slice(offset, offset + limit);
        return {
          sessions: slice,
          total: filtered.length,
          has_more: offset + slice.length < filtered.length,
        };
      }
      case "get_session_detail":
        if (args?.file_path === agySession.file_path) return agyDetail;
        if (args?.file_path === codexSession.file_path) return codexDetail;
        return claudeDetail;
      case "list_annotations":
        return state.annotationsBySession[String(args?.session_id ?? "")] ?? [];
      case "list_branch_edges":
        return state.edges;
      case "list_pending_links":
        return state.pendingLinks;
      case "confirm_pending_link": {
        const pendingId = String(args?.pending_id ?? "");
        const newSessionId = String(args?.new_session_id ?? "");
        const pending = state.pendingLinks.find((p) => p.id === pendingId)!;
        const edge: BranchEdge = {
          child_session_id: newSessionId,
          parent_session_id: pending.parent_session_id,
          parent_turn_id: `turn-${pending.parent_turn_index}`,
          parent_turn_index: pending.parent_turn_index,
          harness: "antigravity",
          branch_kind: "context_handoff",
          label: pending.label,
          notes: pending.notes,
          worktree_path: null,
          git_base_ref: null,
          created_at: "2026-12-22T10:07:00Z",
        };
        state.edges = [...state.edges, edge];
        state.pendingLinks = state.pendingLinks.filter((p) => p.id !== pendingId);
        return edge;
      }
      case "dismiss_pending_link": {
        const pendingId = String(args?.pending_id ?? "");
        state.pendingLinks = state.pendingLinks.filter((p) => p.id !== pendingId);
        return undefined;
      }
      case "list_git_commits":
        return state.commits;
      case "branch_session_cmd":
        return state.branchResult;
      case "list_worktrees_cmd":
        return state.worktrees;
      case "remove_worktree_cmd": {
        const wtPath = String(args?.wt_path ?? "");
        state.worktrees = state.worktrees.filter((wt) => wt.record.path !== wtPath);
        return undefined;
      }
      case "reveal_worktree_cmd":
        return undefined;
      case "get_preferences_cmd":
        return state.prefs;
      case "save_preferences_cmd":
        state.prefs = args?.prefs as UserPreferences;
        return undefined;
      case "get_overlay_context":
        return state.overlayContext;
      case "hide_overlay_cmd":
        return undefined;
      default:
        return undefined;
    }
  });

  return state;
}

function renderApp() {
  return render(
    <I18nProvider initialLang="en">
      <App />
    </I18nProvider>,
  );
}

describe("BranchModal, PendingLinkBanner, WorktreeManager & SettingsModal", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    eventHandlers = {};
    mockIsTauri.mockReturnValue(true);
    mockListen.mockImplementation(async (eventName: string, handler: ListenerHandler) => {
      eventHandlers[eventName] = handler;
      return () => {
        delete eventHandlers[eventName];
      };
    });
  });

  it("branch_modal_disables_worktree_on_antigravity_and_enables_on_claude_codex", async () => {
    const user = userEvent.setup();
    createMockBackend({
      sessions: [claudeSession, codexSession, agySession],
      annotationsBySession: {
        "sess-claude": [sampleDraft],
        "sess-codex": [],
        "sess-agy-parent": [],
      },
      overlayContext: {
        ...defaultOverlayContext,
        summoned_session_id: "sess-agy-parent",
      },
    });
    renderApp();

    // Antigravity session selected first
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Branch from Turn #1/i })).toBeInTheDocument();
    });
    await user.click(screen.getByRole("button", { name: /Branch from Turn #1/i }));

    const agyDialog = await screen.findByRole("dialog", { name: /Branch from Turn #1/i });
    const agyWorktreeCheckbox = within(agyDialog).getByRole("checkbox", {
      name: /Isolate code in a git worktree/i,
    });
    expect(agyWorktreeCheckbox).toBeDisabled();
    expect(agyWorktreeCheckbox.closest("label") ?? agyWorktreeCheckbox).toHaveAttribute(
      "title",
      expect.stringMatching(/Claude Code.*Codex/i),
    );

    // Pressing Escape closes the modal without hiding the overlay
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: /Branch from Turn #1/i })).not.toBeInTheDocument();
    });
    expect(mockInvoke).not.toHaveBeenCalledWith("hide_overlay_cmd", undefined);

    // Switch to Claude session via harness filter inside the session picker dropdown
    await user.click(screen.getByRole("button", { name: /AGY Design Chat/i }));
    await user.click(screen.getByRole("button", { name: "Claude" }));
    await user.click(await screen.findByRole("button", { name: /Auth Refactor.*\/Users\/dev\/project/i }));

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Branch from Turn #3/i })).toBeInTheDocument();
    });
    await user.click(screen.getByRole("button", { name: /Branch from Turn #3/i }));

    const claudeDialog = await screen.findByRole("dialog", { name: /Branch from Turn #3/i });
    const claudeWorktreeCheckbox = within(claudeDialog).getByRole("checkbox", {
      name: /Isolate code in a git worktree/i,
    });
    await waitFor(() => {
      expect(claudeWorktreeCheckbox).toBeEnabled();
    });
    expect(claudeWorktreeCheckbox).not.toBeChecked();

    await user.click(claudeWorktreeCheckbox);

    const currentRadio = within(claudeDialog).getByRole("radio", {
      name: /Current working tree/i,
    });
    const commitRadio = within(claudeDialog).getByRole("radio", {
      name: /Recent Git commit/i,
    });
    expect(currentRadio).toBeChecked();
    expect(commitRadio).not.toBeChecked();

    await user.click(commitRadio);
    const select = within(claudeDialog).getByRole("combobox");
    expect(within(select).getByRole("option", { name: /abc1234/ })).toBeInTheDocument();
    expect(within(select).getByRole("option", { name: /def9876/ })).toBeInTheDocument();

    // Close Claude modal, switch to Codex session, verify worktree is enabled & default unchecked
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: /Branch from Turn #3/i })).not.toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: /Auth Refactor/i }));
    await user.click(screen.getByRole("button", { name: "Codex" }));
    await user.click(await screen.findByRole("button", { name: /Codex CLI Task.*\/Users\/dev\/project/i }));

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Branch from Turn #1/i })).toBeInTheDocument();
    });
    await user.click(screen.getByRole("button", { name: /Branch from Turn #1/i }));

    const codexDialog = await screen.findByRole("dialog", { name: /Branch from Turn #1/i });
    const codexWorktreeCheckbox = within(codexDialog).getByRole("checkbox", {
      name: /Isolate code in a git worktree/i,
    });
    await waitFor(() => {
      expect(codexWorktreeCheckbox).toBeEnabled();
    });
    expect(codexWorktreeCheckbox).not.toBeChecked();
  }, 20000);

  it("branch_modal_locks_pre_compaction_turns_and_warns_on_middle_prune", async () => {
    const user = userEvent.setup();
    createMockBackend();
    renderApp();

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Branch from Turn #3/i })).toBeInTheDocument();
    });
    await user.click(screen.getByRole("button", { name: /Branch from Turn #3/i }));

    const dialog = await screen.findByRole("dialog", { name: /Branch from Turn #3/i });
    const turn1Checkbox = within(dialog).getByRole("checkbox", {
      name: /#1.*Early compacted exploration/i,
    });
    const turn2Checkbox = within(dialog).getByRole("checkbox", {
      name: /#2.*Try Redis session store/i,
    });
    const turn3Checkbox = within(dialog).getByRole("checkbox", {
      name: /#3.*Compare JWT vs gRPC gateway/i,
    });

    expect(turn1Checkbox).toBeChecked();
    expect(turn1Checkbox).toBeDisabled();
    expect(turn1Checkbox.closest("label") ?? turn1Checkbox).toHaveAttribute(
      "title",
      expect.stringMatching(/compaction/i),
    );
    expect(turn2Checkbox).toBeChecked();
    expect(turn2Checkbox).toBeEnabled();
    expect(turn3Checkbox).toBeChecked();
    expect(turn3Checkbox).toBeDisabled();

    expect(
      within(dialog).queryByText(/prompt cache.*recalculate/i),
    ).not.toBeInTheDocument();

    // Unchecking middle post-compaction turn #2 shows the prompt-cache warning
    await user.click(turn2Checkbox);
    expect(
      within(dialog).getByText(/prompt cache.*recalculate/i),
    ).toBeInTheDocument();
  });

  it("branch_modal_opening_prompt_shows_clipboard_toast_on_launch", async () => {
    const user = userEvent.setup();
    createMockBackend();
    renderApp();

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Branch from Turn #3/i })).toBeInTheDocument();
    });
    await user.click(screen.getByRole("button", { name: /Branch from Turn #3/i }));

    const dialog = await screen.findByRole("dialog", { name: /Branch from Turn #3/i });
    await user.type(
      within(dialog).getByLabelText(/Branch label/i),
      "try-grpc",
    );
    await user.click(
      within(dialog).getByRole("checkbox", { name: /Attach 1 draft comment/i }),
    );
    await user.type(
      within(dialog).getByLabelText(/Opening prompt/i),
      "Focus on protobuf latency first.",
    );

    await user.click(within(dialog).getByRole("button", { name: /Launch Branch/i }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "branch_session_cmd",
        expect.objectContaining({
          req: expect.objectContaining({
            harness: "claude",
            source_session_id: "sess-claude",
            target_turn_id: "turn-3",
            target_turn_index: 3,
            label: "try-grpc",
            isolate_worktree: false,
            opening_prompt: expect.stringContaining("Benchmark tail latency too"),
          }),
        }),
      );
    });
    expect(
      mockInvoke.mock.calls.find(([cmd]) => cmd === "branch_session_cmd")?.[1],
    ).toMatchObject({
      req: {
        opening_prompt: expect.stringContaining("Focus on protobuf latency first."),
      },
    });
    await waitFor(() => {
      expect(
        screen.getByText(/Opening prompt copied — press Cmd\+V once the session loads/i),
      ).toBeInTheDocument();
    });
  });

  it("pending_link_banner_confirms_or_dismisses_antigravity_branch", async () => {
    const user = userEvent.setup();
    const state = createMockBackend({
      sessions: [agySession, agyCandidateSession],
      pendingLinks: [samplePendingLink],
      overlayContext: {
        ...defaultOverlayContext,
        summoned_session_id: "sess-agy-parent",
      },
    });
    renderApp();

    const banner = await screen.findByRole("region", {
      name: /New Antigravity session detected/i,
    });
    expect(within(banner).getByText(/explore-graphql/i)).toBeInTheDocument();

    // Emit candidate event to confirm live listener wiring
    await act(async () => {
      eventHandlers["pending-link-candidate"]?.({
        payload: {
          session_id: "sess-agy-new",
          path: agyCandidateSession.file_path,
        },
      });
    });

    await user.click(within(banner).getByRole("button", { name: /Link Branch/i }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("confirm_pending_link", {
        pending_id: "pending-1",
        new_session_id: "sess-agy-new",
      });
    });
    await waitFor(() => {
      expect(
        screen.queryByRole("region", { name: /New Antigravity session detected/i }),
      ).not.toBeInTheDocument();
      expect(screen.getByText("explore-graphql")).toBeInTheDocument();
    });

    // Now test Dismiss flow with a second pending link
    state.pendingLinks = [
      {
        ...samplePendingLink,
        id: "pending-2",
        label: "discarded-branch",
      },
    ];
    await act(async () => {
      eventHandlers["pending-link-candidate"]?.({
        payload: {
          session_id: "sess-agy-another",
          path: "/tmp/another.json",
        },
      });
    });

    const banner2 = await screen.findByRole("region", {
      name: /New Antigravity session detected/i,
    });
    expect(within(banner2).getByText(/discarded-branch/i)).toBeInTheDocument();
    await user.click(within(banner2).getByRole("button", { name: /Dismiss/i }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("dismiss_pending_link", {
        pending_id: "pending-2",
      });
      expect(
        screen.queryByRole("region", { name: /New Antigravity session detected/i }),
      ).not.toBeInTheDocument();
    });
  });

  it("worktree_manager_and_settings_modal_persist_changes", async () => {
    const user = userEvent.setup();
    createMockBackend();
    renderApp();

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Worktrees" })).toBeInTheDocument();
    });

    // Open Worktree Manager
    await user.click(screen.getByRole("button", { name: "Worktrees" }));
    const wtDialog = await screen.findByRole("dialog", { name: /Companion Worktrees/i });
    expect(within(wtDialog).getByText(/Dirty \(3 changed\)/i)).toBeInTheDocument();
    expect(within(wtDialog).getByText(/Directory missing/i)).toBeInTheDocument();

    // Reveal / Open in Ghostty for existing worktree
    await user.click(within(wtDialog).getAllByRole("button", { name: /Reveal in Finder/i })[0]);
    expect(mockInvoke).toHaveBeenCalledWith("reveal_worktree_cmd", {
      wt_path: dirtyWorktree.record.path,
      open_in_ghostty: false,
    });

    // Removing a dirty worktree prompts for Force Remove confirmation
    const sessionsCallsBeforeRemove = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "list_sessions",
    ).length;
    const edgesCallsBeforeRemove = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "list_branch_edges",
    ).length;
    await user.click(within(wtDialog).getAllByRole("button", { name: /^Remove$/i })[0]);
    expect(mockInvoke).not.toHaveBeenCalledWith("remove_worktree_cmd", expect.anything());
    expect(
      within(wtDialog).getByText(/Worktree has 3 uncommitted change\(s\)\. Force remove anyway\?/i),
    ).toBeInTheDocument();
    await user.click(within(wtDialog).getByRole("button", { name: /Force Remove/i }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("remove_worktree_cmd", {
        repo_root: "/Users/dev/project",
        wt_path: dirtyWorktree.record.path,
        force: true,
      });
    });
    await waitFor(() => {
      expect(
        mockInvoke.mock.calls.filter(([cmd]) => cmd === "list_sessions").length,
      ).toBeGreaterThan(sessionsCallsBeforeRemove);
      expect(
        mockInvoke.mock.calls.filter(([cmd]) => cmd === "list_branch_edges").length,
      ).toBeGreaterThan(edgesCallsBeforeRemove);
    });

    // When non-force removal fails on a clean/missing worktree (changed_files === 0),
    // show the distinct failure confirmation rather than "0 uncommitted change(s)".
    const prevImpl = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "remove_worktree_cmd" && args?.wt_path === missingWorktree.record.path && !args?.force) {
        throw new Error("git worktree remove failed");
      }
      return prevImpl(cmd, args);
    });
    await user.click(within(wtDialog).getByRole("button", { name: /^Remove$/i }));
    await waitFor(() => {
      expect(
        within(wtDialog).getByText(/Removal failed\. Force remove this worktree anyway\?/i),
      ).toBeInTheDocument();
    });
    expect(within(wtDialog).queryByText(/0 uncommitted change/i)).not.toBeInTheDocument();
    await user.click(within(wtDialog).getByRole("button", { name: /Cancel/i }));

    await user.click(within(wtDialog).getByText("Close", { selector: "button" }));
    await waitFor(() => {
      expect(
        screen.queryByRole("dialog", { name: /Companion Worktrees/i }),
      ).not.toBeInTheDocument();
    });

    // Open Settings Modal
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const settingsDialog = await screen.findByRole("dialog", { name: /^Settings$/i });

    const hotkeyInput = within(settingsDialog).getByLabelText(/Global hotkey/i);
    await user.clear(hotkeyInput);
    await user.type(hotkeyInput, "Cmd+Shift+K");

    await user.selectOptions(
      within(settingsDialog).getByLabelText(/Interface language/i),
      "zh",
    );

    const autoEnterCheckbox = within(settingsDialog).getByRole("checkbox", {
      name: /Default Auto-press Enter/i,
    });
    expect(autoEnterCheckbox).not.toBeChecked();
    await user.click(autoEnterCheckbox);

    const enTemplate = within(settingsDialog).getByLabelText(/Feedback template \(English\)/i);
    await user.clear(enTemplate);
    fireEvent.change(enTemplate, {
      target: { value: "Custom:\n{{items}}\n{{note}}" },
    });

    await user.click(within(settingsDialog).getByRole("button", { name: /Save Settings/i }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("save_preferences_cmd", {
        prefs: expect.objectContaining({
          hotkey: "Cmd+Shift+K",
          language: "zh",
          auto_enter: true,
          feedback_template_en: "Custom:\n{{items}}\n{{note}}",
        }),
      });
    });

    // Language switch & default auto-Enter reflect immediately in the workbench
    await waitFor(() => {
      expect(screen.getByText("分支树")).toBeInTheDocument();
    });
    expect(screen.getByRole("checkbox", { name: /自动按回车发送/i })).toBeChecked();
  });

  it("ignores_escape_during_ime_composition_for_open_modals", async () => {
    const user = userEvent.setup();
    createMockBackend();
    renderApp();

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Branch from Turn #3/i })).toBeInTheDocument();
    });
    await user.click(screen.getByRole("button", { name: /Branch from Turn #3/i }));
    const dialog = await screen.findByRole("dialog", { name: /Branch from Turn #3/i });

    // Esc with isComposing: true must leave the modal open and not hide overlay.
    fireEvent.keyDown(window, { key: "Escape", isComposing: true });
    expect(dialog).toBeInTheDocument();
    expect(mockInvoke).not.toHaveBeenCalledWith("hide_overlay_cmd", undefined);

    // Esc with keyCode: 229 (IME candidate dismiss) must also leave the modal open.
    fireEvent.keyDown(window, { key: "Escape", keyCode: 229 });
    expect(dialog).toBeInTheDocument();
    expect(mockInvoke).not.toHaveBeenCalledWith("hide_overlay_cmd", undefined);

    // Normal Esc closes the modal cleanly without hiding the overlay.
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: /Branch from Turn #3/i })).not.toBeInTheDocument();
    });
    expect(mockInvoke).not.toHaveBeenCalledWith("hide_overlay_cmd", undefined);
  });

  it("pending_link_banner_uses_cursor_copy_ignores_old_sessions_and_shows_accessibility_banner_on_branch_launch", async () => {
    const user = userEvent.setup();
    const cursorParent: SessionSummary = {
      id: "sess-cursor-parent",
      harness: "cursor",
      title: "Current branch and commit",
      cwd: "/Users/dev/project",
      file_path: "/Users/dev/.cursor/projects/project/agent-transcripts/sess-cursor-parent/sess-cursor-parent.jsonl",
      updated_at: "2026-12-22T10:00:00Z",
      turn_count: 1,
      last_context_tokens: 12000,
      last_cache_read_tokens: null,
      branch_parent_id: null,
      branch_label: null,
      worktree_path: null,
    };
    const cursorOldSession: SessionSummary = {
      id: "sess-cursor-old",
      harness: "cursor",
      title: "Old Unrelated Cursor Chat",
      cwd: "/Users/dev/project",
      file_path: "/Users/dev/.cursor/projects/project/agent-transcripts/sess-cursor-old/sess-cursor-old.jsonl",
      updated_at: "2026-12-22T09:00:00Z",
      turn_count: 1,
      last_context_tokens: 8000,
      last_cache_read_tokens: null,
      branch_parent_id: null,
      branch_label: null,
      worktree_path: null,
    };
    const cursorNewSession: SessionSummary = {
      id: "sess-cursor-new",
      harness: "cursor",
      title: "Brand New Cursor Fork",
      cwd: "/Users/dev/project",
      file_path: "/Users/dev/.cursor/projects/project/agent-transcripts/sess-cursor-new/sess-cursor-new.jsonl",
      updated_at: "2026-12-22T10:12:00Z",
      turn_count: 1,
      last_context_tokens: 4000,
      last_cache_read_tokens: null,
      branch_parent_id: null,
      branch_label: null,
      worktree_path: null,
    };
    const cursorPending: PendingLink = {
      id: "pending-cursor-1",
      parent_session_id: "sess-cursor-parent",
      parent_turn_index: 1,
      label: "测试分支",
      notes: "",
      created_at: "2026-12-22T10:10:00Z",
    };

    const state = createMockBackend({
      sessions: [cursorParent, cursorOldSession],
      pendingLinks: [cursorPending],
      overlayContext: {
        ...defaultOverlayContext,
        summoned_session_id: "sess-cursor-parent",
      },
    });
    const baseImpl = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "get_session_detail" && args?.file_path === cursorParent.file_path) {
        return {
          ...agyDetail,
          summary: cursorParent,
        };
      }
      if (cmd === "branch_session_cmd") {
        return {
          new_session_id: null,
          branch_edge: null,
          pending_link: cursorPending,
          worktree: null,
          handoff_markdown: "# Handoff",
          handoff_exceeds_budget: false,
          opening_prompt_copied: true,
          accessibility_missing: true,
          message: "Handoff copied to clipboard. Grant Accessibility permission.",
        } satisfies BranchLaunchResult;
      }
      return baseImpl(cmd, args);
    });

    renderApp();

    // Waiting state uses Cursor copy (never Antigravity) and excludes pre-existing older session
    const waitingBanner = await screen.findByRole("region", {
      name: /Waiting for new Cursor session/i,
    });
    expect(within(waitingBanner).queryByText(/Antigravity/i)).not.toBeInTheDocument();
    expect(within(waitingBanner).queryByText(/Old Unrelated Cursor Chat/i)).not.toBeInTheDocument();
    expect(within(waitingBanner).getByText(/Waiting for a new Cursor chat/i)).toBeInTheDocument();
    expect(within(waitingBanner).getByRole("button", { name: /Link Branch/i })).toBeDisabled();

    // Launching a Cursor branch when Accessibility is missing surfaces the Accessibility banner
    const branchBtn = await screen.findByRole("button", {
      name: /Branch from Turn #1/i,
    });
    await user.click(branchBtn);
    const modal = await screen.findByRole("dialog", { name: /Branch from Turn #1/i });
    expect(
      within(modal).getByText(/Cursor branches use Context Handoff.*fork the session manually in Cursor/i),
    ).toBeInTheDocument();
    await user.click(within(modal).getByRole("button", { name: /Launch Branch/i }));
    await waitFor(() => {
      expect(
        screen.getByText("Accessibility permission required for auto-paste"),
      ).toBeInTheDocument();
    });

    // Once a new Cursor session appears after pending.created_at, banner switches to detected state
    state.sessions = [cursorParent, cursorOldSession, cursorNewSession];
    await act(async () => {
      eventHandlers["pending-link-candidate"]?.({
        payload: {
          session_id: cursorNewSession.id,
          path: cursorNewSession.file_path,
        },
      });
    });

    const detectedBanner = await screen.findByRole("region", {
      name: /New Cursor session detected/i,
    });
    expect(within(detectedBanner).getByText(/Brand New Cursor Fork/i)).toBeInTheDocument();
    expect(within(detectedBanner).getByRole("button", { name: /Link Branch/i })).toBeEnabled();
  });

  it("claude_and_codex_branch_modal_default_to_inline_resume_and_allow_new_window_opt_in", async () => {
    const user = userEvent.setup();
    createMockBackend({
      sessions: [codexSession, claudeSession],
      overlayContext: {
        ...defaultOverlayContext,
        summoned_session_id: codexSession.id,
      },
    });
    renderApp();

    const branchBtn = await screen.findByRole("button", {
      name: /Branch from Turn #1/i,
    });
    await user.click(branchBtn);

    const modal = await screen.findByRole("dialog", { name: /Branch from Turn #1/i });
    const newWindowToggle = within(modal).getByRole("checkbox", {
      name: /Open forked session in a new terminal window/i,
    });
    expect(newWindowToggle).not.toBeChecked();

    // Default submission uses open_in_new_window: false (inline /resume paste)
    await user.click(within(modal).getByRole("button", { name: /Launch Branch/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "branch_session_cmd",
        expect.objectContaining({
          req: expect.objectContaining({
            harness: "codex",
            open_in_new_window: false,
          }),
        }),
      );
    });

    // Re-open modal and opt into new window
    await user.click(branchBtn);
    const modal2 = await screen.findByRole("dialog", { name: /Branch from Turn #1/i });
    const newWindowToggle2 = within(modal2).getByRole("checkbox", {
      name: /Open forked session in a new terminal window/i,
    });
    await user.click(newWindowToggle2);
    expect(newWindowToggle2).toBeChecked();

    await user.click(within(modal2).getByRole("button", { name: /Launch Branch/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "branch_session_cmd",
        expect.objectContaining({
          req: expect.objectContaining({
            harness: "codex",
            open_in_new_window: true,
          }),
        }),
      );
    });

    // Switch to Claude Code session and verify same default inline /resume + opt-in new window
    await user.click(screen.getByRole("button", { name: /Codex CLI Task/i }));
    await user.click(
      await screen.findByRole("button", { name: /Auth Refactor.*\/Users\/dev\/project/i }),
    );
    const claudeBranchBtn = await screen.findByRole("button", {
      name: /Branch from Turn #3/i,
    });
    await user.click(claudeBranchBtn);
    const claudeModal = await screen.findByRole("dialog", { name: /Branch from Turn #3/i });
    const claudeNewWindowToggle = within(claudeModal).getByRole("checkbox", {
      name: /Open forked session in a new terminal window/i,
    });
    expect(claudeNewWindowToggle).not.toBeChecked();
    expect(
      within(claudeModal).getByText(/pastes `\/resume <session_id>` into your current Claude Code dialog/i),
    ).toBeInTheDocument();
    await user.click(within(claudeModal).getByRole("button", { name: /Launch Branch/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "branch_session_cmd",
        expect.objectContaining({
          req: expect.objectContaining({
            harness: "claude",
            open_in_new_window: false,
          }),
        }),
      );
    });
  });

  it("settings_persists_default_terminal_and_desktop_host_routes_feedback_and_fork_hint", async () => {
    const user = userEvent.setup();
    createMockBackend({
      sessions: [codexSession],
      overlayContext: {
        summoned_app: {
          bundle_id: "com.openai.codex",
          pid: 888,
          name: "Codex",
        },
        summoned_session_id: null,
        summoned_session: codexSession,
        accessibility_trusted: true,
      },
    });
    renderApp();

    // Summoned from Codex Desktop -> send button targets Codex (not Ghostty)
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Send to Codex/i })).toBeInTheDocument();
    });

    // Open Settings and change default terminal + new behavior toggles
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const settingsDialog = await screen.findByRole("dialog", { name: "Settings" });
    const terminalSelect = within(settingsDialog).getByLabelText(/Default terminal/i);
    await user.selectOptions(terminalSelect, "iterm2");
    const autoExpandBox = within(settingsDialog).getByRole("checkbox", {
      name: /Auto-expand collapsed turns when scrolling/i,
    });
    const hideOnBlurBox = within(settingsDialog).getByRole("checkbox", {
      name: /Auto-hide overlay when clicking outside/i,
    });
    const draggableBox = within(settingsDialog).getByRole("checkbox", {
      name: /Allow dragging the overlay window/i,
    });
    expect(autoExpandBox).not.toBeChecked();
    expect(hideOnBlurBox).toBeChecked();
    expect(draggableBox).toBeChecked();
    await user.click(autoExpandBox);
    await user.click(hideOnBlurBox);
    await user.click(within(settingsDialog).getByRole("button", { name: /Save Settings/i }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "save_preferences_cmd",
        expect.objectContaining({
          prefs: expect.objectContaining({
            default_terminal: "iterm2",
            auto_expand_on_scroll: true,
            hide_on_blur: false,
            window_draggable: true,
          }),
        }),
      );
    });

    // Branch modal while summoned from Codex Desktop shows Desktop hint referencing iTerm2
    const branchBtn = await screen.findByRole("button", {
      name: /Branch from Turn #1/i,
    });
    await user.click(branchBtn);
    const modal = await screen.findByRole("dialog", { name: /Branch from Turn #1/i });
    expect(
      within(modal).getByRole("checkbox", {
        name: /Open forked session in a new terminal window \(iTerm2\)/i,
      }),
    ).toBeInTheDocument();
    expect(
      within(modal).getByText(/Codex doesn't support CLI `\/resume` paste.*iTerm2/i),
    ).toBeInTheDocument();
  });
});
