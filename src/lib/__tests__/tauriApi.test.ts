import { beforeEach, describe, expect, it, vi } from "vitest";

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

import { tauriApi } from "../tauriApi";
import type { Annotation, BranchRequest, UserPreferences } from "../../types/domain";

describe("tauriApi", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockIsTauri.mockReturnValue(true);
    mockInvoke.mockResolvedValue(undefined);
    mockListen.mockResolvedValue(() => {});
  });

  it("wraps all 22 Tauri commands with exact command names and snake_case argument keys", async () => {
    const ann: Annotation = {
      id: "a1",
      session_id: "s1",
      turn_id: "t1",
      quote: "q",
      prefix: "p",
      suffix: "s",
      start_offset: 0,
      end_offset: 1,
      body: "b",
      status: "draft",
      batch_id: null,
      created_at: "2026-12-22T01:00:00Z",
      sent_at: null,
    };
    const branchReq: BranchRequest = {
      harness: "claude",
      source_session_id: "s1",
      source_file_path: "/tmp/s1.jsonl",
      source_cwd: "/tmp/repo",
      target_turn_id: "t1",
      target_turn_index: 1,
      target_anchor_id: "u1",
      label: "try-alt",
      notes: "note",
      excluded_turn_ids: [],
      selected_turn_ids: [],
      isolate_worktree: false,
      worktree_base: null,
      opening_prompt: null,
      is_latest_turn: true,
    };
    const prefs: UserPreferences = {
      language: "en",
      hotkey: "Option+Space",
      auto_enter: false,
      feedback_template_en: "{{items}}",
      feedback_template_zh: "{{items}}",
      hide_dock_icon: true,
    };

    await tauriApi.listSessions();
    expect(mockInvoke).toHaveBeenLastCalledWith("list_sessions", undefined);

    await tauriApi.getSessionDetail("claude", "/tmp/s1.jsonl");
    expect(mockInvoke).toHaveBeenLastCalledWith("get_session_detail", {
      harness: "claude",
      file_path: "/tmp/s1.jsonl",
    });

    await tauriApi.listAnnotations("s1", false);
    expect(mockInvoke).toHaveBeenLastCalledWith("list_annotations", {
      session_id: "s1",
      include_sent: false,
    });

    await tauriApi.saveAnnotation(ann);
    expect(mockInvoke).toHaveBeenLastCalledWith("save_annotation", { ann });

    await tauriApi.deleteAnnotation("a1");
    expect(mockInvoke).toHaveBeenLastCalledWith("delete_annotation", { id: "a1" });

    await tauriApi.dispatchFeedback("s1", ["a1"], "hello", false, false);
    expect(mockInvoke).toHaveBeenLastCalledWith("dispatch_feedback_cmd", {
      session_id: "s1",
      annotation_ids: ["a1"],
      formatted_text: "hello",
      auto_enter: false,
      force_paste: false,
    });

    await tauriApi.branchSession(branchReq);
    expect(mockInvoke).toHaveBeenLastCalledWith("branch_session_cmd", { req: branchReq });

    await tauriApi.returnToBranch("claude", "s1", "/tmp/repo", "Main");
    expect(mockInvoke).toHaveBeenLastCalledWith("return_to_branch_cmd", {
      harness: "claude",
      session_id: "s1",
      cwd: "/tmp/repo",
      title: "Main",
    });

    await tauriApi.listBranchEdges();
    expect(mockInvoke).toHaveBeenLastCalledWith("list_branch_edges", undefined);

    await tauriApi.updateBranchMeta("s2", "new-label", "new-notes");
    expect(mockInvoke).toHaveBeenLastCalledWith("update_branch_meta_cmd", {
      child_session_id: "s2",
      label: "new-label",
      notes: "new-notes",
    });

    await tauriApi.listPendingLinks();
    expect(mockInvoke).toHaveBeenLastCalledWith("list_pending_links", undefined);

    await tauriApi.confirmPendingLink("p1", "conv-2");
    expect(mockInvoke).toHaveBeenLastCalledWith("confirm_pending_link", {
      pending_id: "p1",
      new_session_id: "conv-2",
    });

    await tauriApi.dismissPendingLink("p1");
    expect(mockInvoke).toHaveBeenLastCalledWith("dismiss_pending_link", {
      pending_id: "p1",
    });

    await tauriApi.listGitCommits("/tmp/repo");
    expect(mockInvoke).toHaveBeenLastCalledWith("list_git_commits", {
      cwd: "/tmp/repo",
    });

    await tauriApi.listWorktrees();
    expect(mockInvoke).toHaveBeenLastCalledWith("list_worktrees_cmd", undefined);

    await tauriApi.removeWorktree("/tmp/repo", "/tmp/wt/1", true);
    expect(mockInvoke).toHaveBeenLastCalledWith("remove_worktree_cmd", {
      repo_root: "/tmp/repo",
      wt_path: "/tmp/wt/1",
      force: true,
    });

    await tauriApi.revealWorktree("/tmp/wt/1", false);
    expect(mockInvoke).toHaveBeenLastCalledWith("reveal_worktree_cmd", {
      wt_path: "/tmp/wt/1",
      open_in_ghostty: false,
    });

    await tauriApi.getPreferences();
    expect(mockInvoke).toHaveBeenLastCalledWith("get_preferences_cmd", undefined);

    await tauriApi.savePreferences(prefs);
    expect(mockInvoke).toHaveBeenLastCalledWith("save_preferences_cmd", { prefs });

    await tauriApi.getOverlayContext();
    expect(mockInvoke).toHaveBeenLastCalledWith("get_overlay_context", undefined);

    await tauriApi.hideOverlay();
    expect(mockInvoke).toHaveBeenLastCalledWith("hide_overlay_cmd", undefined);

    await tauriApi.openAccessibilitySettings();
    expect(mockInvoke).toHaveBeenLastCalledWith("open_accessibility_settings_cmd", undefined);

    expect(mockInvoke).toHaveBeenCalledTimes(22);
  });

  it("subscribes to Tauri events and gracefully returns a no-op unlisten in non-Tauri environments", async () => {
    const onUpdated = vi.fn();
    const onCandidate = vi.fn();
    const onSummoned = vi.fn();

    await tauriApi.onSessionUpdated(onUpdated);
    expect(mockListen).toHaveBeenCalledWith("session-updated", expect.any(Function));

    await tauriApi.onPendingLinkCandidate(onCandidate);
    expect(mockListen).toHaveBeenCalledWith("pending-link-candidate", expect.any(Function));

    await tauriApi.onOverlaySummoned(onSummoned);
    expect(mockListen).toHaveBeenCalledWith("overlay-summoned", expect.any(Function));

    // Simulate non-Tauri failure in listen
    mockIsTauri.mockReturnValue(false);
    mockListen.mockRejectedValueOnce(new TypeError("no __TAURI_INTERNALS__"));
    const unlisten = await tauriApi.onSessionUpdated(onUpdated);
    expect(typeof unlisten).toBe("function");
    expect(() => unlisten()).not.toThrow();
  });
});
