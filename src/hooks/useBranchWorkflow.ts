import {
  useCallback,
  useState,
  type Dispatch,
  type MutableRefObject,
  type SetStateAction,
} from "react";
import type { DeleteBranchOptions } from "../components/BranchTree";
import type { HarnessFilter } from "../components/TopBar";
import type { I18nKey } from "../i18n";
import { tauriApi } from "../lib/tauriApi";
import type {
  BranchEdge,
  BranchLaunchResult,
  PendingLink,
  SessionSummary,
  Turn,
  UserPreferences,
} from "../types/domain";
import { SESSION_PAGE_SIZE } from "./useSessionFeed";

interface UseBranchWorkflowOptions {
  sessions: SessionSummary[];
  setSessions: Dispatch<SetStateAction<SessionSummary[]>>;
  setTotalSessions: Dispatch<SetStateAction<number>>;
  setHasMoreSessions: Dispatch<SetStateAction<boolean>>;
  selectedSession: SessionSummary | null;
  setSelectedSession: Dispatch<SetStateAction<SessionSummary | null>>;
  selectedSessionRef: MutableRefObject<SessionSummary | null>;
  harnessFilterRef: MutableRefObject<HarnessFilter>;
  sessionSearchRef: MutableRefObject<string>;
  sessionsCountRef: MutableRefObject<number>;
  lockedSessionIdRef: MutableRefObject<string | null>;
  setLockedSessionId: Dispatch<SetStateAction<string | null>>;
  setPreferences: Dispatch<SetStateAction<UserPreferences>>;
  setAccessibilityMissing: Dispatch<SetStateAction<boolean>>;
  fetchSessionPage: (
    filter: HarnessFilter,
    offset: number,
    limit: number,
    search: string,
  ) => Promise<{ sessions: SessionSummary[]; total: number; has_more: boolean }>;
  syncSelectedSession: (freshSessions: SessionSummary[]) => void;
  showToast: (text: string, tone?: "info" | "error") => void;
  t: (key: I18nKey, vars?: Record<string, string | number>) => string;
  onOpenBranchModal?: (turn: Turn, session: SessionSummary) => void;
}

export function useBranchWorkflow({
  sessions,
  setSessions,
  setTotalSessions,
  setHasMoreSessions,
  selectedSession,
  setSelectedSession,
  selectedSessionRef,
  harnessFilterRef,
  sessionSearchRef,
  sessionsCountRef,
  lockedSessionIdRef,
  setLockedSessionId,
  setPreferences,
  setAccessibilityMissing,
  fetchSessionPage,
  syncSelectedSession,
  showToast,
  t,
  onOpenBranchModal,
}: UseBranchWorkflowOptions) {
  const [branchEdges, setBranchEdges] = useState<BranchEdge[]>([]);
  const [pendingLinks, setPendingLinks] = useState<PendingLink[]>([]);
  const [latestCandidateSessionId, setLatestCandidateSessionId] = useState<
    string | null
  >(null);
  const [branchTargetTurn, setBranchTargetTurn] = useState<Turn | null>(null);
  const [returningSessionId, setReturningSessionId] = useState<string | null>(
    null,
  );
  const [deletingBranchId, setDeletingBranchId] = useState<string | null>(null);

  const refreshPendingLinks = useCallback(async () => {
    try {
      const links = await tauriApi.listPendingLinks();
      setPendingLinks(links);
    } catch {
      // Non-fatal background refresh failure.
    }
  }, []);

  const handleReturnToBranch = useCallback(
    async (session: SessionSummary) => {
      setReturningSessionId(session.id);
      try {
        const result = await tauriApi.returnToBranch(
          session.harness,
          session.id,
          session.worktree_path ?? session.cwd,
          session.title,
          session.file_path,
        );
        if (result.already_running) {
          showToast(
            result.message ||
              t("toast.alreadyRunning", { app: result.activated_app }),
          );
        } else if (result.message) {
          const isClipboardFailure =
            (session.harness === "antigravity" || session.harness === "cursor") &&
            !result.copied_identifier;
          showToast(result.message, isClipboardFailure ? "error" : "info");
        }
      } catch (err) {
        showToast(t("toast.error", { error: String(err) }), "error");
      } finally {
        setReturningSessionId(null);
      }
    },
    [showToast, t],
  );

  const handleOpenBranch = useCallback(
    (turn: Turn) => {
      if (!selectedSession) {
        return;
      }
      setBranchTargetTurn(turn);
      onOpenBranchModal?.(turn, selectedSession);
    },
    [selectedSession, onOpenBranchModal],
  );

  const handleBranchLaunched = useCallback(
    async (result: BranchLaunchResult) => {
      setBranchTargetTurn(null);
      try {
        const [freshSessions, freshEdges, freshLinks] = await Promise.all([
          tauriApi.listSessions(),
          tauriApi.listBranchEdges(),
          tauriApi.listPendingLinks(),
        ]);
        setSessions(freshSessions);
        setBranchEdges(freshEdges);
        setPendingLinks(freshLinks);
        if (result.new_session_id) {
          const next = freshSessions.find((s) => s.id === result.new_session_id);
          if (next) {
            setSelectedSession(next);
          } else {
            syncSelectedSession(freshSessions);
          }
        } else {
          syncSelectedSession(freshSessions);
        }
      } catch {
        // Ignore refresh failures; toast still surfaces launch status.
      }
      if (result.accessibility_missing) {
        setAccessibilityMissing(true);
      }
      if (result.opening_prompt_copied) {
        showToast(t("toast.openingPromptCopied"));
      } else {
        showToast(result.message || t("toast.branchLaunched"));
      }
    },
    [
      setAccessibilityMissing,
      setSelectedSession,
      setSessions,
      showToast,
      syncSelectedSession,
      t,
    ],
  );

  const handleWorktreeRemoved = useCallback(async () => {
    try {
      const [freshSessions, freshEdges] = await Promise.all([
        tauriApi.listSessions(),
        tauriApi.listBranchEdges(),
      ]);
      setSessions(freshSessions);
      setBranchEdges(freshEdges);
      syncSelectedSession(freshSessions);
    } catch {
      // Non-fatal background refresh failure.
    }
  }, [setSessions, syncSelectedSession]);

  const handlePendingLinkConfirmed = useCallback(
    async (edge: BranchEdge, pending: PendingLink) => {
      setLatestCandidateSessionId((prev) =>
        prev === edge.child_session_id ? null : prev,
      );
      try {
        const [freshSessions, freshEdges, freshLinks] = await Promise.all([
          tauriApi.listSessions(),
          tauriApi.listBranchEdges(),
          tauriApi.listPendingLinks(),
        ]);
        setSessions(freshSessions);
        setBranchEdges(freshEdges);
        setPendingLinks(freshLinks);
        syncSelectedSession(freshSessions);
      } catch {
        await refreshPendingLinks();
      }
      const appName = edge.harness === "cursor" ? "Cursor" : "Antigravity";
      showToast(t("toast.branchLinked", { app: appName, label: pending.label }));
    },
    [refreshPendingLinks, setSessions, showToast, syncSelectedSession, t],
  );

  const handleDeleteBranch = useCallback(
    async (
      childSessionId: string,
      label: string,
      options?: DeleteBranchOptions,
    ) => {
      setDeletingBranchId(childSessionId);
      try {
        const deletedEdge = branchEdges.find(
          (edge) => edge.child_session_id === childSessionId,
        );
        const fallbackParentId =
          deletedEdge?.parent_session_id ??
          (selectedSessionRef.current?.id === childSessionId
            ? selectedSessionRef.current.branch_parent_id
            : null);
        const cachedParent = fallbackParentId
          ? sessions.find(
              (s) => s.id === fallbackParentId && s.id !== childSessionId,
            ) ?? null
          : null;

        await tauriApi.deleteBranchEdge(
          childSessionId,
          Boolean(options?.deleteLocalFile),
          options?.filePath,
          options?.harness,
        );
        if (lockedSessionIdRef.current === childSessionId) {
          setLockedSessionId(null);
          lockedSessionIdRef.current = null;
          setPreferences((prev) => ({ ...prev, locked_session_id: null }));
          void tauriApi.setLockedSession(null).catch(() => {});
        }
        const limit = Math.max(SESSION_PAGE_SIZE, sessionsCountRef.current);
        const [freshPage, freshEdges] = await Promise.all([
          fetchSessionPage(
            harnessFilterRef.current,
            0,
            limit,
            sessionSearchRef.current,
          ),
          tauriApi.listBranchEdges(),
        ]);
        const filteredFresh = freshPage.sessions.filter(
          (s) => s.id !== childSessionId,
        );
        setSessions(filteredFresh);
        setTotalSessions(freshPage.total);
        setHasMoreSessions(freshPage.has_more);
        setBranchEdges(freshEdges);
        setSelectedSession((prev) => {
          if (!prev) {
            return filteredFresh[0] ?? null;
          }
          if (prev.id === childSessionId) {
            if (fallbackParentId) {
              const parentInPage = filteredFresh.find(
                (s) => s.id === fallbackParentId,
              );
              if (parentInPage) {
                return parentInPage;
              }
              if (cachedParent) {
                return cachedParent;
              }
            }
            return filteredFresh[0] ?? null;
          }
          const refreshed = filteredFresh.find((s) => s.id === prev.id);
          return refreshed ?? prev;
        });
        showToast(t("toast.branchDeleted", { label }));
      } catch (err) {
        showToast(t("toast.error", { error: String(err) }), "error");
      } finally {
        setDeletingBranchId(null);
      }
    },
    [
      branchEdges,
      fetchSessionPage,
      harnessFilterRef,
      lockedSessionIdRef,
      selectedSessionRef,
      sessionSearchRef,
      sessions,
      sessionsCountRef,
      setHasMoreSessions,
      setLockedSessionId,
      setPreferences,
      setSelectedSession,
      setSessions,
      setTotalSessions,
      showToast,
      t,
    ],
  );

  const handlePendingLinkDismissed = useCallback(async () => {
    await refreshPendingLinks();
  }, [refreshPendingLinks]);

  return {
    branchEdges,
    setBranchEdges,
    pendingLinks,
    setPendingLinks,
    latestCandidateSessionId,
    setLatestCandidateSessionId,
    branchTargetTurn,
    setBranchTargetTurn,
    returningSessionId,
    deletingBranchId,
    refreshPendingLinks,
    handleReturnToBranch,
    handleOpenBranch,
    handleBranchLaunched,
    handleWorktreeRemoved,
    handlePendingLinkConfirmed,
    handleDeleteBranch,
    handlePendingLinkDismissed,
  };
}
