import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  Annotation,
  Bookmark,
  BranchEdge,
  BranchLaunchResult,
  BranchRequest,
  DispatchResult,
  GitCommitInfo,
  HarnessKind,
  LocalFileContent,
  OverlayContext,
  PendingLink,
  ReturnBranchResult,
  SessionDetail,
  SessionPage,
  SessionSummary,
  SessionWindow,
  TurnStepsPayload,
  UpdateCheckResult,
  UpdateDownloadResult,
  UserPreferences,
  WorktreeView,
} from "../types/domain";

export interface SessionUpdatedEvent {
  harness: HarnessKind;
  session_id: string;
  path: string;
}

export interface PendingLinkCandidateEvent {
  session_id: string;
  path: string;
}

async function subscribeEvent<T>(
  eventName: string,
  handler: (payload: T) => void,
): Promise<UnlistenFn> {
  try {
    return await listen<T>(eventName, (event) => {
      handler(event.payload);
    });
  } catch (err) {
    if (!isTauri()) {
      return () => {};
    }
    throw err;
  }
}

export const tauriApi = {
  listSessions(): Promise<SessionSummary[]> {
    return invoke<SessionSummary[]>("list_sessions", undefined);
  },

  listSessionsPage(
    harness: HarnessKind | null,
    offset: number,
    limit: number,
    search: string | null = null,
  ): Promise<SessionPage> {
    return invoke<SessionPage>("list_sessions_page", {
      harness,
      offset,
      limit,
      search,
    });
  },

  getSessionDetail(
    harness: HarnessKind,
    file_path: string,
  ): Promise<SessionDetail> {
    return invoke<SessionDetail>("get_session_detail", {
      harness,
      file_path,
    });
  },

  getSessionWindow(
    harness: HarnessKind,
    file_path: string,
    end_exclusive: number | null,
    limit: number,
    focus_turn_index: number | null = null,
  ): Promise<SessionWindow> {
    return invoke<SessionWindow>("get_session_window", {
      harness,
      file_path,
      end_exclusive,
      limit,
      focus_turn_index,
    });
  },

  getTurnSteps(
    harness: HarnessKind,
    file_path: string,
    turn_id: string,
  ): Promise<TurnStepsPayload> {
    return invoke<TurnStepsPayload>("get_turn_steps", {
      harness,
      file_path,
      turn_id,
    });
  },

  readLocalImage(path: string): Promise<string | null> {
    return invoke<string | null>("read_local_image", { path });
  },

  readLocalFile(
    path: string,
    workspace_root: string | null = null,
  ): Promise<LocalFileContent> {
    return invoke<LocalFileContent>("read_local_file_cmd", {
      path,
      workspace_root,
    });
  },

  openExternalUrl(url: string): Promise<void> {
    return invoke<void>("open_external_url_cmd", { url });
  },

  listAnnotations(
    session_id: string,
    include_sent: boolean,
  ): Promise<Annotation[]> {
    return invoke<Annotation[]>("list_annotations", {
      session_id,
      include_sent,
    });
  },

  saveAnnotation(ann: Annotation): Promise<void> {
    return invoke<void>("save_annotation", { ann });
  },

  deleteAnnotation(id: string): Promise<void> {
    return invoke<void>("delete_annotation", { id });
  },

  listBookmarks(session_id: string): Promise<Bookmark[]> {
    return invoke<Bookmark[]>("list_bookmarks", { session_id });
  },

  saveBookmark(bookmark: Bookmark): Promise<void> {
    return invoke<void>("save_bookmark", { bookmark });
  },

  deleteBookmark(id: string): Promise<void> {
    return invoke<void>("delete_bookmark", { id });
  },

  setLockedSession(session_id: string | null): Promise<void> {
    return invoke<void>("set_locked_session_cmd", { session_id });
  },

  startWindowDrag(): Promise<void> {
    return invoke<void>("start_window_drag_cmd", undefined);
  },

  dispatchFeedback(
    session_id: string,
    annotation_ids: string[],
    formatted_text: string,
    auto_enter: boolean,
    force_paste: boolean,
    harness?: HarnessKind,
  ): Promise<DispatchResult> {
    return invoke<DispatchResult>("dispatch_feedback_cmd", {
      session_id,
      annotation_ids,
      formatted_text,
      auto_enter,
      force_paste,
      ...(harness !== undefined ? { harness } : {}),
    });
  },

  branchSession(req: BranchRequest): Promise<BranchLaunchResult> {
    return invoke<BranchLaunchResult>("branch_session_cmd", { req });
  },

  returnToBranch(
    harness: HarnessKind,
    session_id: string,
    cwd: string,
    title: string,
    file_path?: string,
  ): Promise<ReturnBranchResult> {
    return invoke<ReturnBranchResult>("return_to_branch_cmd", {
      harness,
      session_id,
      cwd,
      title,
      ...(file_path ? { file_path } : {}),
    });
  },

  listBranchEdges(): Promise<BranchEdge[]> {
    return invoke<BranchEdge[]>("list_branch_edges", undefined);
  },

  updateBranchMeta(
    child_session_id: string,
    label: string,
    notes: string,
  ): Promise<void> {
    return invoke<void>("update_branch_meta_cmd", {
      child_session_id,
      label,
      notes,
    });
  },

  deleteBranchEdge(
    child_session_id: string,
    delete_local_file = false,
    file_path?: string,
    harness?: HarnessKind,
  ): Promise<void> {
    const payload: Record<string, unknown> = { child_session_id };
    if (delete_local_file) {
      payload.delete_local_file = true;
      if (file_path) {
        payload.file_path = file_path;
      }
      if (harness) {
        payload.harness = harness;
      }
    }
    return invoke<void>("delete_branch_edge_cmd", payload);
  },

  listPendingLinks(): Promise<PendingLink[]> {
    return invoke<PendingLink[]>("list_pending_links", undefined);
  },

  confirmPendingLink(
    pending_id: string,
    new_session_id: string,
  ): Promise<BranchEdge> {
    return invoke<BranchEdge>("confirm_pending_link", {
      pending_id,
      new_session_id,
    });
  },

  dismissPendingLink(pending_id: string): Promise<void> {
    return invoke<void>("dismiss_pending_link", { pending_id });
  },

  listGitCommits(cwd: string): Promise<GitCommitInfo[]> {
    return invoke<GitCommitInfo[]>("list_git_commits", { cwd });
  },

  listWorktrees(): Promise<WorktreeView[]> {
    return invoke<WorktreeView[]>("list_worktrees_cmd", undefined);
  },

  removeWorktree(
    repo_root: string,
    wt_path: string,
    force: boolean,
  ): Promise<void> {
    return invoke<void>("remove_worktree_cmd", {
      repo_root,
      wt_path,
      force,
    });
  },

  revealWorktree(wt_path: string, open_in_ghostty: boolean): Promise<void> {
    return invoke<void>("reveal_worktree_cmd", {
      wt_path,
      open_in_ghostty,
    });
  },

  getPreferences(): Promise<UserPreferences> {
    return invoke<UserPreferences>("get_preferences_cmd", undefined);
  },

  savePreferences(prefs: UserPreferences): Promise<void> {
    return invoke<void>("save_preferences_cmd", { prefs });
  },

  getOverlayContext(): Promise<OverlayContext> {
    return invoke<OverlayContext>("get_overlay_context", undefined);
  },

  hideOverlay(): Promise<void> {
    return invoke<void>("hide_overlay_cmd", undefined);
  },

  openAccessibilitySettings(): Promise<void> {
    return invoke<void>("open_accessibility_settings_cmd", undefined);
  },

  copyToClipboard(text: string): Promise<void> {
    return invoke<void>("copy_to_clipboard_cmd", { text });
  },

  getAppVersion(): Promise<string> {
    return invoke<string>("get_app_version_cmd", undefined);
  },

  checkForUpdate(): Promise<UpdateCheckResult> {
    return invoke<UpdateCheckResult>("check_for_update_cmd", undefined);
  },

  downloadUpdate(
    version: string,
    asset_name: string,
    asset_url: string,
    checksums_url: string | null,
  ): Promise<UpdateDownloadResult> {
    return invoke<UpdateDownloadResult>("download_update_cmd", {
      version,
      asset_name,
      asset_url,
      checksums_url,
    });
  },

  applyUpdateAndRestart(): Promise<void> {
    return invoke<void>("apply_update_and_restart_cmd", undefined);
  },

  openReleaseUrl(url: string): Promise<void> {
    return invoke<void>("open_release_url_cmd", { url });
  },

  runUpdateInTerminal(): Promise<void> {
    return invoke<void>("run_update_in_terminal_cmd", undefined);
  },

  onSessionUpdated(
    handler: (event: SessionUpdatedEvent) => void,
  ): Promise<UnlistenFn> {
    return subscribeEvent<SessionUpdatedEvent>("session-updated", handler);
  },

  onPendingLinkCandidate(
    handler: (event: PendingLinkCandidateEvent) => void,
  ): Promise<UnlistenFn> {
    return subscribeEvent<PendingLinkCandidateEvent>(
      "pending-link-candidate",
      handler,
    );
  },

  onOverlaySummoned(
    handler: (event: OverlayContext) => void,
  ): Promise<UnlistenFn> {
    return subscribeEvent<OverlayContext>("overlay-summoned", handler);
  },

  onTrayOpenAbout(handler: () => void): Promise<UnlistenFn> {
    return subscribeEvent<void>("tray-open-about", () => handler());
  },

  onTrayOpenSettings(handler: () => void): Promise<UnlistenFn> {
    return subscribeEvent<void>("tray-open-settings", () => handler());
  },

  onTrayCheckUpdate(handler: () => void): Promise<UnlistenFn> {
    return subscribeEvent<void>("tray-check-update", () => handler());
  },
};
