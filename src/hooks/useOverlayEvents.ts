import {
  useEffect,
  type Dispatch,
  type MutableRefObject,
  type SetStateAction,
} from "react";
import type { HarnessFilter } from "../components/TopBar";
import { tauriApi } from "../lib/tauriApi";
import type {
  BranchEdge,
  OverlayContext,
  PendingLink,
  SessionSummary,
  Turn,
} from "../types/domain";
import { SESSION_PAGE_SIZE } from "./useSessionFeed";

interface UseOverlayEventsOptions {
  selectedSessionRef: MutableRefObject<SessionSummary | null>;
  harnessFilterRef: MutableRefObject<HarnessFilter>;
  sessionSearchRef: MutableRefObject<string>;
  sessionsCountRef: MutableRefObject<number>;
  popoverOpenRef: MutableRefObject<boolean>;
  lockedSessionIdRef: MutableRefObject<string | null>;
  manualCheckUpdateRef: MutableRefObject<() => void>;
  fetchSessionPage: (
    filter: HarnessFilter,
    offset: number,
    limit: number,
    search: string,
  ) => Promise<{ sessions: SessionSummary[]; total: number; has_more: boolean }>;
  loadSessionDetail: (
    session: SessionSummary,
    preserveScroll: boolean,
    options?: { forceScrollToLatest?: boolean },
  ) => Promise<boolean>;
  refreshPendingLinks: () => Promise<void>;
  syncSelectedSession: (freshSessions: SessionSummary[]) => void;
  setSessions: Dispatch<SetStateAction<SessionSummary[]>>;
  setTotalSessions: Dispatch<SetStateAction<number>>;
  setHasMoreSessions: Dispatch<SetStateAction<boolean>>;
  setHarnessFilter: Dispatch<SetStateAction<HarnessFilter>>;
  setSelectedSession: Dispatch<SetStateAction<SessionSummary | null>>;
  setBranchEdges: Dispatch<SetStateAction<BranchEdge[]>>;
  setPendingLinks: Dispatch<SetStateAction<PendingLink[]>>;
  setLatestCandidateSessionId: Dispatch<SetStateAction<string | null>>;
  setOverlayContext: Dispatch<SetStateAction<OverlayContext | null>>;
  branchTargetTurn: Turn | null;
  setBranchTargetTurn: Dispatch<SetStateAction<Turn | null>>;
  worktreesOpen: boolean;
  setWorktreesOpen: Dispatch<SetStateAction<boolean>>;
  settingsOpen: boolean;
  setSettingsOpen: Dispatch<SetStateAction<boolean>>;
  aboutOpen: boolean;
  setAboutOpen: Dispatch<SetStateAction<boolean>>;
  findBarOpen: boolean;
  setFindBarOpen: Dispatch<SetStateAction<boolean>>;
  setFindFocusNonce: Dispatch<SetStateAction<number>>;
  setFindQuery: Dispatch<SetStateAction<string>>;
  mismatchPending: boolean;
  setMismatchPending: Dispatch<SetStateAction<boolean>>;
  commentPopoverOpen: boolean;
  handleToggleLeftSidebar: () => void;
  handleToggleRightSidebar: () => void;
}

export function useOverlayEvents({
  selectedSessionRef,
  harnessFilterRef,
  sessionSearchRef,
  sessionsCountRef,
  popoverOpenRef,
  lockedSessionIdRef,
  manualCheckUpdateRef,
  fetchSessionPage,
  loadSessionDetail,
  refreshPendingLinks,
  syncSelectedSession,
  setSessions,
  setTotalSessions,
  setHasMoreSessions,
  setHarnessFilter,
  setSelectedSession,
  setBranchEdges,
  setPendingLinks,
  setLatestCandidateSessionId,
  setOverlayContext,
  branchTargetTurn,
  setBranchTargetTurn,
  worktreesOpen,
  setWorktreesOpen,
  settingsOpen,
  setSettingsOpen,
  aboutOpen,
  setAboutOpen,
  findBarOpen,
  setFindBarOpen,
  setFindFocusNonce,
  setFindQuery,
  mismatchPending,
  setMismatchPending,
  commentPopoverOpen,
  handleToggleLeftSidebar,
  handleToggleRightSidebar,
}: UseOverlayEventsOptions) {
  // Live Tauri event subscriptions
  useEffect(() => {
    let active = true;
    const unlisteners: Array<() => void> = [];

    const register = async () => {
      const unlistenUpdated = await tauriApi.onSessionUpdated(async (event) => {
        if (!active) {
          return;
        }
        let refreshedSessions: SessionSummary[] | null = null;
        try {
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
          if (active) {
            refreshedSessions = freshPage.sessions;
            setSessions(freshPage.sessions);
            setTotalSessions(freshPage.total);
            setHasMoreSessions(freshPage.has_more);
            setBranchEdges(freshEdges);
            syncSelectedSession(freshPage.sessions);
          }
        } catch {
          // Ignore transient refresh failures.
        }

        const current = selectedSessionRef.current;
        if (
          active &&
          current &&
          (current.id === event.session_id || current.file_path === event.path)
        ) {
          const latest =
            refreshedSessions?.find((s) => s.id === current.id) ?? current;
          await loadSessionDetail(latest, true);
        }
      });
      if (!active) {
        unlistenUpdated();
        return;
      }
      unlisteners.push(unlistenUpdated);

      const unlistenSummoned = await tauriApi.onOverlaySummoned(async (ctx) => {
        if (!active) {
          return;
        }
        setOverlayContext(ctx);
        const selectedIdBefore = selectedSessionRef.current?.id ?? null;

        const directTarget = ctx.summoned_session ?? null;
        const isSessionLocked = Boolean(lockedSessionIdRef.current);
        const shouldAutoSwitch =
          !isSessionLocked &&
          Boolean(directTarget) &&
          !popoverOpenRef.current &&
          (ctx.session_match_exact !== false ||
            !selectedSessionRef.current ||
            selectedSessionRef.current.harness !== directTarget?.harness);
        if (directTarget && shouldAutoSwitch) {
          if (
            harnessFilterRef.current !== "all" &&
            harnessFilterRef.current !== directTarget.harness
          ) {
            setHarnessFilter("all");
          }
          setSelectedSession(directTarget);
        }

        try {
          const limit = Math.max(SESSION_PAGE_SIZE, sessionsCountRef.current);
          const effectiveFilter =
            !isSessionLocked &&
            directTarget &&
            harnessFilterRef.current !== "all" &&
            harnessFilterRef.current !== directTarget.harness
              ? "all"
              : harnessFilterRef.current;
          const [freshPage, freshEdges, freshLinks] = await Promise.all([
            fetchSessionPage(
              effectiveFilter,
              0,
              limit,
              sessionSearchRef.current,
            ),
            tauriApi.listBranchEdges(),
            tauriApi.listPendingLinks(),
          ]);
          if (!active) {
            return;
          }
          let freshSessions = freshPage.sessions;
          if (
            directTarget &&
            !freshSessions.some((s) => s.id === directTarget.id)
          ) {
            freshSessions = [directTarget, ...freshSessions];
          }
          setSessions(freshSessions);
          setTotalSessions(freshPage.total);
          setHasMoreSessions(freshPage.has_more);
          setBranchEdges(freshEdges);
          setPendingLinks(freshLinks);
          const currentSelected = selectedSessionRef.current;
          const syncedSelected = currentSelected
            ? freshSessions.find((s) => s.id === currentSelected.id) ??
              currentSelected
            : currentSelected;
          let nextSelected: SessionSummary | null = syncedSelected;
          if (!popoverOpenRef.current && isSessionLocked) {
            const lockedId = lockedSessionIdRef.current;
            if (lockedId && selectedSessionRef.current?.id !== lockedId) {
              const lockedMatch = freshSessions.find((s) => s.id === lockedId);
              if (lockedMatch) {
                setSelectedSession(lockedMatch);
                nextSelected = lockedMatch;
              } else {
                syncSelectedSession(freshSessions);
              }
            } else {
              syncSelectedSession(freshSessions);
            }
          } else if (!popoverOpenRef.current && !isSessionLocked) {
            if (directTarget && shouldAutoSwitch) {
              const refreshed =
                freshSessions.find((s) => s.id === directTarget.id) ??
                directTarget;
              setSelectedSession(refreshed);
              nextSelected = refreshed;
            } else if (ctx.summoned_session_id) {
              const match = freshSessions.find(
                (s) => s.id === ctx.summoned_session_id,
              );
              if (match) {
                setSelectedSession(match);
                nextSelected = match;
              } else {
                syncSelectedSession(freshSessions);
              }
            } else {
              syncSelectedSession(freshSessions);
            }
          } else {
            syncSelectedSession(freshSessions);
          }

          if (
            !popoverOpenRef.current &&
            nextSelected &&
            nextSelected.id === selectedIdBefore
          ) {
            await loadSessionDetail(nextSelected, true, {
              forceScrollToLatest: true,
            });
          }
        } catch {
          // Ignore transient refresh failures.
        }
      });
      if (!active) {
        unlistenSummoned();
        return;
      }
      unlisteners.push(unlistenSummoned);

      const unlistenCandidate = await tauriApi.onPendingLinkCandidate(async (event) => {
        if (!active) {
          return;
        }
        setLatestCandidateSessionId(event.session_id);
        try {
          const [freshSessions, freshLinks] = await Promise.all([
            tauriApi.listSessions(),
            tauriApi.listPendingLinks(),
          ]);
          if (active) {
            setSessions(freshSessions);
            setPendingLinks(freshLinks);
            syncSelectedSession(freshSessions);
          }
        } catch {
          await refreshPendingLinks();
        }
      });
      if (!active) {
        unlistenCandidate();
        return;
      }
      unlisteners.push(unlistenCandidate);

      const unlistenAbout = await tauriApi.onTrayOpenAbout(() => {
        if (!active) {
          return;
        }
        setSettingsOpen(false);
        setWorktreesOpen(false);
        setAboutOpen(true);
      });
      if (!active) {
        unlistenAbout();
        return;
      }
      unlisteners.push(unlistenAbout);

      const unlistenSettings = await tauriApi.onTrayOpenSettings(() => {
        if (!active) {
          return;
        }
        setAboutOpen(false);
        setWorktreesOpen(false);
        setSettingsOpen(true);
      });
      if (!active) {
        unlistenSettings();
        return;
      }
      unlisteners.push(unlistenSettings);

      const unlistenCheckUpdate = await tauriApi.onTrayCheckUpdate(() => {
        if (!active) {
          return;
        }
        manualCheckUpdateRef.current();
      });
      if (!active) {
        unlistenCheckUpdate();
        return;
      }
      unlisteners.push(unlistenCheckUpdate);
    };

    void register();

    return () => {
      active = false;
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, [
    fetchSessionPage,
    harnessFilterRef,
    loadSessionDetail,
    lockedSessionIdRef,
    manualCheckUpdateRef,
    popoverOpenRef,
    refreshPendingLinks,
    selectedSessionRef,
    sessionSearchRef,
    sessionsCountRef,
    setAboutOpen,
    setBranchEdges,
    setHarnessFilter,
    setHasMoreSessions,
    setLatestCandidateSessionId,
    setOverlayContext,
    setPendingLinks,
    setSelectedSession,
    setSessions,
    setSettingsOpen,
    setTotalSessions,
    setWorktreesOpen,
    syncSelectedSession,
  ]);

  // Global Esc, Cmd/Ctrl+F search, and sidebar toggle shortcuts (Cmd+[ / Cmd+])
  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) {
        return;
      }
      if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey) {
        if (
          event.key.toLowerCase() === "f" &&
          branchTargetTurn === null &&
          !worktreesOpen &&
          !settingsOpen &&
          !aboutOpen
        ) {
          event.preventDefault();
          setFindBarOpen(true);
          setFindFocusNonce((n) => n + 1);
          return;
        }
        const activeTag = (document.activeElement as HTMLElement | null)?.tagName;
        const isEditable =
          activeTag === "INPUT" ||
          activeTag === "TEXTAREA" ||
          activeTag === "SELECT" ||
          Boolean((document.activeElement as HTMLElement | null)?.isContentEditable);
        if (!isEditable && event.key === "[") {
          event.preventDefault();
          handleToggleLeftSidebar();
          return;
        }
        if (!isEditable && event.key === "]") {
          event.preventDefault();
          handleToggleRightSidebar();
          return;
        }
      }
      if (event.key !== "Escape" || event.defaultPrevented) {
        return;
      }
      if (findBarOpen) {
        event.preventDefault();
        setFindBarOpen(false);
        setFindQuery("");
        return;
      }
      if (branchTargetTurn !== null) {
        event.preventDefault();
        setBranchTargetTurn(null);
        return;
      }
      if (worktreesOpen) {
        event.preventDefault();
        setWorktreesOpen(false);
        return;
      }
      if (settingsOpen) {
        event.preventDefault();
        setSettingsOpen(false);
        return;
      }
      if (aboutOpen) {
        event.preventDefault();
        setAboutOpen(false);
        return;
      }
      if (mismatchPending) {
        event.preventDefault();
        setMismatchPending(false);
        return;
      }
      if (commentPopoverOpen) {
        return;
      }
      event.preventDefault();
      void tauriApi.hideOverlay();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [
    aboutOpen,
    branchTargetTurn,
    commentPopoverOpen,
    findBarOpen,
    handleToggleLeftSidebar,
    handleToggleRightSidebar,
    mismatchPending,
    setAboutOpen,
    setBranchTargetTurn,
    setFindBarOpen,
    setFindFocusNonce,
    setFindQuery,
    setMismatchPending,
    setSettingsOpen,
    setWorktreesOpen,
    settingsOpen,
    worktreesOpen,
  ]);
}
