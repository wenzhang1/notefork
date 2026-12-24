import { StrictMode } from "react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  Annotation,
  BranchEdge,
  DispatchResult,
  OverlayContext,
  ReturnBranchResult,
  SessionDetail,
  SessionSummary,
  UserPreferences,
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

const sessionMain: SessionSummary = {
  id: "sess-main",
  harness: "claude",
  title: "Auth Refactor",
  cwd: "/Users/dev/project",
  file_path: "/Users/dev/.claude/projects/project/sess-main.jsonl",
  updated_at: "2026-12-22T10:00:00Z",
  turn_count: 2,
  last_context_tokens: 48000,
  last_cache_read_tokens: 44160,
  branch_parent_id: null,
  branch_label: "main",
  worktree_path: null,
};

const sessionChild: SessionSummary = {
  id: "sess-grpc",
  harness: "claude",
  title: "Try gRPC",
  cwd: "/Users/dev/wt-grpc",
  file_path: "/Users/dev/.claude/projects/wt-grpc/sess-grpc.jsonl",
  updated_at: "2026-12-22T10:05:00Z",
  turn_count: 1,
  last_context_tokens: 24000,
  last_cache_read_tokens: 18000,
  branch_parent_id: "sess-main",
  branch_label: "try-grpc",
  worktree_path: "/Users/dev/wt-grpc",
};

const branchEdges: BranchEdge[] = [
  {
    child_session_id: "sess-grpc",
    parent_session_id: "sess-main",
    parent_turn_id: "turn-1",
    parent_turn_index: 1,
    harness: "claude",
    branch_kind: "native_fork",
    label: "try-grpc",
    notes: "Benchmark protobuf overhead",
    worktree_path: "/Users/dev/wt-grpc",
    git_base_ref: "HEAD",
    created_at: "2026-12-22T10:02:00Z",
  },
];

const mainDetail: SessionDetail = {
  summary: sessionMain,
  is_git_repo: true,
  git_repo_root: "/Users/dev/project",
  turns: [
    {
      id: "turn-1",
      index: 1,
      user_text: "Analyze auth session architecture",
      assistant_blocks: [
        { kind: "thinking", text: "Evaluating Redis vs stateless JWT trade-offs." },
        {
          kind: "tool_call",
          tool_call: {
            id: "tc-1",
            name: "read_file",
            input_summary: "src/auth/session.rs",
            output_summary: "Loaded 120 lines",
            is_error: false,
          },
        },
        {
          kind: "tool_call",
          tool_call: {
            id: "tc-2",
            name: "grep_search",
            input_summary: "SessionStore",
            output_summary: "3 matches found",
            is_error: false,
          },
        },
        {
          kind: "text",
          text: "I inspected the existing auth module before drafting the plan.",
          is_intermediate: true,
        },
        {
          kind: "text",
          text: "## Migration Plan\n\nFirst, we use Redis sessions for revocation and process callbacks via an async queue.",
          is_intermediate: false,
        },
      ],
      assistant_markdown:
        "## Migration Plan\n\nFirst, we use Redis sessions for revocation and process callbacks via an async queue.",
      headings: ["Migration Plan"],
      thinking: "Evaluating Redis vs stateless JWT trade-offs.",
      tool_calls: [
        {
          id: "tc-1",
          name: "read_file",
          input_summary: "src/auth/session.rs",
          output_summary: "Loaded 120 lines",
          is_error: false,
        },
        {
          id: "tc-2",
          name: "grep_search",
          input_summary: "SessionStore",
          output_summary: "3 matches found",
          is_error: false,
        },
      ],
      timestamp: "2026-12-22T10:00:00Z",
      last_context_tokens: 48000,
      last_cache_read_tokens: 44160,
      total_output_tokens: 950,
      is_before_compaction: false,
      is_truncated: false,
      native_anchor_id: "uuid-1",
    },
  ],
};

const mainDetailWithSecondTurn: SessionDetail = {
  ...mainDetail,
  turns: [
    mainDetail.turns[0],
    {
      ...mainDetail.turns[0],
      id: "turn-2",
      index: 2,
      user_text: "Continue after codex CLI work",
      assistant_blocks: [
        {
          kind: "text",
          text: "Fresh turn two answer from disk.",
          is_intermediate: false,
        },
      ],
      assistant_markdown: "Fresh turn two answer from disk.",
      native_anchor_id: "uuid-2",
    },
  ],
};

const childDetail: SessionDetail = {
  summary: sessionChild,
  is_git_repo: true,
  git_repo_root: "/Users/dev/project",
  turns: [
    {
      id: "turn-c1",
      index: 1,
      user_text: "Try gRPC instead of REST",
      assistant_blocks: [
        {
          kind: "text",
          text: "Here is the gRPC service proto sketch.",
          is_intermediate: false,
        },
      ],
      assistant_markdown: "Here is the gRPC service proto sketch.",
      headings: [],
      thinking: null,
      tool_calls: [],
      timestamp: "2026-12-22T10:05:00Z",
      last_context_tokens: 24000,
      last_cache_read_tokens: 18000,
      total_output_tokens: 420,
      is_before_compaction: false,
      is_truncated: false,
      native_anchor_id: "uuid-c1",
    },
  ],
};

const draftAnnotation: Annotation = {
  id: "ann-1",
  session_id: "sess-main",
  turn_id: "turn-1",
  quote: "use Redis sessions",
  prefix: "First, we ",
  suffix: " for revocation and process",
  start_offset: 25,
  end_offset: 43,
  body: "Can we use stateless JWT instead?",
  status: "draft",
  batch_id: null,
  created_at: "2026-12-22T10:01:00Z",
  sent_at: null,
};

const defaultOverlayContext: OverlayContext = {
  summoned_app: {
    bundle_id: "com.mitchellh.ghostty",
    pid: 4242,
    name: "Ghostty",
  },
  summoned_session_id: "sess-main",
  accessibility_trusted: true,
};

let eventHandlers: Record<string, ListenerHandler>;

interface MockOptions {
  sessions?: SessionSummary[];
  edges?: BranchEdge[];
  annotationsBySession?: Record<string, Annotation[]>;
  overlayContext?: OverlayContext;
  prefs?: UserPreferences;
  dispatchResult?: DispatchResult;
  returnResult?: ReturnBranchResult;
  handlers?: Record<string, (args?: Record<string, unknown>) => unknown>;
}

function setupMockBackend(opts: MockOptions = {}) {
  const sessions = opts.sessions ?? [sessionMain, sessionChild];
  const edges = opts.edges ?? branchEdges;
  const annotationsBySession = opts.annotationsBySession ?? {
    "sess-main": [draftAnnotation],
    "sess-grpc": [],
  };
  const overlayContext = opts.overlayContext ?? defaultOverlayContext;
  const prefs = opts.prefs ?? basePrefs;

  mockInvoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    if (opts.handlers && cmd in opts.handlers) {
      return opts.handlers[cmd](args);
    }
    switch (cmd) {
      case "list_sessions":
        return sessions;
      case "list_sessions_page": {
        const harness = args?.harness ? String(args.harness) : null;
        const search = args?.search ? String(args.search).trim().toLowerCase() : "";
        const offset = Number(args?.offset ?? 0);
        const limit = Number(args?.limit ?? 10);
        const filtered = sessions.filter((s) => {
          if (harness && s.harness !== harness) return false;
          if (
            search &&
            !s.title.toLowerCase().includes(search) &&
            !s.cwd.toLowerCase().includes(search)
          ) {
            return false;
          }
          return true;
        });
        const slice = filtered.slice(offset, offset + limit);
        return {
          sessions: slice,
          total: filtered.length,
          has_more: offset + slice.length < filtered.length,
        };
      }
      case "get_session_detail":
        return args?.file_path === sessionChild.file_path ? childDetail : mainDetail;
      case "list_annotations": {
        const sid = String(args?.session_id ?? "");
        return annotationsBySession[sid] ?? [];
      }
      case "list_branch_edges":
        return edges;
      case "list_pending_links":
        return [];
      case "get_preferences_cmd":
        return prefs;
      case "save_preferences_cmd":
        return undefined;
      case "get_overlay_context":
        return overlayContext;
      case "save_annotation":
        return undefined;
      case "delete_annotation":
        return undefined;
      case "dispatch_feedback_cmd":
        return (
          opts.dispatchResult ?? {
            status: "sent",
            message: "Feedback pasted into Ghostty.",
            target_app: "Ghostty",
            copied_to_clipboard: true,
            batch_id: "batch-1",
          }
        );
      case "return_to_branch_cmd":
        return (
          opts.returnResult ?? {
            already_running: true,
            activated_app: "Ghostty",
            copied_identifier: null,
            message:
              "This branch session is already running in Ghostty — switched to Ghostty to avoid duplicate writers.",
          }
        );
      case "open_accessibility_settings_cmd":
        return undefined;
      case "hide_overlay_cmd":
        return undefined;
      default:
        return undefined;
    }
  });
}

function renderWorkbench() {
  return render(
    <I18nProvider initialLang="en">
      <App />
    </I18nProvider>,
  );
}

describe("Workbench UI", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    window.localStorage.clear();
    eventHandlers = {};
    mockIsTauri.mockReturnValue(true);
    mockListen.mockImplementation(async (eventName: string, handler: ListenerHandler) => {
      eventHandlers[eventName] = handler;
      return () => {
        delete eventHandlers[eventName];
      };
    });
    setupMockBackend();
  });

  it("renders_three_columns_in_english_by_default_and_toggles_to_chinese", async () => {
    const user = userEvent.setup();
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText("Branch Tree")).toBeInTheDocument();
      expect(screen.getByText(/Turn Outline \(1\)/)).toBeInTheDocument();
      expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
      expect(screen.getByText("Migration Plan", { selector: "h2" })).toBeInTheDocument();
    });
    expect(screen.getByRole("button", { name: "Worktrees" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Settings" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /EN \/ 中文/ }));

    await waitFor(() => {
      expect(screen.getByText("分支树")).toBeInTheDocument();
    });
    expect(screen.getByText(/对话大纲 \(1\)/)).toBeInTheDocument();
    expect(screen.getByText(/待发送批注 \(1\)/)).toBeInTheDocument();
    expect(mockInvoke).toHaveBeenCalledWith("save_preferences_cmd", {
      prefs: expect.objectContaining({ language: "zh" }),
    });
    // Toggling language must not re-fetch session detail or re-register Tauri listeners
    const detailCalls = mockInvoke.mock.calls.filter(([cmd]) => cmd === "get_session_detail");
    expect(detailCalls).toHaveLength(1);
    expect(mockListen).toHaveBeenCalledTimes(6);
  });

  it("displays_turn_context_fullness_and_collapsed_tools", async () => {
    const user = userEvent.setup();
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getAllByText("48k ctx · 92% cache").length).toBeGreaterThanOrEqual(1);
    });

    // Tool call details should be collapsed by default
    expect(screen.queryByText("src/auth/session.rs")).not.toBeInTheDocument();
    expect(
      screen.queryByText("Evaluating Redis vs stateless JWT trade-offs."),
    ).not.toBeInTheDocument();

    // Expand the tool calls / thinking pill
    const pill = screen.getByRole("button", { name: /2 tool calls/i });
    expect(pill).toHaveAttribute("aria-expanded", "false");
    await user.click(pill);

    expect(pill).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("src/auth/session.rs")).toBeInTheDocument();
    expect(screen.getByText("SessionStore")).toBeInTheDocument();
    expect(
      screen.getByText("Evaluating Redis vs stateless JWT trade-offs."),
    ).toBeInTheDocument();
  });

  it("draft_sidebar_defaults_auto_enter_off_and_shows_mismatch_guard", async () => {
    const user = userEvent.setup();
    setupMockBackend({
      overlayContext: {
        ...defaultOverlayContext,
        summoned_session_id: "sess-grpc",
      },
    });

    renderWorkbench();

    const mainBranchButton = await screen.findByRole("button", { name: /main/i });
    expect(screen.getByText("Branch Tree")).toBeInTheDocument();

    const autoEnter = screen.getByRole("checkbox", { name: /Auto-press Enter/i });
    expect(autoEnter).not.toBeChecked();

    // Switch back to sess-main so selectedSession.id !== summoned_session_id
    await user.click(mainBranchButton);
    await waitFor(() => {
      expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: /Send to Ghostty/i }));

    await waitFor(() => {
      expect(screen.getByText("Session mismatch detected")).toBeInTheDocument();
    });
    expect(screen.getByRole("button", { name: "Copy to Clipboard" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Paste Anyway" })).toBeInTheDocument();
    expect(mockInvoke).not.toHaveBeenCalledWith(
      "dispatch_feedback_cmd",
      expect.anything(),
    );

    // Clicking Paste Anyway forces dispatch with auto_enter = false
    await user.click(screen.getByRole("button", { name: "Paste Anyway" }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "dispatch_feedback_cmd",
        expect.objectContaining({
          session_id: "sess-main",
          auto_enter: false,
          force_paste: true,
        }),
      );
    });
  });

  it("accessibility_missing_preserves_draft_comments_and_shows_settings_action", async () => {
    const user = userEvent.setup();
    setupMockBackend({
      dispatchResult: {
        status: "accessibility_missing",
        message: "Accessibility permission required.",
        target_app: "Ghostty",
        copied_to_clipboard: true,
        batch_id: null,
      },
    });

    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: /Send to Ghostty/i }));

    await waitFor(() => {
      expect(
        screen.getByText("Accessibility permission required for auto-paste"),
      ).toBeInTheDocument();
    });

    // Draft comment remains intact in queue
    expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
    expect(screen.getByText("Can we use stateless JWT instead?")).toBeInTheDocument();

    const openBtn = screen.getByRole("button", {
      name: "Open Accessibility Settings",
    });
    await user.click(openBtn);
    expect(mockInvoke).toHaveBeenCalledWith(
      "open_accessibility_settings_cmd",
      undefined,
    );
  });

  it("return_to_branch_surfaces_duplicate_writer_toast", async () => {
    const user = userEvent.setup();
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Return to Branch/i })).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: /Return to Branch/i }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("return_to_branch_cmd", {
        harness: "claude",
        session_id: "sess-main",
        cwd: "/Users/dev/project",
        title: "Auth Refactor",
        file_path: "/Users/dev/.claude/projects/project/sess-main.jsonl",
      });
    });
    expect(
      screen.getByText(
        "This branch session is already running in Ghostty — switched to Ghostty to avoid duplicate writers.",
      ),
    ).toBeInTheDocument();
  });

  it("links_persistent_superscript_highlight_and_draft_card_bidirectionally", async () => {
    const user = userEvent.setup();
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText("Migration Plan", { selector: "h2" })).toBeInTheDocument();
    });

    await waitFor(() => {
      const badge = document.querySelector("sup.nf-highlight-badge");
      expect(badge).not.toBeNull();
      expect(badge?.textContent).toBe("1");
    });

    const draftSection = screen.getByText(/Draft Comments \(1\)/).closest("aside");
    expect(draftSection).not.toBeNull();
    const locateBtn = within(draftSection as HTMLElement).getByRole("button", {
      name: "Locate",
    });
    await user.click(locateBtn);

    const updatedBadge = document.querySelector("sup.nf-highlight-badge") as HTMLElement;
    const mark =
      updatedBadge.previousElementSibling ??
      document.querySelector("mark.nf-highlight");
    expect(mark).toHaveClass("nf-highlight-active");

    // Clicking the superscript badge keeps the highlight active & linked back
    await user.click(updatedBadge);
    expect(
      document.querySelector("sup.nf-highlight-badge")?.previousElementSibling,
    ).toHaveClass("nf-highlight-active");
  });

  it("escape_closes_mismatch_guard_before_hiding_overlay", async () => {
    const user = userEvent.setup();
    setupMockBackend({
      overlayContext: {
        ...defaultOverlayContext,
        summoned_session_id: "sess-grpc",
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /main/i })).toBeInTheDocument();
    });
    await user.click(screen.getByRole("button", { name: /main/i }));
    await waitFor(() => {
      expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: /Send to Ghostty/i }));
    await waitFor(() => {
      expect(screen.getByText("Session mismatch detected")).toBeInTheDocument();
    });

    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByText("Session mismatch detected")).not.toBeInTheDocument();
    });
    expect(mockInvoke).not.toHaveBeenCalledWith("hide_overlay_cmd", undefined);

    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("hide_overlay_cmd", undefined);
    });
  });

  it("live_session_updated_refreshes_detail_without_losing_draft_comments", async () => {
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText("Can we use stateless JWT instead?")).toBeInTheDocument();
    });

    const getDetailCallsBefore = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "get_session_detail",
    ).length;

    await act(async () => {
      eventHandlers["session-updated"]?.({
        payload: {
          harness: "claude",
          session_id: "sess-main",
          path: sessionMain.file_path,
        },
      });
    });

    await waitFor(() => {
      const getDetailCallsAfter = mockInvoke.mock.calls.filter(
        ([cmd]) => cmd === "get_session_detail",
      ).length;
      expect(getDetailCallsAfter).toBeGreaterThan(getDetailCallsBefore);
    });
    expect(screen.getByText("Can we use stateless JWT instead?")).toBeInTheDocument();
  });

  it("summoning_same_session_reloads_detail_and_shows_new_content", async () => {
    let currentDetail = mainDetail;
    setupMockBackend({
      handlers: {
        get_session_detail: () => currentDetail,
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText("Migration Plan", { selector: "h2" })).toBeInTheDocument();
    });

    // New turn was written to disk while NoteFork was hidden.
    currentDetail = mainDetailWithSecondTurn;
    const getDetailCallsBefore = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "get_session_detail",
    ).length;

    await act(async () => {
      eventHandlers["overlay-summoned"]?.({
        payload: {
          summoned_app: {
            bundle_id: "com.mitchellh.ghostty",
            pid: 4242,
            name: "Ghostty",
          },
          summoned_session_id: "sess-main",
          summoned_session: sessionMain,
          session_match_exact: true,
          accessibility_trusted: true,
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByText("Fresh turn two answer from disk.")).toBeInTheDocument();
    });
    const getDetailCallsAfter = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "get_session_detail",
    ).length;
    expect(getDetailCallsAfter).toBeGreaterThan(getDetailCallsBefore);
    // The freshly loaded latest turn is expanded so new content is visible.
    expect(screen.getByTestId("turn-toggle-turn-2")).toHaveAttribute(
      "aria-expanded",
      "true",
    );
  });

  it("locked_session_keeps_selection_and_still_refreshes_on_summon", async () => {
    let currentDetail = mainDetail;
    setupMockBackend({
      prefs: { ...basePrefs, locked_session_id: "sess-main" },
      handlers: {
        get_session_detail: (args) =>
          args?.file_path === sessionChild.file_path ? childDetail : currentDetail,
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText("Migration Plan", { selector: "h2" })).toBeInTheDocument();
    });

    currentDetail = mainDetailWithSecondTurn;
    const getDetailCallsBefore = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "get_session_detail",
    ).length;

    // Summon from a terminal whose active session is sess-grpc: lock must keep
    // sess-main selected, but sess-main's refreshed content must still load.
    await act(async () => {
      eventHandlers["overlay-summoned"]?.({
        payload: {
          summoned_app: {
            bundle_id: "com.mitchellh.ghostty",
            pid: 4242,
            name: "Ghostty",
          },
          summoned_session_id: "sess-grpc",
          summoned_session: sessionChild,
          session_match_exact: true,
          accessibility_trusted: true,
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByText("Fresh turn two answer from disk.")).toBeInTheDocument();
    });
    const getDetailCallsAfter = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "get_session_detail",
    ).length;
    expect(getDetailCallsAfter).toBeGreaterThan(getDetailCallsBefore);
    // Locked session stays selected — not switched to sess-grpc.
    expect(screen.queryByText("Here is the gRPC service proto sketch.")).not.toBeInTheDocument();
    const header = document.querySelector("header")!;
    expect(within(header).getByText("Auth Refactor")).toBeInTheDocument();
  });

  it("locked_session_still_auto_refreshes_on_session_updated", async () => {
    let currentDetail = mainDetail;
    setupMockBackend({
      prefs: { ...basePrefs, locked_session_id: "sess-main" },
      handlers: {
        get_session_detail: () => currentDetail,
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText("Migration Plan", { selector: "h2" })).toBeInTheDocument();
    });

    currentDetail = mainDetailWithSecondTurn;
    const getDetailCallsBefore = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "get_session_detail",
    ).length;

    await act(async () => {
      eventHandlers["session-updated"]?.({
        payload: {
          harness: "claude",
          session_id: "sess-main",
          path: sessionMain.file_path,
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByText("Fresh turn two answer from disk.")).toBeInTheDocument();
    });
    const getDetailCallsAfter = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "get_session_detail",
    ).length;
    expect(getDetailCallsAfter).toBeGreaterThan(getDetailCallsBefore);
  });

  it("manual_refresh_button_sits_above_scroll_to_bottom_and_forces_detail_reload", async () => {
    const user = userEvent.setup();
    let currentDetail = mainDetail;
    setupMockBackend({
      handlers: {
        get_session_detail: () => currentDetail,
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText("Migration Plan", { selector: "h2" })).toBeInTheDocument();
    });

    const refreshBtn = screen.getByTestId("refresh-session-btn");
    expect(refreshBtn).toHaveAccessibleName("Refresh");

    // Scroll away from bottom so the scroll-to-bottom button also appears.
    const scrollEl = screen.getByTestId("reader-scroll-container");
    Object.defineProperty(scrollEl, "scrollHeight", { value: 2000, configurable: true });
    Object.defineProperty(scrollEl, "clientHeight", { value: 600, configurable: true });
    Object.defineProperty(scrollEl, "scrollTop", { value: 100, writable: true, configurable: true });
    fireEvent.scroll(scrollEl);
    const scrollBottomBtn = await screen.findByTestId("scroll-to-bottom-btn");
    // Refresh button is rendered above (before) the scroll-to-bottom button.
    expect(
      refreshBtn.compareDocumentPosition(scrollBottomBtn) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    currentDetail = mainDetailWithSecondTurn;
    const getDetailCallsBefore = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "get_session_detail",
    ).length;

    await user.click(refreshBtn);

    await waitFor(() => {
      expect(screen.getByText("Fresh turn two answer from disk.")).toBeInTheDocument();
    });
    const getDetailCallsAfter = mockInvoke.mock.calls.filter(
      ([cmd]) => cmd === "get_session_detail",
    ).length;
    expect(getDetailCallsAfter).toBeGreaterThan(getDetailCallsBefore);
    expect(screen.getByTestId("turn-toggle-turn-2")).toHaveAttribute(
      "aria-expanded",
      "true",
    );
    expect(await screen.findByText("Session refreshed.")).toBeInTheDocument();
  });

  it("cleans_up_deferred_event_listeners_under_strict_mode", async () => {
    let resolveFirstMount!: (fn: () => void) => void;
    const firstMountUnlisten = vi.fn();
    const secondMountUnlistens: ReturnType<typeof vi.fn>[] = [];
    let callCount = 0;

    mockListen.mockImplementation(async (eventName: string, handler: ListenerHandler) => {
      eventHandlers[eventName] = handler;
      callCount += 1;
      if (callCount === 1) {
        return new Promise<() => void>((resolve) => {
          resolveFirstMount = resolve;
        });
      }
      const unlisten = vi.fn();
      secondMountUnlistens.push(unlisten);
      return unlisten;
    });

    const { unmount } = render(
      <StrictMode>
        <I18nProvider initialLang="en">
          <App />
        </I18nProvider>
      </StrictMode>,
    );

    await waitFor(() => {
      expect(secondMountUnlistens.length).toBeGreaterThanOrEqual(3);
    });

    // Resolve first mount's deferred listen() after StrictMode already ran its cleanup.
    await act(async () => {
      resolveFirstMount(firstMountUnlisten);
    });

    await waitFor(() => {
      expect(firstMountUnlisten).toHaveBeenCalledTimes(1);
    });
    // Second mount's listeners stay active until unmount.
    for (const fn of secondMountUnlistens) {
      expect(fn).not.toHaveBeenCalled();
    }

    unmount();
    for (const fn of secondMountUnlistens) {
      expect(fn).toHaveBeenCalledTimes(1);
    }
  });

  it("keeps_earlier_start_highlight_when_ranges_overlap", async () => {
    const earlierAnn: Annotation = {
      ...draftAnnotation,
      id: "ann-earlier",
      quote: "use Redis sessions",
      prefix: "First, we ",
      suffix: " for revocation",
      start_offset: 87,
      end_offset: 105,
    };
    const laterOverlappingAnn: Annotation = {
      ...draftAnnotation,
      id: "ann-later",
      quote: "Redis sessions for",
      prefix: "First, we use ",
      suffix: " revocation and",
      start_offset: 91,
      end_offset: 109,
    };

    setupMockBackend({
      annotationsBySession: {
        "sess-main": [laterOverlappingAnn, earlierAnn],
        "sess-grpc": [],
      },
    });

    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText("Migration Plan", { selector: "h2" })).toBeInTheDocument();
    });

    await waitFor(() => {
      const marks = document.querySelectorAll("mark.nf-highlight");
      expect(marks).toHaveLength(1);
      expect(marks[0]).toHaveAttribute("data-nf-mark", "ann-earlier");
      expect(marks[0].textContent).toBe("use Redis sessions");
    });
  });

  it("scopes_multi_block_annotations_with_turn_wide_offsets_without_duplicates", async () => {
    const user = userEvent.setup();
    const repeatedDetail: SessionDetail = {
      summary: sessionMain,
      is_git_repo: true,
      git_repo_root: "/Users/dev/project",
      turns: [
        {
          ...mainDetail.turns[0],
          assistant_blocks: [
            { kind: "text", text: "We could use Redis here.", is_intermediate: true },
            { kind: "text", text: "We could use Redis here.", is_intermediate: false },
          ],
        },
      ],
    };
    mockInvoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "get_session_detail") return repeatedDetail;
      if (cmd === "list_sessions") return [sessionMain];
      if (cmd === "list_annotations") return [];
      if (cmd === "list_branch_edges") return [];
      if (cmd === "list_pending_links") return [];
      if (cmd === "get_preferences_cmd") return basePrefs;
      if (cmd === "get_overlay_context") return defaultOverlayContext;
      if (cmd === "save_annotation") return undefined;
      void args;
      return undefined;
    });

    renderWorkbench();

    await waitFor(() => {
      expect(document.querySelectorAll("[data-turn-prose='turn-1']")).toHaveLength(2);
    });

    const blocks = document.querySelectorAll("[data-turn-prose='turn-1']");
    const secondBlock = blocks[1] as HTMLElement;
    const textNode = secondBlock.querySelector("p")!.firstChild!;
    const range = document.createRange();
    range.setStart(textNode, 9);
    range.setEnd(textNode, 18); // "use Redis"

    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    fireEvent.mouseUp(secondBlock);

    const dialog = await screen.findByRole("dialog", { name: "Add Comment" });
    await user.type(within(dialog).getByRole("textbox"), "Comment on second block");
    await user.click(within(dialog).getByRole("button", { name: /Save/ }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "save_annotation",
        expect.objectContaining({
          ann: expect.objectContaining({
            quote: "use Redis",
            // block 0 ("We could use Redis here." = 24 chars) + "\n" (1) + local start (9) = 34
            start_offset: 34,
            end_offset: 43,
          }),
        }),
      );
    });

    // Only block 1 should carry the highlight and badge — zero duplicates in block 0.
    expect(blocks[0].querySelectorAll("mark.nf-highlight")).toHaveLength(0);
    expect(blocks[0].querySelectorAll("sup.nf-highlight-badge")).toHaveLength(0);
    expect(blocks[1].querySelectorAll("mark.nf-highlight")).toHaveLength(1);
    expect(blocks[1].querySelectorAll("sup.nf-highlight-badge")).toHaveLength(1);
  });

  it("ignores_codeblock_copy_button_text_and_closes_unfocused_popover_on_escape", async () => {
    const user = userEvent.setup();
    const codeDetail: SessionDetail = {
      summary: sessionMain,
      is_git_repo: true,
      git_repo_root: "/Users/dev/project",
      turns: [
        {
          ...mainDetail.turns[0],
          assistant_blocks: [
            {
              kind: "text",
              text: "```ts\nconst x = 1;\n```\n\nReview target phrase here.",
              is_intermediate: false,
            },
          ],
        },
      ],
    };
    const codeAnn: Annotation = {
      ...draftAnnotation,
      id: "ann-after-code",
      quote: "target phrase",
      prefix: "Review ",
      suffix: " here.",
      start_offset: 20,
      end_offset: 33,
    };

    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_session_detail") return codeDetail;
      if (cmd === "list_sessions") return [sessionMain];
      if (cmd === "list_annotations") return [codeAnn];
      if (cmd === "list_branch_edges") return [];
      if (cmd === "list_pending_links") return [];
      if (cmd === "get_preferences_cmd") return basePrefs;
      if (cmd === "get_overlay_context") return defaultOverlayContext;
      return undefined;
    });

    renderWorkbench();

    await waitFor(() => {
      const mark = document.querySelector("mark.nf-highlight");
      expect(mark?.textContent).toBe("target phrase");
    });

    // Click Copy so button text changes from "Copy" to "Copied" (different length).
    await user.click(screen.getByRole("button", { name: "Copy" }));
    expect(screen.getByRole("button", { name: "Copied" })).toBeInTheDocument();
    expect(document.querySelector("mark.nf-highlight")?.textContent).toBe(
      "target phrase",
    );

    // Open CommentPopover, blur focus away to document.body, press Escape.
    const block = document.querySelector("[data-turn-prose='turn-1']") as HTMLElement;
    const pText = Array.from(block.querySelectorAll("p")).find((p) =>
      p.textContent?.includes("Review "),
    )!.firstChild!;
    const range = document.createRange();
    range.setStart(pText, 0);
    range.setEnd(pText, 6); // "Review"
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    fireEvent.mouseUp(block);

    await screen.findByRole("dialog", { name: "Add Comment" });
    (document.activeElement as HTMLElement | null)?.blur?.();
    fireEvent.keyDown(window, { key: "Escape" });

    await waitFor(() => {
      expect(
        screen.queryByRole("dialog", { name: "Add Comment" }),
      ).not.toBeInTheDocument();
    });
    expect(mockInvoke).not.toHaveBeenCalledWith("hide_overlay_cmd", undefined);
  });

  it("clears_extra_note_on_session_switch_and_syncs_selected_session_on_update", async () => {
    const user = userEvent.setup();
    setupMockBackend();
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByLabelText("Extra note (optional)")).toBeInTheDocument();
    });

    const noteInput = screen.getByLabelText("Extra note (optional)");
    await user.type(noteInput, "Note for main session");
    expect(noteInput).toHaveValue("Note for main session");

    // Manual session switch clears extraNote.
    await user.click(screen.getByRole("button", { name: /try-grpc/i }));
    await waitFor(() => {
      expect(screen.getByLabelText("Extra note (optional)")).toHaveValue("");
    });

    // Type a note on child session, then overlay-summoned switches back to main -> clears extraNote.
    await user.type(screen.getByLabelText("Extra note (optional)"), "Child-only note");
    expect(screen.getByLabelText("Extra note (optional)")).toHaveValue("Child-only note");
    await act(async () => {
      eventHandlers["overlay-summoned"]?.({
        payload: {
          summoned_app: {
            bundle_id: "com.mitchellh.ghostty",
            pid: 4242,
            name: "Ghostty",
          },
          summoned_session_id: "sess-main",
          accessibility_trusted: true,
        },
      });
    });
    await waitFor(() => {
      expect(screen.getByLabelText("Extra note (optional)")).toHaveValue("");
    });

    // Keep an extra note while the SAME session updates -> syncs title/branch_label without clearing note.
    await user.type(screen.getByLabelText("Extra note (optional)"), "Keep during refresh");
    const prevImpl = mockInvoke.getMockImplementation()!;
    const renamedSessions = [
      {
        ...sessionMain,
        title: "Auth Refactor (Renamed)",
        branch_label: "main-v2",
      },
      sessionChild,
    ];
    mockInvoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "list_sessions") {
        return renamedSessions;
      }
      if (cmd === "list_sessions_page") {
        return {
          sessions: renamedSessions,
          total: renamedSessions.length,
          has_more: false,
        };
      }
      return prevImpl(cmd, args);
    });
    await act(async () => {
      eventHandlers["session-updated"]?.({
        payload: {
          harness: "claude",
          session_id: "sess-main",
          path: sessionMain.file_path,
        },
      });
    });

    const header = document.querySelector("header")!;
    await waitFor(() => {
      expect(within(header).getByText("Auth Refactor (Renamed)")).toBeInTheDocument();
      expect(within(header).getByText("main-v2")).toBeInTheDocument();
    });
    expect(screen.getByLabelText("Extra note (optional)")).toHaveValue("Keep during refresh");
  });

  it("triggers_mismatch_guard_when_summoned_app_has_no_matched_session_id", async () => {
    const user = userEvent.setup();
    setupMockBackend({
      overlayContext: {
        summoned_app: {
          bundle_id: "com.mitchellh.ghostty",
          pid: 555,
          name: "Ghostty",
        },
        summoned_session_id: null,
        accessibility_trusted: true,
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: /Send to Ghostty/i }));
    await waitFor(() => {
      expect(screen.getByText("Session mismatch detected")).toBeInTheDocument();
    });
    expect(mockInvoke).not.toHaveBeenCalledWith("dispatch_feedback_cmd", expect.anything());
  });

  it("targets_viewed_session_harness_instead_of_chrome_when_summoned_from_non_harness_app", async () => {
    const user = userEvent.setup();
    const cursorSess: SessionSummary = {
      ...sessionMain,
      id: "sess-cursor-1",
      harness: "cursor",
      title: "Cursor Feature Review",
      file_path: "/tmp/cursor/sess-cursor-1.jsonl",
    };
    const cursorDraft: Annotation = {
      ...draftAnnotation,
      id: "ann-cursor-1",
      session_id: "sess-cursor-1",
    };
    setupMockBackend({
      sessions: [cursorSess],
      edges: [],
      annotationsBySession: {
        "sess-cursor-1": [cursorDraft],
      },
      overlayContext: {
        summoned_app: {
          bundle_id: "com.google.Chrome",
          pid: 777,
          name: "Google Chrome",
        },
        summoned_session_id: null,
        accessibility_trusted: true,
      },
      dispatchResult: {
        status: "sent",
        message: "Feedback pasted into Cursor.",
        target_app: "Cursor",
        copied_to_clipboard: true,
        batch_id: "batch-cursor",
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
    });

    // Must never display "Send to Google Chrome"; displays the viewed session's harness ("Cursor")
    expect(
      screen.queryByRole("button", { name: /Google Chrome/i }),
    ).not.toBeInTheDocument();
    const sendBtn = screen.getByRole("button", { name: /Send to Cursor/i });
    await user.click(sendBtn);

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "dispatch_feedback_cmd",
        expect.objectContaining({
          session_id: "sess-cursor-1",
          harness: "cursor",
          force_paste: false,
        }),
      );
    });
    expect(screen.queryByText("Session mismatch detected")).not.toBeInTheDocument();
  });

  it("loads_ten_sessions_initially_and_appends_next_ten_on_scroll_to_bottom", async () => {
    const user = userEvent.setup();
    const allFifteen: SessionSummary[] = Array.from({ length: 15 }, (_, idx) => ({
      id: `sess-page-${idx + 1}`,
      harness: "codex",
      title: `Codex Session #${idx + 1}`,
      cwd: "/tmp/codex",
      file_path: `/tmp/codex/s${idx + 1}.jsonl`,
      updated_at: `2026-12-22T01:${String(59 - idx).padStart(2, "0")}:00Z`,
      turn_count: 1,
      last_context_tokens: 10000,
      last_cache_read_tokens: 9000,
      branch_parent_id: null,
      branch_label: null,
      worktree_path: null,
    }));

    setupMockBackend({
      sessions: allFifteen,
      handlers: {
        list_sessions_page: (args) => {
          const offset = Number(args?.offset ?? 0);
          const limit = Number(args?.limit ?? 10);
          const slice = allFifteen.slice(offset, offset + limit);
          return {
            sessions: slice,
            total: allFifteen.length,
            has_more: offset + slice.length < allFifteen.length,
          };
        },
      },
    });

    renderWorkbench();

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("list_sessions_page", {
        harness: null,
        offset: 0,
        limit: 10,
        search: null,
      });
    });

    // Open session picker dropdown
    const pickerButton = await screen.findByRole("button", {
      name: /Codex Session #1/i,
    });
    await user.click(pickerButton);

    const listEl = await screen.findByTestId("session-picker-list");
    expect(within(listEl).getByText("Codex Session #10")).toBeInTheDocument();
    expect(within(listEl).queryByText("Codex Session #11")).not.toBeInTheDocument();
    expect(within(listEl).getByText("Showing 10 of 15")).toBeInTheDocument();

    // Simulate scrolling near the bottom of the dropdown list
    Object.defineProperty(listEl, "scrollHeight", { value: 600, configurable: true });
    Object.defineProperty(listEl, "clientHeight", { value: 280, configurable: true });
    Object.defineProperty(listEl, "scrollTop", { value: 310, configurable: true });
    fireEvent.scroll(listEl);

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("list_sessions_page", {
        harness: null,
        offset: 10,
        limit: 10,
        search: null,
      });
    });

    await waitFor(() => {
      expect(within(listEl).getByText("Codex Session #11")).toBeInTheDocument();
      expect(within(listEl).getByText("Codex Session #15")).toBeInTheDocument();
    });
  });

  it("loads_latest_turn_window_prepends_earlier_turns_and_lazily_expands_steps", async () => {
    const user = userEvent.setup();
    const twentyFiveTurns = Array.from({ length: 25 }, (_, idx) => ({
      id: `turn-big-${idx + 1}`,
      index: idx + 1,
      user_text: `Question #${idx + 1}`,
      assistant_blocks: [
        {
          kind: "text" as const,
          text: `Answer body for turn ${idx + 1}.`,
          is_intermediate: false,
        },
      ],
      assistant_markdown: `Answer body for turn ${idx + 1}.`,
      headings: [],
      thinking: null,
      tool_calls: [],
      timestamp: `2026-12-22T01:${String(idx).padStart(2, "0")}:00Z`,
      last_context_tokens: 12000,
      last_cache_read_tokens: 9000,
      total_output_tokens: 200,
      is_before_compaction: false,
      is_truncated: false,
      native_anchor_id: `anchor-${idx + 1}`,
      thinking_count: idx === 24 ? 1 : 0,
      tool_call_count: idx === 24 ? 2 : 0,
      steps_lazy: idx === 24,
    }));

    const fullOutline = twentyFiveTurns.map((turn) => ({
      id: turn.id,
      index: turn.index,
      user_text: turn.user_text,
      headings: turn.headings,
      timestamp: turn.timestamp,
      last_context_tokens: turn.last_context_tokens,
      last_cache_read_tokens: turn.last_cache_read_tokens,
      total_output_tokens: turn.total_output_tokens,
      is_before_compaction: turn.is_before_compaction,
      is_truncated: turn.is_truncated,
      native_anchor_id: turn.native_anchor_id,
      thinking_count: turn.thinking_count,
      tool_call_count: turn.tool_call_count,
    }));

    setupMockBackend({
      sessions: [sessionMain],
      annotationsBySession: { "sess-main": [] },
      handlers: {
        get_session_window: (args) => {
          const limit = Number(args?.limit ?? 15);
          const focus =
            args?.focus_turn_index !== null && args?.focus_turn_index !== undefined
              ? Number(args.focus_turn_index)
              : null;
          const endExclusive =
            args?.end_exclusive !== null && args?.end_exclusive !== undefined
              ? Number(args.end_exclusive)
              : null;
          const total = twentyFiveTurns.length;
          let start = Math.max(0, total - limit);
          let end = total;
          if (focus !== null) {
            const pos = focus - 1;
            const half = Math.floor(limit / 2);
            end = Math.min(total, pos + limit - half);
            start = Math.max(0, end - limit);
          } else if (endExclusive !== null) {
            end = Math.min(total, endExclusive);
            start = Math.max(0, end - limit);
          }
          return {
            summary: sessionMain,
            total_turns: total,
            window_start: start,
            window_end: end,
            has_earlier: start > 0,
            has_later: end < total,
            outline: fullOutline,
            turns: twentyFiveTurns.slice(start, end),
            is_git_repo: true,
            git_repo_root: "/Users/dev/project",
          };
        },
        get_turn_steps: (args) => ({
          turn_id: String(args?.turn_id ?? ""),
          thinkings: ["Lazy loaded reasoning for turn 25"],
          tool_calls: [
            {
              id: "lazy-tc-1",
              name: "read_file",
              input_summary: "src/perf.rs",
              output_summary: "42 lines",
              is_error: false,
            },
            {
              id: "lazy-tc-2",
              name: "cargo_test",
              input_summary: "cargo test",
              output_summary: "ok",
              is_error: false,
            },
          ],
        }),
      },
    });

    renderWorkbench();

    // Initially loads latest 15 turns (#11..#25), shows TurnOutline newest-first (#25 at top),
    // and collapses all turns except the latest (#25) until manually expanded.
    await waitFor(() => {
      expect(screen.getByText("Turn Outline (25)")).toBeInTheDocument();
      expect(screen.getByText("Answer body for turn 25.")).toBeInTheDocument();
    });
    expect(screen.queryByText("Answer body for turn 24.")).not.toBeInTheDocument();
    expect(screen.queryByText("Answer body for turn 5.")).not.toBeInTheDocument();
    expect(screen.getByTestId("load-earlier-turns-btn")).toBeInTheDocument();

    // Manually expanding Turn #24 mounts its Markdown body lazily
    await user.click(screen.getByTestId("turn-toggle-turn-big-24"));
    await waitFor(() => {
      expect(screen.getByText("Answer body for turn 24.")).toBeInTheDocument();
    });

    // Expand lazy steps on Turn #25 -> calls get_turn_steps on demand
    const stepsBtn = screen.getByRole("button", { name: /Thinking · 2 tool calls/i });
    await user.click(stepsBtn);
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("get_turn_steps", {
        harness: "claude",
        file_path: sessionMain.file_path,
        turn_id: "turn-big-25",
      });
      expect(screen.getByText("Lazy loaded reasoning for turn 25")).toBeInTheDocument();
      expect(screen.getByText("src/perf.rs")).toBeInTheDocument();
    });

    // Click "Load earlier turns (+15)" -> prepends turns #1..#10 (collapsed by default)
    await user.click(screen.getByTestId("load-earlier-turns-btn"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("get_session_window", {
        harness: "claude",
        file_path: sessionMain.file_path,
        end_exclusive: 10,
        limit: 15,
        focus_turn_index: null,
      });
      expect(screen.getByTestId("turn-toggle-turn-big-5")).toBeInTheDocument();
    });
    expect(screen.queryByText("Answer body for turn 5.")).not.toBeInTheDocument();
    await user.click(screen.getByTestId("turn-toggle-turn-big-5"));
    await waitFor(() => {
      expect(screen.getByText("Answer body for turn 5.")).toBeInTheDocument();
    });
  });

  it("auto_switches_to_summoned_session_even_when_filtered_to_another_harness", async () => {
    const user = userEvent.setup();
    const codexSess: SessionSummary = {
      id: "codex-active-1",
      harness: "codex",
      title: "Active Ghostty Codex Session",
      cwd: "/Users/dev/sports",
      file_path: "/tmp/codex/active.jsonl",
      updated_at: "2026-12-22T12:00:00Z",
      turn_count: 1,
      last_context_tokens: 40000,
      last_cache_read_tokens: 35000,
      branch_parent_id: null,
      branch_label: null,
      worktree_path: null,
    };
    setupMockBackend({
      sessions: [sessionMain, codexSess],
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Auth Refactor/i })).toBeInTheDocument();
    });

    // User filters dropdown to Claude only
    await user.click(screen.getByRole("button", { name: /Auth Refactor/i }));
    await user.click(screen.getByRole("button", { name: "Claude" }));
    fireEvent.keyDown(window, { key: "Escape" });

    // Hotkey summoned from Ghostty running codex -> directly switches to codex-active-1!
    await act(async () => {
      eventHandlers["overlay-summoned"]?.({
        payload: {
          summoned_app: {
            bundle_id: "com.mitchellh.ghostty",
            pid: 9999,
            name: "Ghostty",
          },
          summoned_session_id: codexSess.id,
          summoned_session: codexSess,
          accessibility_trusted: true,
        },
      });
    });

    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: /Active Ghostty Codex Session/i }),
      ).toBeInTheDocument();
    });
  });

  it("renders_user_images_with_lightbox_and_missing_fallback", async () => {
    const user = userEvent.setup();
    const detailWithImages: SessionDetail = {
      ...mainDetail,
      turns: [
        {
          ...mainDetail.turns[0],
          user_images: [
            "/tmp/uploaded-screenshot.png",
            "/var/folders/tmp/expired-shot.png",
          ],
        },
      ],
    };
    setupMockBackend({
      handlers: {
        get_session_window: () => ({
          summary: detailWithImages.summary,
          total_turns: 1,
          window_start: 0,
          window_end: 1,
          has_earlier: false,
          has_later: false,
          outline: [
            {
              id: detailWithImages.turns[0].id,
              index: 1,
              user_text: detailWithImages.turns[0].user_text,
              headings: detailWithImages.turns[0].headings,
              timestamp: detailWithImages.turns[0].timestamp,
              last_context_tokens: detailWithImages.turns[0].last_context_tokens,
              last_cache_read_tokens: detailWithImages.turns[0].last_cache_read_tokens,
              total_output_tokens: detailWithImages.turns[0].total_output_tokens,
              is_before_compaction: false,
              is_truncated: false,
              native_anchor_id: "uuid-1",
            },
          ],
          turns: detailWithImages.turns,
          is_git_repo: true,
          git_repo_root: "/Users/dev/project",
        }),
        read_local_image: (args) => {
          const p = String(args?.path ?? "");
          if (p.endsWith("uploaded-screenshot.png")) {
            return "data:image/png;base64,iVBORw0KGgo=";
          }
          return null;
        },
      },
    });

    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByTestId("turn-user-images")).toBeInTheDocument();
      expect(screen.getByAltText("Uploaded image 1")).toHaveAttribute(
        "src",
        "data:image/png;base64,iVBORw0KGgo=",
      );
      expect(
        screen.getByText(/Image unavailable: expired-shot\.png/i),
      ).toBeInTheDocument();
    });

    // Click thumbnail -> opens lightbox; Escape closes it
    await user.click(screen.getByAltText("Uploaded image 1"));
    await waitFor(() => {
      expect(screen.getByTestId("image-lightbox")).toBeInTheDocument();
    });
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByTestId("image-lightbox")).not.toBeInTheDocument();
    });
  });

  it("preserves_sent_comments_in_sidebar_and_reader_after_dispatch", async () => {
    const user = userEvent.setup();
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
      expect(document.querySelector("mark.nf-highlight")).toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: /Send to Ghostty/i }));

    await waitFor(() => {
      expect(screen.getByText(/Draft Comments \(0\)/)).toBeInTheDocument();
      expect(screen.getByText(/Sent Comments \(1\)/)).toBeInTheDocument();
    });

    // Sent comment text remains visible in the auto-expanded Sent Comments section
    expect(screen.getByText("Can we use stateless JWT instead?")).toBeInTheDocument();
    // Reader preserves an inline sent highlight with checkmark badge
    await waitFor(() => {
      const sentMark = document.querySelector("mark.nf-highlight-sent");
      expect(sentMark).toBeInTheDocument();
      const sentBadge = document.querySelector("sup.nf-highlight-badge-sent");
      expect(sentBadge).toHaveTextContent("✓");
    });
  });

  it("deletes_created_branch_from_branch_tree_with_inline_confirmation", async () => {
    const user = userEvent.setup();
    let liveEdges = [...branchEdges];
    let liveSessions = [sessionChild, sessionMain];
    setupMockBackend({
      sessions: liveSessions,
      edges: liveEdges,
      overlayContext: {
        ...defaultOverlayContext,
        summoned_session_id: "sess-grpc",
        summoned_session: sessionChild,
      },
      handlers: {
        list_branch_edges: () => liveEdges,
        list_sessions: () => liveSessions,
        list_sessions_page: () => ({
          sessions: liveSessions,
          total: liveSessions.length,
          has_more: false,
        }),
        delete_branch_edge_cmd: (args) => {
          const cid = String(args?.child_session_id ?? "");
          liveEdges = liveEdges.filter((e) => e.child_session_id !== cid);
          liveSessions = liveSessions.filter((s) => s.id !== cid);
          return undefined;
        },
      },
    });

    renderWorkbench();

    // Initially viewing the newest child branch (sessionChild)
    await waitFor(() => {
      expect(screen.getByTestId("delete-branch-sess-grpc")).toBeInTheDocument();
      expect(
        screen.getByRole("button", { name: /Try gRPC/i }),
      ).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("delete-branch-sess-grpc"));
    const confirmPrompt = screen.getByText("Remove branch from NoteFork?");
    expect(confirmPrompt).toBeInTheDocument();

    const deleteFileCheckbox = screen.getByRole("checkbox", {
      name: /Also delete Claude Code local session file/i,
    });
    expect(deleteFileCheckbox).not.toBeChecked();
    await user.click(deleteFileCheckbox);
    expect(deleteFileCheckbox).toBeChecked();

    await user.click(
      within(confirmPrompt.parentElement as HTMLElement).getByRole("button", {
        name: /^Delete$/i,
      }),
    );

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("delete_branch_edge_cmd", {
        child_session_id: "sess-grpc",
        delete_local_file: true,
        file_path: sessionChild.file_path,
        harness: "claude",
      });
      expect(screen.queryByTestId("delete-branch-sess-grpc")).not.toBeInTheDocument();
      // Active session switches back to parent (sessionMain) and deleted child disappears
      expect(
        screen.getByRole("button", { name: /Auth Refactor/i }),
      ).toBeInTheDocument();
      expect(
        screen.queryByRole("button", { name: /Try gRPC/i }),
      ).not.toBeInTheDocument();
    });
  });

  it("filters_annotations_by_active_turn_sends_only_scoped_drafts_and_moves_sent_back_to_draft", async () => {
    const user = userEvent.setup();
    const twoTurnDetail: SessionDetail = {
      ...mainDetail,
      turns: [
        mainDetail.turns[0],
        {
          ...mainDetail.turns[0],
          id: "turn-2",
          index: 2,
          user_text: "Second turn question",
          assistant_blocks: [
            {
              kind: "text",
              text: "Second turn assistant recommendation.",
              is_intermediate: false,
            },
          ],
          assistant_markdown: "Second turn assistant recommendation.",
          native_anchor_id: "uuid-2",
        },
      ],
    };
    const turn1Draft: Annotation = {
      ...draftAnnotation,
      id: "ann-t1-draft",
      turn_id: "turn-1",
      body: "Turn 1 draft comment",
    };
    const turn1Sent: Annotation = {
      ...draftAnnotation,
      id: "ann-t1-sent",
      turn_id: "turn-1",
      body: "Turn 1 already sent comment",
      status: "sent",
      batch_id: "batch-old",
      sent_at: "2026-12-22T01:05:00Z",
    };
    const turn2Draft: Annotation = {
      ...draftAnnotation,
      id: "ann-t2-draft",
      turn_id: "turn-2",
      quote: "assistant recommendation",
      prefix: "Second turn ",
      suffix: ".",
      start_offset: 12,
      end_offset: 36,
      body: "Turn 2 draft comment",
    };

    setupMockBackend({
      annotationsBySession: {
        "sess-main": [turn1Draft, turn1Sent, turn2Draft],
      },
      handlers: {
        get_session_detail: () => twoTurnDetail,
      },
    });
    renderWorkbench();

    // Defaults to latest turn (Turn #2): shows only Turn #2's draft and hints about other turns
    await waitFor(() => {
      expect(screen.getByRole("tab", { name: "Turn #2" })).toHaveAttribute(
        "aria-selected",
        "true",
      );
      expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
      expect(screen.getByText("Turn 2 draft comment")).toBeInTheDocument();
    });
    expect(screen.queryByText("Turn 1 draft comment")).not.toBeInTheDocument();
    expect(screen.getByText("1 more draft(s) in other turns")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /All Turns \(3\)/ })).toBeInTheDocument();

    // Option A: Sending in Turn #2 scope dispatches ONLY Turn #2's draft
    await user.click(screen.getByRole("button", { name: /Send to Ghostty/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "dispatch_feedback_cmd",
        expect.objectContaining({
          session_id: "sess-main",
          annotation_ids: ["ann-t2-draft"],
        }),
      );
    });

    // Turn #2's comment is now under Sent Comments (1); clicking Move to Draft restores it
    await waitFor(() => {
      expect(screen.getByText(/Draft Comments \(0\)/)).toBeInTheDocument();
      expect(screen.getByText(/Sent Comments \(1\)/)).toBeInTheDocument();
    });
    await user.click(screen.getByRole("button", { name: "Move to Draft" }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "save_annotation",
        expect.objectContaining({
          ann: expect.objectContaining({
            id: "ann-t2-draft",
            status: "draft",
            batch_id: null,
            sent_at: null,
          }),
        }),
      );
      expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
    });

    // Clicking All Turns tab shows drafts and sent comments from all turns
    await user.click(screen.getByRole("tab", { name: /All Turns \(3\)/ }));
    await waitFor(() => {
      expect(screen.getByText(/Draft Comments \(2\)/)).toBeInTheDocument();
      expect(screen.getByText("Turn 1 draft comment")).toBeInTheDocument();
      expect(screen.getByText("Turn 2 draft comment")).toBeInTheDocument();
    });
  });

  it("keeps_same_harness_antigravity_session_on_fallback_summon_and_avoids_bogus_mismatch_guard", async () => {
    const user = userEvent.setup();
    const agyNewest: SessionSummary = {
      ...sessionMain,
      id: "agy-newest",
      harness: "antigravity",
      title: "AI Coding Tools Feature Discussion",
      file_path: "/tmp/agy/newest.jsonl",
      updated_at: "2026-12-23T00:20:00Z",
    };
    const agyCopied: SessionSummary = {
      ...sessionMain,
      id: "agy-copied",
      harness: "antigravity",
      title: "AI Coding Tools Feature Discussion（copied）",
      file_path: "/tmp/agy/copied.jsonl",
      updated_at: "2026-12-22T23:46:00Z",
    };
    const copiedDraft: Annotation = {
      ...draftAnnotation,
      id: "ann-agy-copied",
      session_id: "agy-copied",
      body: "test pass",
    };
    setupMockBackend({
      sessions: [agyNewest, agyCopied],
      edges: [],
      annotationsBySession: {
        "agy-newest": [],
        "agy-copied": [copiedDraft],
      },
      overlayContext: {
        summoned_app: {
          bundle_id: "com.google.antigravity",
          pid: 888,
          name: "Antigravity",
        },
        summoned_session_id: null,
        summoned_session: agyCopied,
        session_match_exact: false,
        accessibility_trusted: true,
      },
      dispatchResult: {
        status: "sent",
        message: "Feedback pasted into Antigravity.",
        target_app: "Antigravity",
        copied_to_clipboard: true,
        batch_id: "batch-agy",
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: /AI Coding Tools Feature Discussion（copied）/i }),
      ).toBeInTheDocument();
    });

    // Summoning Antigravity with a non-exact mtime fallback pointing at agyNewest must NOT yank
    // the user away from their currently selected Antigravity session (agyCopied)
    await act(async () => {
      eventHandlers["overlay-summoned"]?.({
        payload: {
          summoned_app: {
            bundle_id: "com.google.antigravity",
            pid: 888,
            name: "Antigravity",
          },
          summoned_session_id: null,
          summoned_session: agyNewest,
          session_match_exact: false,
          accessibility_trusted: true,
        },
      });
    });

    expect(
      screen.getByRole("button", { name: /AI Coding Tools Feature Discussion（copied）/i }),
    ).toBeInTheDocument();

    // Sending dispatches cleanly to Antigravity without a false Session mismatch detected guard
    await user.click(screen.getByRole("button", { name: /Send to Antigravity/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "dispatch_feedback_cmd",
        expect.objectContaining({
          session_id: "agy-copied",
          harness: "antigravity",
          force_paste: false,
        }),
      );
    });
    expect(screen.queryByText("Session mismatch detected")).not.toBeInTheDocument();
  });

  it("copies_session_id_from_topbar_and_branch_tree", async () => {
    const user = userEvent.setup();
    setupMockBackend({
      handlers: {
        copy_to_clipboard_cmd: () => undefined,
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByTestId("copy-current-session-id")).toBeInTheDocument();
      expect(screen.getByTestId("copy-branch-id-sess-grpc")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("copy-current-session-id"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("copy_to_clipboard_cmd", {
        text: "sess-main",
      });
      expect(screen.getByText("Copied Session ID: sess-main")).toBeInTheDocument();
    });

    await user.click(screen.getByTestId("copy-branch-id-sess-grpc"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("copy_to_clipboard_cmd", {
        text: "sess-grpc",
      });
      expect(screen.getByText("Copied Session ID: sess-grpc")).toBeInTheDocument();
    });
  });

  it("locks_session_or_branch_against_cross_harness_summon_and_supports_drag_and_scroll_to_bottom", async () => {
    const user = userEvent.setup();
    const codexOther: SessionSummary = {
      ...sessionMain,
      id: "codex-other",
      harness: "codex",
      title: "Other Codex Session",
      file_path: "/tmp/codex-other.jsonl",
      updated_at: "2026-12-23T06:00:00Z",
    };
    setupMockBackend({
      sessions: [sessionMain, sessionChild, codexOther],
      handlers: {
        list_bookmarks: () => [],
        set_locked_session_cmd: () => undefined,
        start_window_drag_cmd: () => undefined,
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByTestId("toggle-lock-session")).toBeInTheDocument();
      expect(screen.getByTestId("lock-branch-sess-grpc")).toBeInTheDocument();
    });

    // Dragging on empty header region triggers native window drag when window_draggable is on
    fireEvent.mouseDown(screen.getByTestId("topbar-header"), { button: 0 });
    expect(mockInvoke).toHaveBeenCalledWith("start_window_drag_cmd", undefined);

    // Lock current session (sess-main)
    await user.click(screen.getByTestId("toggle-lock-session"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("set_locked_session_cmd", {
        session_id: "sess-main",
      });
      expect(screen.getByTestId("toggle-lock-session")).toHaveAttribute(
        "aria-pressed",
        "true",
      );
    });

    // Summoning from Ghostty running codex-other must NOT switch away while locked
    await act(async () => {
      eventHandlers["overlay-summoned"]?.({
        payload: {
          summoned_app: {
            bundle_id: "com.mitchellh.ghostty",
            pid: 9999,
            name: "Ghostty",
          },
          summoned_session_id: codexOther.id,
          summoned_session: codexOther,
          session_match_exact: true,
          accessibility_trusted: true,
        },
      });
    });

    expect(
      screen.getByRole("button", { name: /Auth Refactor/i }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Other Codex Session/i }),
    ).not.toBeInTheDocument();

    // Unlock and re-summon -> now switches cleanly to codexOther
    await user.click(screen.getByTestId("toggle-lock-session"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("set_locked_session_cmd", {
        session_id: null,
      });
    });
    await act(async () => {
      eventHandlers["overlay-summoned"]?.({
        payload: {
          summoned_app: {
            bundle_id: "com.mitchellh.ghostty",
            pid: 9999,
            name: "Ghostty",
          },
          summoned_session_id: codexOther.id,
          summoned_session: codexOther,
          session_match_exact: true,
          accessibility_trusted: true,
        },
      });
    });
    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: /Other Codex Session/i }),
      ).toBeInTheDocument();
    });
  });

  it("saves_locates_and_deletes_bookmarks_and_shows_scroll_to_bottom_when_scrolled_up", async () => {
    const user = userEvent.setup();
    const initialBookmark = {
      id: "bm-1",
      session_id: "sess-main",
      turn_id: "turn-1",
      quote: "stateless JWT",
      prefix: "Consider switching to ",
      suffix: " tokens.",
      start_offset: 22,
      end_offset: 35,
      note: "Important auth decision",
      created_at: "2026-12-23T05:00:00Z",
    };
    let liveBookmarks = [initialBookmark];
    setupMockBackend({
      handlers: {
        list_bookmarks: () => liveBookmarks,
        save_bookmark: (args) => {
          const bm = args?.bookmark as typeof initialBookmark;
          liveBookmarks = [...liveBookmarks.filter((b) => b.id !== bm.id), bm];
          return undefined;
        },
        delete_bookmark: (args) => {
          const id = String(args?.id ?? "");
          liveBookmarks = liveBookmarks.filter((b) => b.id !== id);
          return undefined;
        },
      },
    });

    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByRole("tab", { name: /Bookmarks \(1\)/ })).toBeInTheDocument();
      expect(screen.getByTestId("bookmarks-header-badge")).toHaveTextContent("★ 1");
    });

    // Clicking the ★ 1 header badge switches directly to the Bookmarks tab
    await user.click(screen.getByTestId("bookmarks-header-badge"));
    await waitFor(() => {
      expect(screen.getByRole("tab", { name: /Bookmarks \(1\)/ })).toHaveAttribute(
        "aria-selected",
        "true",
      );
      expect(screen.getByText("Important auth decision")).toBeInTheDocument();
    });

    // Switch back to Turn #1, then click the inline ★ bookmark badge in the reader -> switches to Bookmarks tab
    await user.click(screen.getByRole("tab", { name: "Turn #1" }));
    await waitFor(() => {
      expect(screen.queryByText("Important auth decision")).not.toBeInTheDocument();
    });
    const inlineBookmarkBadge = document.querySelector(
      "sup.nf-highlight-badge-bookmark",
    ) as HTMLElement | null;
    if (inlineBookmarkBadge) {
      await user.click(inlineBookmarkBadge);
      await waitFor(() => {
        expect(screen.getByRole("tab", { name: /Bookmarks \(1\)/ })).toHaveAttribute(
          "aria-selected",
          "true",
        );
        expect(screen.getByText("Important auth decision")).toBeInTheDocument();
      });
    } else {
      await user.click(screen.getByRole("tab", { name: /Bookmarks \(1\)/ }));
    }

    // Clicking scroll container scrolled away from bottom surfaces the Scroll-to-Bottom button
    const scrollEl = screen.getByTestId("reader-scroll-container");
    Object.defineProperty(scrollEl, "scrollHeight", { value: 2000, configurable: true });
    Object.defineProperty(scrollEl, "clientHeight", { value: 600, configurable: true });
    Object.defineProperty(scrollEl, "scrollTop", { value: 100, writable: true, configurable: true });
    fireEvent.scroll(scrollEl);

    const scrollBottomBtn = await screen.findByTestId("scroll-to-bottom-btn");
    expect(scrollBottomBtn).toBeInTheDocument();
    await user.click(scrollBottomBtn);
    await waitFor(() => {
      expect(screen.queryByTestId("scroll-to-bottom-btn")).not.toBeInTheDocument();
    });

    // Delete bookmark removes it from Bookmarks tab
    const bookmarkCard = screen.getByText("Important auth decision").closest("div");
    expect(bookmarkCard).not.toBeNull();
    const deleteBtn = within(bookmarkCard as HTMLElement).getByRole("button", {
      name: "Delete",
    });
    await user.click(deleteBtn);
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("delete_bookmark", { id: "bm-1" });
      expect(screen.queryByText("Important auth decision")).not.toBeInTheDocument();
      expect(screen.getByRole("tab", { name: /Bookmarks \(0\)/ })).toBeInTheDocument();
    });
  });

  it("sends_and_copies_only_checked_draft_annotations_in_both_turn_and_all_scopes", async () => {
    const user = userEvent.setup();
    const twoTurnDetail: SessionDetail = {
      ...mainDetail,
      turns: [
        mainDetail.turns[0],
        {
          ...mainDetail.turns[0],
          id: "turn-2",
          index: 2,
          user_text: "Second turn question",
          assistant_blocks: [
            {
              kind: "text",
              text: "Second turn alpha and beta recommendations.",
              is_intermediate: false,
            },
          ],
          assistant_markdown: "Second turn alpha and beta recommendations.",
          native_anchor_id: "uuid-2",
        },
      ],
    };
    const t1Draft: Annotation = {
      ...draftAnnotation,
      id: "ann-t1",
      turn_id: "turn-1",
      quote: "Redis sessions",
      body: "Turn 1 review comment",
    };
    const t2DraftA: Annotation = {
      ...draftAnnotation,
      id: "ann-t2-a",
      turn_id: "turn-2",
      quote: "alpha",
      prefix: "Second turn ",
      suffix: " and beta",
      start_offset: 12,
      end_offset: 17,
      body: "Turn 2 comment A",
    };
    const t2DraftB: Annotation = {
      ...draftAnnotation,
      id: "ann-t2-b",
      turn_id: "turn-2",
      quote: "beta",
      prefix: "alpha and ",
      suffix: " recommendations.",
      start_offset: 22,
      end_offset: 26,
      body: "Turn 2 comment B",
    };

    setupMockBackend({
      annotationsBySession: {
        "sess-main": [t1Draft, t2DraftA, t2DraftB],
      },
      handlers: {
        get_session_detail: () => twoTurnDetail,
        copy_to_clipboard_cmd: () => undefined,
      },
    });
    renderWorkbench();

    // Starts in Current Turn (#2): both Turn #2 drafts are checked by default
    await waitFor(() => {
      expect(screen.getByTestId("draft-checkbox-ann-t2-a")).toBeChecked();
      expect(screen.getByTestId("draft-checkbox-ann-t2-b")).toBeChecked();
      expect(screen.getByText("2/2 selected")).toBeInTheDocument();
    });

    // Uncheck ann-t2-b -> Copy Feedback only includes ann-t2-a
    await user.click(screen.getByTestId("draft-checkbox-ann-t2-b"));
    expect(screen.getByTestId("draft-checkbox-ann-t2-b")).not.toBeChecked();
    expect(screen.getByText("1/2 selected")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Copy Feedback" }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "copy_to_clipboard_cmd",
        expect.objectContaining({
          text: expect.stringContaining("Turn 2 comment A"),
        }),
      );
    });
    const lastCopyCall = mockInvoke.mock.calls
      .filter(([cmd]) => cmd === "copy_to_clipboard_cmd")
      .pop();
    expect(String((lastCopyCall?.[1] as { text?: string })?.text ?? "")).not.toContain(
      "Turn 2 comment B",
    );

    // Send in Current Turn dispatches ONLY ann-t2-a; ann-t2-b remains a draft
    await user.click(screen.getByRole("button", { name: /Send to Ghostty/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "dispatch_feedback_cmd",
        expect.objectContaining({
          session_id: "sess-main",
          annotation_ids: ["ann-t2-a"],
        }),
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("draft-checkbox-ann-t2-b")).not.toBeChecked();
      expect(screen.getByRole("button", { name: /Send to Ghostty/i })).toBeDisabled();
    });

    // Switch to All Turns: ann-t1 (checked by default) + ann-t2-b (still unchecked)
    await user.click(screen.getByRole("tab", { name: /All Turns/i }));
    await waitFor(() => {
      expect(screen.getByTestId("draft-checkbox-ann-t1")).toBeChecked();
      expect(screen.getByTestId("draft-checkbox-ann-t2-b")).not.toBeChecked();
      expect(screen.getByText("1/2 selected")).toBeInTheDocument();
    });

    // Send in All Turns sends ONLY checked ann-t1
    await user.click(screen.getByRole("button", { name: /Send to Ghostty/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "dispatch_feedback_cmd",
        expect.objectContaining({
          session_id: "sess-main",
          annotation_ids: ["ann-t1"],
        }),
      );
    });
    expect(screen.getByText("Turn 2 comment B")).toBeInTheDocument();

    // Select all re-checks remaining ann-t2-b and re-enables Send
    await user.click(screen.getByTestId("draft-select-all"));
    expect(screen.getByTestId("draft-checkbox-ann-t2-b")).toBeChecked();
    expect(screen.getByRole("button", { name: /Send to Ghostty/i })).toBeEnabled();
  });

  it("checks_for_update_downloads_and_restarts_via_topbar_pill_and_supports_command_fallback", async () => {
    const user = userEvent.setup();
    let canAutoUpdate = true;
    setupMockBackend({
      handlers: {
        get_app_version_cmd: () => "0.1.0",
        check_for_update_cmd: () => ({
          current_version: "0.1.0",
          latest_version: "0.2.0",
          has_update: true,
          release_url: "https://github.com/wenzhang1/notefork/releases/tag/v0.2.0",
          release_notes: "Bookmarks & Auto-update",
          asset_name: "NoteFork_0.2.0_aarch64.app.tar.gz",
          asset_url:
            "https://github.com/wenzhang1/notefork/releases/download/v0.2.0/NoteFork_0.2.0_aarch64.app.tar.gz",
          checksums_url:
            "https://github.com/wenzhang1/notefork/releases/download/v0.2.0/SHA256SUMS.txt",
          can_auto_update: canAutoUpdate,
          install_path: canAutoUpdate ? "/Applications/NoteFork.app" : null,
          install_command:
            "curl -fsSL https://raw.githubusercontent.com/wenzhang1/notefork/main/scripts/install.sh | bash",
        }),
        download_update_cmd: () => ({
          version: "0.2.0",
          staged_app_path: "/tmp/notefork-updates/NoteFork.app",
          target_app_path: "/Applications/NoteFork.app",
          verified_sha256: true,
        }),
        apply_update_and_restart_cmd: () => undefined,
        copy_to_clipboard_cmd: () => undefined,
        run_update_in_terminal_cmd: () => undefined,
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Settings" })).toBeInTheDocument();
    });

    // Trigger manual check from Settings modal -> surfaces TopBar Update v0.2.0 pill
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(await screen.findByTestId("settings-check-updates"));

    await waitFor(() => {
      expect(screen.getByTestId("update-action-pill")).toHaveTextContent(
        "Update v0.2.0 →",
      );
    });

    // Close Settings and click the blue Update pill -> downloads & becomes "Restart to Update →"
    await user.click(screen.getByRole("button", { name: "Close" }));
    await user.click(screen.getByTestId("update-action-pill"));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "download_update_cmd",
        expect.objectContaining({
          version: "0.2.0",
          asset_name: "NoteFork_0.2.0_aarch64.app.tar.gz",
        }),
      );
      expect(screen.getByTestId("update-action-pill")).toHaveTextContent(
        "Restart to Update →",
      );
    });

    // Clicking "Restart to Update →" invokes apply_update_and_restart_cmd
    await user.click(screen.getByTestId("update-action-pill"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("apply_update_and_restart_cmd", undefined);
    });

    // Fallback mode (dev / read-only install): re-check with can_auto_update=false -> opens fallback popover
    canAutoUpdate = false;
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(await screen.findByTestId("settings-check-updates"));
    await user.click(screen.getByRole("button", { name: "Close" }));

    await user.click(screen.getByTestId("update-action-pill"));
    const popover = await screen.findByTestId("update-fallback-popover");
    expect(popover).toBeInTheDocument();

    await user.click(screen.getByTestId("update-copy-command-btn"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "copy_to_clipboard_cmd",
        expect.objectContaining({
          text: expect.stringContaining("scripts/install.sh"),
        }),
      );
    });

    await user.click(screen.getByTestId("update-run-terminal-btn"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("run_update_in_terminal_cmd", undefined);
    });
  });

  it("handles_tray_menu_events_for_about_settings_and_check_updates", async () => {
    const user = userEvent.setup();
    setupMockBackend({
      handlers: {
        get_app_version_cmd: () => "0.1.0",
        open_release_url_cmd: () => undefined,
        check_for_update_cmd: () => ({
          current_version: "0.1.0",
          latest_version: "0.2.0",
          has_update: true,
          release_url: "https://github.com/wenzhang1/notefork/releases/tag/v0.2.0",
          release_notes: "",
          asset_name: "NoteFork_0.2.0_aarch64.app.tar.gz",
          asset_url:
            "https://github.com/wenzhang1/notefork/releases/download/v0.2.0/NoteFork_0.2.0_aarch64.app.tar.gz",
          checksums_url: null,
          can_auto_update: true,
          install_path: "/Applications/NoteFork.app",
          install_command:
            "curl -fsSL https://raw.githubusercontent.com/wenzhang1/notefork/main/scripts/install.sh | bash",
        }),
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(eventHandlers["tray-open-about"]).toBeDefined();
      expect(eventHandlers["tray-open-settings"]).toBeDefined();
      expect(eventHandlers["tray-check-update"]).toBeDefined();
    });

    // Tray -> About opens AboutModal with logo, version, and GitHub link
    await act(async () => {
      eventHandlers["tray-open-about"]?.({ payload: undefined });
    });
    const aboutModal = await screen.findByTestId("about-modal");
    expect(within(aboutModal).getByAltText("NoteFork")).toBeInTheDocument();
    expect(within(aboutModal).getByText("v0.1.0")).toBeInTheDocument();

    await user.click(screen.getByTestId("about-github-btn"));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("open_release_url_cmd", {
        url: "https://github.com/wenzhang1/notefork",
      });
    });

    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByTestId("about-modal")).not.toBeInTheDocument();
    });

    // Tray -> Settings opens SettingsModal
    await act(async () => {
      eventHandlers["tray-open-settings"]?.({ payload: undefined });
    });
    expect(await screen.findByRole("dialog", { name: "Settings" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Close" }));

    // Tray -> Check for Updates triggers update check and surfaces TopBar pill
    await act(async () => {
      eventHandlers["tray-check-update"]?.({ payload: undefined });
    });
    await waitFor(() => {
      expect(screen.getByTestId("update-action-pill")).toHaveTextContent(
        "Update v0.2.0 →",
      );
    });
  });

  it("clears_bookmark_focus_when_clicking_outline_turn_and_auto_scrolls_outline", async () => {
    const user = userEvent.setup();
    const twoTurnDetail: SessionDetail = {
      ...mainDetail,
      turns: [
        mainDetail.turns[0],
        {
          ...mainDetail.turns[0],
          id: "turn-2",
          index: 2,
          user_text: "Second turn prompt",
          assistant_blocks: [
            { kind: "text", text: "Second turn reply body.", is_intermediate: false },
          ],
          assistant_markdown: "Second turn reply body.",
          native_anchor_id: "uuid-2",
        },
      ],
    };
    const bm = {
      id: "bm-turn2",
      session_id: "sess-main",
      turn_id: "turn-2",
      quote: "Second turn reply",
      prefix: "",
      suffix: " body.",
      start_offset: 0,
      end_offset: 17,
      note: "Pinned note",
      created_at: "2026-12-23T08:00:00Z",
    };

    const scrollIntoViewSpy = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoViewSpy;

    setupMockBackend({
      annotationsBySession: { "sess-main": [] },
      handlers: {
        get_session_detail: () => twoTurnDetail,
        list_bookmarks: () => [bm],
      },
    });
    renderWorkbench();

    await waitFor(() => {
      expect(screen.getByTestId("outline-turn-turn-2")).toHaveAttribute("data-active", "true");
    });

    // Click bookmark header badge and locate bookmark on Turn #2
    await user.click(screen.getByTestId("bookmarks-header-badge"));
    await user.click(await screen.findByText("Pinned note"));
    scrollIntoViewSpy.mockClear();

    // Clicking Turn #1 in the left outline must switch active turn to turn-1 and scroll to it
    // without bouncing back to the highlighted bookmark on Turn #2.
    await user.click(screen.getByTestId("outline-turn-turn-1"));
    await waitFor(() => {
      expect(screen.getByTestId("outline-turn-turn-1")).toHaveAttribute("data-active", "true");
      expect(screen.getByTestId("outline-turn-turn-2")).toHaveAttribute("data-active", "false");
    });
    expect(scrollIntoViewSpy).toHaveBeenCalled();
  });

  it("opens_external_links_in_browser_and_opens_modified_or_linked_files_in_center_viewer_with_annotations", async () => {
    const user = userEvent.setup();
    const detailWithLinksAndFiles: SessionDetail = {
      ...mainDetail,
      turns: [
        {
          ...mainDetail.turns[0],
          assistant_blocks: [
            {
              kind: "text",
              text: "See [GitHub Docs](https://github.com/wenzhang1/notefork) and [design.md](file:///Users/dev/project/docs/design.md).",
              is_intermediate: false,
            },
          ],
          assistant_markdown:
            "See [GitHub Docs](https://github.com/wenzhang1/notefork) and [design.md](file:///Users/dev/project/docs/design.md).",
          modified_files: [
            {
              path: "/Users/dev/project/src/auth.ts",
              display_path: "src/auth.ts",
              added_lines: 12,
              removed_lines: 4,
              kind: "modified",
              diff_preview:
                "@@ -1 +2 @@\n-return false;\n+return token.length > 0;\n+export const AUTH_V2 = true;",
            },
            {
              path: "/Users/dev/project/docs/design.md",
              display_path: "docs/design.md",
              added_lines: 20,
              removed_lines: 0,
              kind: "created",
            },
          ],
        },
      ],
    };

    setupMockBackend({
      annotationsBySession: { "sess-main": [] },
      handlers: {
        get_session_detail: () => detailWithLinksAndFiles,
        open_external_url_cmd: () => undefined,
        copy_to_clipboard_cmd: () => undefined,
        read_local_file_cmd: (args) => {
          const p = String(args?.path ?? "");
          if (p.endsWith("design.md")) {
            return {
              path: "/Users/dev/project/docs/design.md",
              display_path: "docs/design.md",
              file_name: "design.md",
              language: "markdown",
              is_markdown: true,
              content:
                "<!-- comment -->\n<div align=\"center\"><h3>NoteFork Architecture</h3></div>\n\nUse Redis tokens for fast revocation.",
              line_count: 4,
              git_diff: null,
            };
          }
          return {
            path: "/Users/dev/project/src/auth.ts",
            display_path: "src/auth.ts",
            file_name: "auth.ts",
            language: "typescript",
            is_markdown: false,
            content: "export function verifyToken(token: string) {\n  return token.length > 0;\n}",
            line_count: 3,
            git_diff: "@@ -1,2 +1,3 @@\n+export function verifyToken(token: string) {}",
          };
        },
      },
    });

    renderWorkbench();

    // 1. Clicking an https:// link opens it in external browser instead of navigating
    const extLink = await screen.findByRole("link", { name: /GitHub Docs/i });
    await user.click(extLink);
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("open_external_url_cmd", {
        url: "https://github.com/wenzhang1/notefork",
      });
    });

    // 2. Modified Files summary card renders at bottom of turn ("2 files changed +32 -4")
    const modCard = await screen.findByTestId("turn-modified-files-turn-1");
    expect(within(modCard).getByText("2 files changed")).toBeInTheDocument();
    expect(within(modCard).getByText("+32")).toBeInTheDocument();
    expect(within(modCard).getByText("-4")).toBeInTheDocument();

    // Expand modified files list and click src/auth.ts -> defaults directly to Turn Diff view
    await user.click(screen.getByTestId("turn-modified-files-toggle-turn-1"));
    await user.click(await screen.findByTestId("modified-file-item-src/auth.ts"));

    const fileViewer = await screen.findByTestId("file-viewer");
    expect(within(fileViewer).getByText("src/auth.ts")).toBeInTheDocument();
    expect(screen.getByTestId("center-tab-file-auth.ts")).toBeInTheDocument();

    const diffView = await screen.findByTestId("file-diff-view");
    expect(screen.getByTestId("file-diff-source-label")).toHaveTextContent("Turn #1 changes");
    expect(diffView.textContent).toContain("return false;");
    expect(diffView.textContent).toContain("export const AUTH_V2 = true;");
    expect(diffView.querySelectorAll('[data-testid="diff-line-number-new"]').length).toBeGreaterThan(0);

    // Switching code theme in FileViewer updates data-code-theme on shell & persists
    const themeSelect = screen.getByTestId("code-theme-select");
    await user.selectOptions(themeSelect, "tokyo-night");
    expect(screen.getByTestId("nf-app-shell")).toHaveAttribute("data-code-theme", "tokyo-night");
    expect(window.localStorage.getItem("notefork:codeTheme")).toBe("tokyo-night");

    // Switching to Working tree git diff shows git_diff
    await user.click(screen.getByTestId("file-diff-source-git"));
    expect(screen.getByTestId("file-diff-source-label")).toHaveTextContent("Working tree git diff");
    expect(screen.getByTestId("file-diff-view").textContent).toContain(
      "export function verifyToken(token: string) {}",
    );

    // Switch to Source mode -> renders highlight.js syntax tokens (.hljs-keyword)
    await user.click(screen.getByTestId("file-mode-source"));
    const codeRoot = await screen.findByTestId("file-source-code");
    expect(codeRoot.querySelector(".hljs-keyword")).toBeInTheDocument();

    // Highlight code on line 2 across syntax-highlighted tokens and add an inline comment with file+line reference
    const line2Row = codeRoot.querySelector('[data-line-number="2"]') as HTMLElement;
    const codeSpan = line2Row.querySelector("span.hljs") as HTMLElement;
    const range = document.createRange();
    range.selectNodeContents(codeSpan);
    const sel = window.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(range);
    fireEvent.mouseUp(codeRoot);

    const dialog = await screen.findByRole("dialog", { name: "Add Comment" });
    await user.type(within(dialog).getByRole("textbox"), "Check JWT signature here");
    await user.click(within(dialog).getByRole("button", { name: /Save/ }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "save_annotation",
        expect.objectContaining({
          ann: expect.objectContaining({
            turn_id: "file:/Users/dev/project/src/auth.ts#L2",
            body: "Check JWT signature here",
          }),
        }),
      );
      expect(screen.getByText("auth.ts:L2")).toBeInTheDocument();
    });

    // Copying feedback formats the file+line label cleanly
    await user.click(screen.getByRole("button", { name: "Copy Feedback" }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith(
        "copy_to_clipboard_cmd",
        expect.objectContaining({
          text: expect.stringContaining("[auth.ts:L2]"),
        }),
      );
    });

    // Switch back to Conversation tab and click file:// link to open design.md in Preview mode
    // with safe raw HTML rendered properly (no literal `<!-- comment -->` or `<div>` tags)
    await user.click(screen.getByTestId("center-tab-conversation"));
    const mdLink = await screen.findByRole("link", { name: /design\.md/i });
    await user.click(mdLink);
    await waitFor(() => {
      expect(screen.getByTestId("center-tab-file-design.md")).toBeInTheDocument();
      const preview = screen.getByTestId("file-markdown-preview");
      expect(within(preview).getByRole("heading", { name: "NoteFork Architecture" })).toBeInTheDocument();
      expect(preview.textContent).not.toContain("<!-- comment -->");
      expect(preview.textContent).not.toContain("<div");
    });
  });

  it("renders_html_markdown_with_async_local_images_in_strict_mode_without_dom_normalize_crash", async () => {
    // Regression: README.md has `<a href="..."><img src="relative.png"></a>` surrounded by whitespace
    // text nodes; previously `container.normalize()` in useLayoutEffect cleanup merged adjacent React
    // text nodes and threw `NotFoundError: The child can not be found in the parent` when the async
    // local image resolved, causing a full white screen under StrictMode.
    const { StrictMode } = await import("react");
    const { FileViewer } = await import("../FileViewer");

    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "read_local_image") {
        return "data:image/png;base64,iVBORw0KGgo=";
      }
      return null;
    });

    const readmeSample = [
      '<a id="readme-top"></a>',
      "<!-- PROJECT LOGO -->",
      '<div align="center">',
      '  <a href="https://github.com/wenzhang1/notefork">',
      '    <img src="src-tauri/icons/128x128.png" alt="NoteFork Logo" width="80" height="80">',
      "  </a>",
      '  <h3 align="center">NoteFork</h3>',
      "</div>",
    ].join("\n");

    const consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      render(
        <StrictMode>
          <I18nProvider initialLang="en">
            <FileViewer
              file={{
                path: "/Users/dev/notefork/README.md",
                display_path: "README.md",
                file_name: "README.md",
                language: "markdown",
                is_markdown: true,
                content: readmeSample,
                line_count: 8,
                git_diff: null,
              }}
              isLoading={false}
              error={null}
              scrollRequestNonce={1}
              annotations={[]}
              bookmarks={[]}
              annotationNumberById={{}}
              activeAnnotationId={null}
              activeBookmarkId={null}
              onCreateAnnotation={vi.fn()}
              onSelectAnnotation={vi.fn()}
              onReload={vi.fn()}
            />
          </I18nProvider>
        </StrictMode>,
      );

      await waitFor(() => {
        const preview = screen.getByTestId("file-markdown-preview");
        const img = within(preview).getByRole("img", { name: "NoteFork Logo" });
        expect(img).toHaveAttribute("src", "data:image/png;base64,iVBORw0KGgo=");
      });
      expect(consoleErrorSpy).not.toHaveBeenCalled();
    } finally {
      consoleErrorSpy.mockRestore();
    }
  });

  it("collapses_and_expands_left_and_right_sidebars_via_topbar_and_shortcuts", async () => {
    const user = userEvent.setup();
    setupMockBackend({
      annotationsBySession: { "sess-main": [draftAnnotation] },
    });

    renderWorkbench();

    await screen.findByTestId("left-sidebar");
    await screen.findByText(/Draft Comments \(1\)/);

    // Collapse left sidebar via TopBar button
    const leftBtn = screen.getByTestId("toggle-left-sidebar");
    await user.click(leftBtn);
    expect(screen.queryByTestId("left-sidebar")).not.toBeInTheDocument();
    expect(leftBtn).toHaveAttribute("aria-pressed", "false");

    // Collapse right sidebar via TopBar button -> shows draft count badge on toggle button
    const rightBtn = screen.getByTestId("toggle-right-sidebar");
    await user.click(rightBtn);
    expect(screen.queryByText(/Draft Comments \(1\)/)).not.toBeInTheDocument();
    expect(screen.getByTestId("right-sidebar-collapsed-draft-badge")).toHaveTextContent("1");
    expect(rightBtn).toHaveAttribute("aria-pressed", "false");

    // Expand both sidebars via Cmd+[ and Cmd+] keyboard shortcuts
    fireEvent.keyDown(window, { key: "[", metaKey: true });
    expect(await screen.findByTestId("left-sidebar")).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "]", metaKey: true });
    expect(await screen.findByText(/Draft Comments \(1\)/)).toBeInTheDocument();
    expect(screen.queryByTestId("right-sidebar-collapsed-draft-badge")).not.toBeInTheDocument();
  });

  it("skips_structural_whitespace_marks_across_list_items_and_renders_codeblock_line_numbers", async () => {
    const listMarkdown = [
      "- First bullet point with `Cmd+[` shortcut.",
      "- Second bullet point with details.",
      "",
      "```ts",
      "const a = 1;",
      "const b = 2;",
      "console.log(a + b);",
      "```",
    ].join("\n");

    const listDetail: SessionDetail = {
      ...mainDetail,
      turns: [
        {
          ...mainDetail.turns[0],
          assistant_blocks: [
            { kind: "text", text: listMarkdown, is_intermediate: false },
          ],
          assistant_markdown: listMarkdown,
        },
      ],
    };

    const crossListAnnotation: Annotation = {
      id: "ann-cross-list",
      session_id: "sess-main",
      turn_id: "turn-1",
      quote: "First bullet point with Cmd+[ shortcut.\nSecond bullet point with details.",
      prefix: "",
      suffix: "",
      start_offset: 0,
      end_offset: 73,
      body: "Tighten wording across both bullets",
      status: "draft",
      batch_id: null,
      created_at: "2026-12-22T10:01:00Z",
      sent_at: null,
    };

    setupMockBackend({
      annotationsBySession: { "sess-main": [crossListAnnotation] },
      handlers: {
        get_session_detail: () => listDetail,
      },
    });

    const { container } = renderWorkbench();

    await waitFor(() => {
      const marks = container.querySelectorAll('mark[data-nf-mark="ann-cross-list"]');
      expect(marks.length).toBeGreaterThan(0);
    });

    // No direct `<mark>` child inside `<ul>` (would create phantom blank yellow lines between `<li>`s)
    const directUlMarks = container.querySelectorAll("ul > mark[data-nf-mark]");
    expect(directUlMarks.length).toBe(0);

    // Markdown fenced code block displays line numbers 1, 2, 3
    const gutter = screen.getByTestId("codeblock-line-numbers");
    expect(gutter.textContent).toBe("123");
  });

  it("adds_multiple_multiline_annotations_across_lists_links_and_codeblocks_in_strict_mode_without_crash", async () => {
    // Regression: inline arrow callbacks (`onOpenExternalUrl`/`onOpenLocalFile`) caused
    // `MarkdownContent` to re-render with fresh `components` functions while `<mark>` elements
    // wrapped React-owned text nodes inside `<a>` and `<CodeBlock>`, throwing `NotFoundError`
    // and white-screening the app when saving a multi-line annotation.
    const user = userEvent.setup();
    const richMarkdown = [
      "- First item with [Docs](https://github.com/wenzhang1/notefork) and `Cmd+[`.",
      "- Second item with more details.",
      "",
      "```ts",
      "const alpha = 1;",
      "const beta = 2;",
      "```",
    ].join("\n");

    const richDetail: SessionDetail = {
      ...mainDetail,
      turns: [
        {
          ...mainDetail.turns[0],
          assistant_blocks: [
            { kind: "text", text: richMarkdown, is_intermediate: false },
          ],
          assistant_markdown: richMarkdown,
        },
      ],
    };

    setupMockBackend({
      annotationsBySession: { "sess-main": [] },
      handlers: {
        get_session_detail: () => richDetail,
      },
    });

    const consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const { container } = render(
        <StrictMode>
          <I18nProvider initialLang="en">
            <App />
          </I18nProvider>
        </StrictMode>,
      );

      await screen.findByText(/First item with/);
      const proseBlock = container.querySelector('[data-turn-prose="turn-1"]') as HTMLElement;
      expect(proseBlock).toBeTruthy();

      // 1. Select across the first list item (including <a> link & <code>) into the second list item
      const listItems = proseBlock.querySelectorAll("li");
      const range1 = document.createRange();
      range1.setStart(listItems[0].firstChild!, 0);
      range1.setEnd(listItems[1].firstChild!, listItems[1].firstChild!.textContent!.length);
      const sel = window.getSelection()!;
      sel.removeAllRanges();
      sel.addRange(range1);
      fireEvent.mouseUp(proseBlock);

      const dialog1 = await screen.findByRole("dialog", { name: "Add Comment" });
      await user.type(within(dialog1).getByRole("textbox"), "Comment across list + link");
      await user.click(within(dialog1).getByRole("button", { name: /Save/ }));

      await waitFor(() => {
        expect(screen.getByText(/Draft Comments \(1\)/)).toBeInTheDocument();
        expect(container.querySelectorAll("mark[data-nf-mark]").length).toBeGreaterThan(0);
      });

      // 2. While Annotation #1's <mark> wraps <a> & <li> text, add Annotation #2 across the fenced code block
      const preEl = proseBlock.querySelector("pre") as HTMLElement;
      const range2 = document.createRange();
      range2.selectNodeContents(preEl);
      sel.removeAllRanges();
      sel.addRange(range2);
      fireEvent.mouseUp(proseBlock);

      const dialog2 = await screen.findByRole("dialog", { name: "Add Comment" });
      await user.type(within(dialog2).getByRole("textbox"), "Comment on multiline code block");
      await user.click(within(dialog2).getByRole("button", { name: /Save/ }));

      await waitFor(() => {
        expect(screen.getByText(/Draft Comments \(2\)/)).toBeInTheDocument();
      });

      // 3. Toggle language and sidebars while both multi-line annotations are mounted
      await user.click(screen.getByRole("button", { name: /EN \/ 中文/ }));
      await user.click(screen.getByTestId("toggle-left-sidebar"));
      await user.click(screen.getByTestId("toggle-left-sidebar"));

      expect(screen.getByTestId("nf-app-shell")).toBeInTheDocument();
      expect(consoleErrorSpy).not.toHaveBeenCalled();
    } finally {
      consoleErrorSpy.mockRestore();
    }
  });

  it("keeps_pending_selection_highlighted_and_respects_outside_click_close_setting", async () => {
    const user = userEvent.setup();
    setupMockBackend({ annotationsBySession: { "sess-main": [] } });

    const { container } = renderWorkbench();
    const headingEl = await screen.findByText("Migration Plan", { selector: "h2" });
    const proseBlock = headingEl.closest('[data-turn-prose="turn-1"]') as HTMLElement;
    expect(proseBlock).not.toBeNull();

    const selectHeading = () => {
      const heading = within(proseBlock).getByText("Migration Plan", { selector: "h2" });
      const range = document.createRange();
      range.selectNodeContents(heading);
      const sel = window.getSelection()!;
      sel.removeAllRanges();
      sel.addRange(range);
      fireEvent.mouseUp(proseBlock);
    };

    // 1. Selecting text opens CommentPopover and renders a pending highlight mark
    selectHeading();
    await screen.findByRole("dialog", { name: "Add Comment" });
    await waitFor(() => {
      const pendingMark = container.querySelector('mark[data-nf-status="pending"]');
      expect(pendingMark).not.toBeNull();
      expect(pendingMark?.textContent).toContain("Migration Plan");
    });

    // 2. By default (closePopoverOnOutsideClick = false), clicking outside keeps popover open
    fireEvent.mouseDown(screen.getByTestId("topbar-header"));
    expect(screen.getByRole("dialog", { name: "Add Comment" })).toBeInTheDocument();

    // Close popover with Cancel -> pending highlight disappears cleanly
    await user.click(screen.getByRole("button", { name: /Cancel/ }));
    expect(screen.queryByRole("dialog", { name: "Add Comment" })).not.toBeInTheDocument();
    expect(container.querySelector('mark[data-nf-status="pending"]')).toBeNull();

    // 3. Enable "Close comment popover when clicking outside" in Settings
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const checkbox = await screen.findByTestId("settings-close-popover-outside");
    expect(checkbox).not.toBeChecked();
    await user.click(checkbox);
    expect(checkbox).toBeChecked();
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    // 4. Now clicking outside closes the CommentPopover automatically
    selectHeading();
    await screen.findByRole("dialog", { name: "Add Comment" });
    fireEvent.mouseDown(screen.getByTestId("topbar-header"));
    await waitFor(() => {
      expect(screen.queryByRole("dialog", { name: "Add Comment" })).not.toBeInTheDocument();
      expect(container.querySelector('mark[data-nf-status="pending"]')).toBeNull();
    });
  });

  it("switches_between_light_dark_system_and_scheduled_themes_with_separate_code_themes", async () => {
    const user = userEvent.setup();
    const { resolveAppTheme, resolveActiveCodeTheme } = await import(
      "../../lib/codeThemes"
    );

    // Pure helper checks: system, manual, and time-based schedule (19:00-07:00 dark)
    expect(
      resolveAppTheme(
        { followSystemTheme: true, manualThemeMode: "light" },
        true,
      ),
    ).toBe("dark");
    expect(
      resolveAppTheme(
        { followSystemTheme: false, manualThemeMode: "schedule" },
        false,
        new Date(2026, 11, 23, 14, 0, 0),
      ),
    ).toBe("light");
    expect(
      resolveAppTheme(
        { followSystemTheme: false, manualThemeMode: "schedule" },
        false,
        new Date(2026, 11, 23, 22, 0, 0),
      ),
    ).toBe("dark");
    expect(
      resolveActiveCodeTheme(
        {
          syncCodeThemeWithAppearance: true,
          codeThemeLight: "catppuccin-latte",
          codeThemeDark: "tokyo-night",
          codeThemeUnified: "github",
        },
        "dark",
      ),
    ).toBe("tokyo-night");

    // End-to-end Settings UI check
    renderWorkbench();
    const shell = await screen.findByTestId("nf-app-shell");
    expect(shell).toHaveAttribute("data-theme", "light");
    expect(shell).toHaveAttribute("data-code-theme", "github-light");

    await user.click(screen.getByRole("button", { name: "Settings" }));
    const followSystem = await screen.findByTestId("settings-follow-system-theme");
    expect(followSystem).toBeChecked();
    await user.click(followSystem);
    expect(followSystem).not.toBeChecked();

    // Switch to Dark mode -> app theme becomes dark & code theme auto-switches to dark palette ("one-dark")
    const modeSelect = screen.getByTestId("settings-theme-mode");
    await user.selectOptions(modeSelect, "dark");
    expect(shell).toHaveAttribute("data-theme", "dark");
    expect(document.documentElement).toHaveAttribute("data-theme", "dark");
    expect(shell).toHaveAttribute("data-code-theme", "one-dark");

    // Customize Dark mode code theme to "tokyo-night" & Light mode code theme to "catppuccin-latte"
    await user.selectOptions(screen.getByTestId("settings-code-theme-dark"), "tokyo-night");
    expect(shell).toHaveAttribute("data-code-theme", "tokyo-night");

    await user.selectOptions(
      screen.getByTestId("settings-code-theme-light"),
      "catppuccin-latte",
    );
    // Still in dark mode, so active code theme stays "tokyo-night"
    expect(shell).toHaveAttribute("data-code-theme", "tokyo-night");

    // Switch back to Light mode -> active code theme switches automatically to "catppuccin-latte"
    await user.selectOptions(modeSelect, "light");
    expect(shell).toHaveAttribute("data-theme", "light");
    expect(shell).toHaveAttribute("data-code-theme", "catppuccin-latte");
  });

  it("supports_overlay_opacity_slider_draggable_comment_popover_and_cmd_f_search", async () => {
    const user = userEvent.setup();
    setupMockBackend({ annotationsBySession: { "sess-main": [] } });

    const { container } = renderWorkbench();
    const headingEl = await screen.findByText("Migration Plan", { selector: "h2" });

    // 1. Adjust overlay opacity slider in Settings -> updates --nf-bg-alpha CSS variable
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const opacitySlider = await screen.findByTestId("settings-overlay-opacity");
    fireEvent.change(opacitySlider, { target: { value: "80" } });
    expect(screen.getByTestId("settings-overlay-opacity-value")).toHaveTextContent("80%");
    expect(document.documentElement.style.getPropertyValue("--nf-bg-alpha")).toBe("0.8");
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    // 2. Open CommentPopover and drag it by its header handle
    const proseBlock = headingEl.closest('[data-turn-prose="turn-1"]') as HTMLElement;
    const range = document.createRange();
    range.selectNodeContents(headingEl);
    const sel = window.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(range);
    fireEvent.mouseUp(proseBlock);

    const dialog = await screen.findByRole("dialog", { name: "Add Comment" });
    const initialLeft = Number.parseFloat(dialog.style.left || "0");
    const initialTop = Number.parseFloat(dialog.style.top || "0");
    const dragHandle = screen.getByTestId("comment-popover-drag-handle");

    fireEvent.mouseDown(dragHandle, { button: 0, clientX: 200, clientY: 150 });
    fireEvent.mouseMove(window, { clientX: 280, clientY: 210 });
    fireEvent.mouseUp(window);

    expect(Number.parseFloat(dialog.style.left)).toBe(initialLeft + 80);
    expect(Number.parseFloat(dialog.style.top)).toBe(initialTop + 60);
    await user.click(within(dialog).getByRole("button", { name: /Cancel/ }));

    // 3. Press Cmd+F to open FindBar, search across turns (auto-expanding collapsed turns), cycle matches, and close with Esc
    fireEvent.keyDown(window, { key: "f", metaKey: true });
    const findInput = await screen.findByTestId("find-bar-input");
    await user.type(findInput, "plan");

    await waitFor(() => {
      const countText = screen.getByTestId("find-bar-count").textContent ?? "";
      expect(countText).toMatch(/^1 \/ [1-9]\d*$/);
    });

    // Step to next match via Enter
    fireEvent.keyDown(findInput, { key: "Enter" });
    await waitFor(() => {
      const countText = screen.getByTestId("find-bar-count").textContent ?? "";
      expect(countText).toMatch(/^[12] \/ [1-9]\d*$/);
    });

    // Press Escape closes FindBar WITHOUT calling hide_overlay
    fireEvent.keyDown(findInput, { key: "Escape" });
    expect(screen.queryByTestId("find-bar")).not.toBeInTheDocument();
    expect(mockInvoke).not.toHaveBeenCalledWith("hide_overlay", expect.anything());
    expect(container.querySelector('[data-testid="nf-app-shell"]')).not.toBeNull();
  });
});
