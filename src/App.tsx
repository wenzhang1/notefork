import {
  Component,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ErrorInfo,
  type ReactNode,
} from "react";
import { useI18n, normalizeLang } from "./i18n";
import { AboutModal } from "./components/AboutModal";
import { BranchModal } from "./components/BranchModal";
import { BranchTree, type DeleteBranchOptions } from "./components/BranchTree";
import { DraftCommentsSidebar } from "./components/DraftCommentsSidebar";
import { FileViewer } from "./components/FileViewer";
import { FindBar } from "./components/FindBar";
import { MarkdownReader } from "./components/MarkdownReader";
import { PendingLinkBanner } from "./components/PendingLinkBanner";
import { SettingsModal } from "./components/SettingsModal";
import { TopBar } from "./components/TopBar";
import { TurnOutline } from "./components/TurnOutline";
import { WorktreeManager } from "./components/WorktreeManager";
import { useAppearance } from "./hooks/useAppearance";
import { useAppUpdater } from "./hooks/useAppUpdater";
import { useBranchWorkflow } from "./hooks/useBranchWorkflow";
import { useFileTabs } from "./hooks/useFileTabs";
import { useOverlayEvents } from "./hooks/useOverlayEvents";
import { SESSION_PAGE_SIZE, useSessionFeed } from "./hooks/useSessionFeed";
import { useSessionFeedback } from "./hooks/useSessionFeedback";
import type { TextAnchor } from "./lib/anchorEngine";
import {
  DEFAULT_FEEDBACK_TEMPLATE_EN,
  DEFAULT_FEEDBACK_TEMPLATE_ZH,
} from "./lib/feedbackFormatter";
import { tauriApi } from "./lib/tauriApi";
import type {
  Annotation,
  BranchLaunchResult,
  OpenLocalFileOptions,
  OverlayContext,
  PendingLink,
  SessionDetail,
  SessionSummary,
  Turn,
  TurnOutlineItem,
  UserPreferences,
} from "./types/domain";

const DEFAULT_PREFERENCES: UserPreferences = {
  language: "en",
  hotkey: "Option+Space",
  auto_enter: false,
  feedback_template_en: DEFAULT_FEEDBACK_TEMPLATE_EN,
  feedback_template_zh: DEFAULT_FEEDBACK_TEMPLATE_ZH,
  hide_dock_icon: true,
  default_terminal: "ghostty",
  auto_expand_on_scroll: false,
  hide_on_blur: true,
  window_draggable: true,
  locked_session_id: null,
};

interface ToastMessage {
  id: number;
  text: string;
  tone: "info" | "error";
}

export interface AppProps {
  onOpenBranchModal?: (turn: Turn, session: SessionSummary) => void;
  onOpenWorktrees?: () => void;
  onOpenSettings?: () => void;
  renderPendingLinksBanner?: (props: {
    pendingLinks: PendingLink[];
    onRefresh: () => Promise<void>;
  }) => ReactNode;
  renderBranchModal?: (props: {
    targetTurn: Turn;
    session: SessionSummary;
    sessionDetail: SessionDetail | null;
    draftAnnotations: Annotation[];
    onClose: () => void;
    onLaunched: (result: BranchLaunchResult) => Promise<void>;
  }) => ReactNode;
  renderWorktreesModal?: (props: { onClose: () => void }) => ReactNode;
  renderSettingsModal?: (props: {
    preferences: UserPreferences;
    onSaved: (next: UserPreferences) => void;
    onClose: () => void;
  }) => ReactNode;
}

function pickInitialSession(
  sessions: SessionSummary[],
  overlayContext: OverlayContext | null,
): SessionSummary | null {
  if (overlayContext?.summoned_session) {
    return overlayContext.summoned_session;
  }
  if (sessions.length === 0) {
    return null;
  }
  if (overlayContext?.summoned_session_id) {
    const matched = sessions.find(
      (s) => s.id === overlayContext.summoned_session_id,
    );
    if (matched) {
      return matched;
    }
  }
  return sessions[0];
}

class AppErrorBoundary extends Component<
  { children: ReactNode },
  { hasError: boolean; message: string }
> {
  state = { hasError: false, message: "" };

  static getDerivedStateFromError(error: Error) {
    return { hasError: true, message: error.message || String(error) };
  }

  componentDidCatch(_error: Error, _info: ErrorInfo) {
    // Prevent unhandled React tree crash from leaving a blank white window.
  }

  render() {
    if (this.state.hasError) {
      return (
        <div className="nf-shell flex h-full w-full flex-col items-center justify-center gap-3 rounded-xl border nf-border p-8 text-center">
          <div className="text-sm font-semibold text-neutral-900 dark:text-neutral-100">
            Something went wrong while rendering NoteFork
          </div>
          {this.state.message && (
            <pre className="max-w-lg overflow-auto rounded-lg border nf-border bg-black/[0.04] px-3 py-2 text-left font-mono text-[11px] text-red-700 dark:bg-white/[0.06] dark:text-red-300">
              {this.state.message}
            </pre>
          )}
          <button
            type="button"
            onClick={() => this.setState({ hasError: false, message: "" })}
            className="rounded-lg bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700"
          >
            Recover View
          </button>
        </div>
      );
    }
    return this.props.children;
  }
}

export function App(props: AppProps) {
  return (
    <AppErrorBoundary>
      <AppWorkbench {...props} />
    </AppErrorBoundary>
  );
}

function AppWorkbench({
  onOpenBranchModal,
  onOpenWorktrees,
  onOpenSettings,
  renderPendingLinksBanner,
  renderBranchModal,
  renderWorktreesModal,
  renderSettingsModal,
}: AppProps = {}) {
  const { lang, setLang, t } = useI18n();

  const [preferences, setPreferences] = useState<UserPreferences>(DEFAULT_PREFERENCES);
  const [overlayContext, setOverlayContext] = useState<OverlayContext | null>(null);
  const [activeTurnId, setActiveTurnId] = useState<string | null>(null);
  const [lockedSessionId, setLockedSessionId] = useState<string | null>(null);
  const [scrollRequestNonce, setScrollRequestNonce] = useState(0);
  const [commentPopoverOpen, setCommentPopoverOpen] = useState(false);
  const [toast, setToast] = useState<ToastMessage | null>(null);

  const [worktreesOpen, setWorktreesOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [aboutOpen, setAboutOpen] = useState(false);

  // In-page FindBar (Cmd/Ctrl + F)
  const [findBarOpen, setFindBarOpen] = useState(false);
  const [findFocusNonce, setFindFocusNonce] = useState(0);
  const [findQuery, setFindQuery] = useState("");
  const centerColumnRef = useRef<HTMLDivElement | null>(null);
  const handleCloseFindBar = useCallback(() => {
    setFindBarOpen(false);
    setFindQuery("");
  }, []);

  const scrollContainerRef = useRef<HTMLDivElement | null>(null);
  const toastTimerRef = useRef<number | null>(null);
  const popoverOpenRef = useRef(false);
  const lockedSessionIdRef = useRef<string | null>(null);
  const tRef = useRef(t);

  popoverOpenRef.current = commentPopoverOpen;
  lockedSessionIdRef.current = lockedSessionId;
  tRef.current = t;

  const showToast = useCallback((text: string, tone: "info" | "error" = "info") => {
    setToast({ id: Date.now(), text, tone });
    if (toastTimerRef.current !== null) {
      window.clearTimeout(toastTimerRef.current);
    }
    toastTimerRef.current = window.setTimeout(() => {
      setToast(null);
    }, 4500);
  }, []);

  useEffect(() => {
    return () => {
      if (toastTimerRef.current !== null) {
        window.clearTimeout(toastTimerRef.current);
      }
    };
  }, []);

  const {
    leftSidebarCollapsed,
    rightSidebarCollapsed,
    handleToggleLeftSidebar,
    handleToggleRightSidebar,
    appearance,
    resolvedAppTheme,
    codeTheme,
    handleAppearanceChange,
    handleCodeThemeChange,
    closePopoverOnOutsideClick,
    handleClosePopoverOnOutsideClickChange,
  } = useAppearance();

  const {
    appVersion,
    setAppVersion,
    updateStatus,
    updateInfo,
    updateError,
    manualCheckUpdateRef,
    handleManualCheckForUpdate,
    handleDownloadUpdate,
    handleApplyUpdate,
    handleCopyUpdateCommand,
    handleRunUpdateInTerminal,
    handleOpenReleaseUrl,
    handleOpenGitHubRepo,
  } = useAppUpdater({ showToast, t });

  const {
    sessions,
    setSessions,
    totalSessions,
    setTotalSessions,
    hasMoreSessions,
    setHasMoreSessions,
    isLoadingMoreSessions,
    setSessionSearch,
    harnessFilter,
    setHarnessFilter,
    selectedSession,
    setSelectedSession,
    selectedSessionRef,
    harnessFilterRef,
    sessionSearchRef,
    sessionsCountRef,
    setSessionDetail,
    totalTurns,
    hasEarlierTurns,
    hasLaterTurns,
    isLoadingTurnWindow,
    loadedStepsByTurn,
    isLoadingDetail,
    setIsLoadingDetail,
    isRefreshingSession,
    filteredSessions,
    turns,
    outlineItems,
    branchSessionDetail,
    turnIndexById,
    fetchSessionPage,
    syncSelectedSession,
    loadSessionDetail,
    handleRefreshSession,
    handleLoadEarlierTurns,
    handleLoadNewerTurns,
    handleLoadTurnSteps,
    handleLoadMoreSessions,
    handleSelectSession,
    focusTurnInWindow,
  } = useSessionFeed({
    scrollContainerRef,
    showToast,
    tRef,
    setActiveTurnId,
    setScrollRequestNonce,
  });

  const {
    openFiles,
    activeCenterTab,
    setActiveCenterTab,
    activeFileTab,
    activeFilePath,
    fileContentsByPath,
    loadingFilePath,
    fileErrorByPath,
    resetFileTabs,
    handleOpenExternalUrl,
    handleOpenLocalFile,
    handleCloseFileTab,
    handleRevealFileInFinder,
  } = useFileTabs({
    selectedSessionRef,
    showToast,
    t,
    tRef,
    setScrollRequestNonce,
  });

  const {
    annotations,
    setAnnotations,
    bookmarks,
    setBookmarks,
    commentScope,
    setCommentScope,
    uncheckedDraftIds,
    activeAnnotationId,
    setActiveAnnotationId,
    activeBookmarkId,
    setActiveBookmarkId,
    clearNoteNonce,
    autoEnter,
    setAutoEnter,
    mismatchPending,
    setMismatchPending,
    accessibilityMissing,
    setAccessibilityMissing,
    isSending,
    draftAnnotations,
    sentCount,
    scopedDraftAnnotations,
    scopedSentAnnotations,
    activeFileAnnotations,
    activeFileBookmarks,
    fileDraftNumberById,
    draftCountByFilePath,
    commentCountsByTurn,
    loadSessionAnnotations,
    loadSessionBookmarks,
    resetFeedbackForSession,
    handleToggleDraftSelected,
    handleToggleAllDraftsSelected,
    handleSelectAnnotation,
    handleLocateAnnotation,
    handleSelectBookmark,
    handleLocateBookmark,
    handleCreateBookmark,
    handleUpdateBookmark,
    handleDeleteBookmark,
    handleCreateAnnotation,
    handleUpdateAnnotation,
    handleDeleteAnnotation,
    handleRequeueAnnotation,
    handleCopyOnly,
    handleCopySessionId,
    dispatchDrafts,
    handleOpenAccessibilitySettings,
  } = useSessionFeedback({
    lang,
    preferences,
    overlayContext,
    selectedSession,
    selectedSessionRef,
    activeTurnId,
    setActiveTurnId,
    activeFilePath,
    turnIndexById,
    focusTurnInWindow,
    handleOpenLocalFile,
    setActiveCenterTab,
    setScrollRequestNonce,
    showToast,
    t,
  });

  const {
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
  } = useBranchWorkflow({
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
  });

  // Initial bootstrap load (lazily fetches first 10 sessions)
  useEffect(() => {
    let cancelled = false;
    (async () => {
      const [pageRes, edgesRes, linksRes, prefsRes, ctxRes] =
        await Promise.allSettled([
          fetchSessionPage("all", 0, SESSION_PAGE_SIZE, ""),
          tauriApi.listBranchEdges(),
          tauriApi.listPendingLinks(),
          tauriApi.getPreferences(),
          tauriApi.getOverlayContext(),
        ]);

      if (cancelled) {
        return;
      }

      const loadedPage =
        pageRes.status === "fulfilled" && pageRes.value
          ? pageRes.value
          : { sessions: [], total: 0, has_more: false };
      const loadedSessions = loadedPage.sessions;
      const loadedEdges =
        edgesRes.status === "fulfilled" && Array.isArray(edgesRes.value)
          ? edgesRes.value
          : [];
      const loadedLinks =
        linksRes.status === "fulfilled" && Array.isArray(linksRes.value)
          ? linksRes.value
          : [];
      const loadedPrefs =
        prefsRes.status === "fulfilled" && prefsRes.value
          ? prefsRes.value
          : DEFAULT_PREFERENCES;
      const loadedCtx =
        ctxRes.status === "fulfilled" && ctxRes.value ? ctxRes.value : null;

      setSessions(loadedSessions);
      setTotalSessions(loadedPage.total);
      setHasMoreSessions(loadedPage.has_more);
      setBranchEdges(loadedEdges);
      setPendingLinks(loadedLinks);
      setPreferences(loadedPrefs);
      setLang(normalizeLang(loadedPrefs.language));
      setAutoEnter(Boolean(loadedPrefs.auto_enter));
      const initialLock = loadedPrefs.locked_session_id ?? null;
      setLockedSessionId(initialLock);
      lockedSessionIdRef.current = initialLock;
      setOverlayContext(loadedCtx);

      let lockedSession: SessionSummary | null = null;
      if (initialLock) {
        lockedSession =
          loadedSessions.find((s) => s.id === initialLock) ?? null;
        if (!lockedSession) {
          try {
            const searchPage = await fetchSessionPage("all", 0, 5, initialLock);
            lockedSession =
              searchPage.sessions.find((s) => s.id === initialLock) ?? null;
            if (lockedSession && !cancelled) {
              setSessions([lockedSession, ...loadedSessions]);
            }
          } catch {
            // Fall back to regular initial selection below.
          }
        }
      }

      const initial =
        lockedSession ?? pickInitialSession(loadedSessions, loadedCtx);
      if (initial && !cancelled) {
        setSelectedSession(initial);
      }

      try {
        const ver = await tauriApi.getAppVersion();
        if (!cancelled && typeof ver === "string" && ver.trim().length > 0) {
          setAppVersion(ver.trim());
        }
      } catch {
        // Ignore in test/browser mocks without get_app_version_cmd.
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [
    fetchSessionPage,
    setAppVersion,
    setAutoEnter,
    setBranchEdges,
    setHasMoreSessions,
    setLang,
    setPendingLinks,
    setSelectedSession,
    setSessions,
    setTotalSessions,
  ]);

  // Load detail + annotations whenever selectedSession id changes
  const selectedSessionId = selectedSession?.id ?? null;
  const selectedSessionRefForLoad = selectedSession;
  useEffect(() => {
    if (!selectedSessionRefForLoad) {
      setSessionDetail(null);
      setAnnotations([]);
      setBookmarks([]);
      setIsLoadingDetail(false);
      return;
    }
    resetFeedbackForSession();
    resetFileTabs();
    void loadSessionDetail(selectedSessionRefForLoad, false);
    void loadSessionAnnotations(selectedSessionRefForLoad.id);
    void loadSessionBookmarks(selectedSessionRefForLoad.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    selectedSessionId,
    loadSessionDetail,
    loadSessionAnnotations,
    loadSessionBookmarks,
    resetFeedbackForSession,
    resetFileTabs,
  ]);

  useOverlayEvents({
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
  });

  const activeTurnIndex = useMemo(() => {
    if (!activeTurnId) {
      return null;
    }
    return turnIndexById[activeTurnId] ?? null;
  }, [activeTurnId, turnIndexById]);

  const handleToggleLang = useCallback(async () => {
    const nextLang = lang === "en" ? "zh" : "en";
    setLang(nextLang);
    const nextPrefs: UserPreferences = {
      ...preferences,
      language: nextLang,
    };
    setPreferences(nextPrefs);
    try {
      await tauriApi.savePreferences(nextPrefs);
    } catch (err) {
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [lang, preferences, setLang, showToast, t]);

  const handleSelectTurn = useCallback(
    (turn: TurnOutlineItem) => {
      setActiveBookmarkId(null);
      setActiveAnnotationId(null);
      setActiveCenterTab("conversation");
      setActiveTurnId(turn.id);
      setScrollRequestNonce((n) => n + 1);
      void focusTurnInWindow(turn.id, turn.index);
    },
    [focusTurnInWindow, setActiveAnnotationId, setActiveBookmarkId, setActiveCenterTab],
  );

  const handleActiveTurnChange = useCallback((turnId: string) => {
    setActiveTurnId(turnId);
  }, []);

  const handleJumpToLatest = useCallback(() => {
    const current = selectedSessionRef.current;
    if (!current) {
      return;
    }
    setActiveBookmarkId(null);
    setActiveAnnotationId(null);
    void loadSessionDetail(current, false);
  }, [loadSessionDetail, selectedSessionRef, setActiveAnnotationId, setActiveBookmarkId]);

  const handleToggleLockById = useCallback(
    async (sessionId: string, title: string) => {
      const nextId = lockedSessionIdRef.current === sessionId ? null : sessionId;
      setLockedSessionId(nextId);
      lockedSessionIdRef.current = nextId;
      setPreferences((prev) => ({ ...prev, locked_session_id: nextId }));
      try {
        await tauriApi.setLockedSession(nextId);
      } catch {
        // Non-fatal persistence error; keep local lock active.
      }
      if (nextId) {
        showToast(t("toast.sessionLocked", { title: title || sessionId }));
      } else {
        showToast(t("toast.sessionUnlocked"));
      }
    },
    [showToast, t],
  );

  const handleToggleLockSession = useCallback(
    (session: SessionSummary) => {
      void handleToggleLockById(session.id, session.title || session.id);
    },
    [handleToggleLockById],
  );

  const handleToggleLockBranch = useCallback(
    (sessionId: string, label: string) => {
      void handleToggleLockById(sessionId, label);
    },
    [handleToggleLockById],
  );

  const handleStartWindowDrag = useCallback(() => {
    void tauriApi.startWindowDrag().catch(() => {
      // Ignore in browser/test environments without a native Tauri window.
    });
  }, []);

  const handleOpenWorktrees = useCallback(() => {
    setWorktreesOpen(true);
    onOpenWorktrees?.();
  }, [onOpenWorktrees]);

  const handleOpenSettings = useCallback(() => {
    setSettingsOpen(true);
    onOpenSettings?.();
  }, [onOpenSettings]);

  const handleSettingsSaved = useCallback(
    (next: UserPreferences) => {
      setPreferences(next);
      setLang(normalizeLang(next.language));
      setAutoEnter(Boolean(next.auto_enter));
      setSettingsOpen(false);
      showToast(t("toast.settingsSaved"));
    },
    [setAutoEnter, setLang, showToast, t],
  );

  const handleToggleLangStable = useCallback(() => {
    void handleToggleLang();
  }, [handleToggleLang]);

  const handleHideOverlayStable = useCallback(() => {
    void tauriApi.hideOverlay();
  }, []);

  const handleReturnToBranchStable = useCallback(
    (session: SessionSummary) => {
      void handleReturnToBranch(session);
    },
    [handleReturnToBranch],
  );

  const handleDeleteBranchStable = useCallback(
    (
      childSessionId: string,
      label: string,
      options?: DeleteBranchOptions,
    ) => {
      void handleDeleteBranch(childSessionId, label, options);
    },
    [handleDeleteBranch],
  );

  const handleCopySessionIdStable = useCallback(
    (sessionId: string) => {
      void handleCopySessionId(sessionId);
    },
    [handleCopySessionId],
  );

  const handleCreateAnnotationStable = useCallback(
    (anchor: TextAnchor, body: string) => {
      void handleCreateAnnotation(anchor, body);
    },
    [handleCreateAnnotation],
  );

  const handleUpdateAnnotationStable = useCallback(
    (ann: Annotation, body: string) => {
      void handleUpdateAnnotation(ann, body);
    },
    [handleUpdateAnnotation],
  );

  const handleDeleteAnnotationStable = useCallback(
    (id: string) => {
      void handleDeleteAnnotation(id);
    },
    [handleDeleteAnnotation],
  );

  const handleRequeueAnnotationStable = useCallback(
    (ann: Annotation) => {
      void handleRequeueAnnotation(ann);
    },
    [handleRequeueAnnotation],
  );

  const handleSendStable = useCallback(
    (note: string) => {
      void dispatchDrafts(false, note);
    },
    [dispatchDrafts],
  );

  const handleCopyOnlyStable = useCallback(
    (note: string) => {
      void handleCopyOnly(note);
    },
    [handleCopyOnly],
  );

  const handlePasteAnywayStable = useCallback(
    (note: string) => {
      void dispatchDrafts(true, note);
    },
    [dispatchDrafts],
  );

  const handleCancelMismatchStable = useCallback(() => {
    setMismatchPending(false);
  }, [setMismatchPending]);

  const handleOpenAccessibilityStable = useCallback(() => {
    void handleOpenAccessibilitySettings();
  }, [handleOpenAccessibilitySettings]);

  const handleOpenExternalUrlStable = useCallback(
    (url: string) => {
      void handleOpenExternalUrl(url);
    },
    [handleOpenExternalUrl],
  );

  const handleOpenLocalFileStable = useCallback(
    (
      path: string,
      lineStart?: number,
      lineEnd?: number,
      options?: OpenLocalFileOptions,
    ) => {
      void handleOpenLocalFile(path, lineStart, lineEnd, false, options);
    },
    [handleOpenLocalFile],
  );

  const handleDismissAccessibilityStable = useCallback(() => {
    setAccessibilityMissing(false);
  }, [setAccessibilityMissing]);

  return (
    <div
      data-testid="nf-app-shell"
      data-theme={resolvedAppTheme}
      data-code-theme={codeTheme}
      className="nf-shell flex h-full w-full flex-col overflow-hidden rounded-xl border nf-border shadow-2xl"
    >
      <TopBar
        harnessFilter={harnessFilter}
        onHarnessFilterChange={setHarnessFilter}
        sessions={filteredSessions}
        totalSessions={totalSessions}
        hasMoreSessions={hasMoreSessions}
        isLoadingMoreSessions={isLoadingMoreSessions}
        onLoadMoreSessions={handleLoadMoreSessions}
        onSearchChange={setSessionSearch}
        selectedSession={selectedSession}
        onSelectSession={handleSelectSession}
        onCopySessionId={handleCopySessionIdStable}
        lockedSessionId={lockedSessionId}
        onToggleLockSession={handleToggleLockSession}
        windowDraggable={preferences.window_draggable !== false}
        onStartDrag={handleStartWindowDrag}
        updateStatus={updateStatus}
        updateInfo={updateInfo}
        updateError={updateError}
        onDownloadUpdate={() => void handleDownloadUpdate()}
        onApplyUpdate={() => void handleApplyUpdate()}
        onCopyUpdateCommand={() => void handleCopyUpdateCommand()}
        onRunUpdateInTerminal={() => void handleRunUpdateInTerminal()}
        onOpenReleaseUrl={() => void handleOpenReleaseUrl()}
        overlayContext={overlayContext}
        leftSidebarCollapsed={leftSidebarCollapsed}
        rightSidebarCollapsed={rightSidebarCollapsed}
        rightSidebarDraftCount={draftAnnotations.length}
        onToggleLeftSidebar={handleToggleLeftSidebar}
        onToggleRightSidebar={handleToggleRightSidebar}
        onToggleLang={handleToggleLangStable}
        onOpenWorktrees={handleOpenWorktrees}
        onOpenSettings={handleOpenSettings}
        onHideOverlay={handleHideOverlayStable}
      />

      {/* Pending Antigravity link banner */}
      {pendingLinks.length > 0 &&
        (renderPendingLinksBanner ? (
          renderPendingLinksBanner({
            pendingLinks,
            onRefresh: refreshPendingLinks,
          })
        ) : (
          <PendingLinkBanner
            pendingLinks={pendingLinks}
            sessions={sessions}
            branchEdges={branchEdges}
            candidateSessionId={latestCandidateSessionId}
            onLinked={handlePendingLinkConfirmed}
            onDismissed={handlePendingLinkDismissed}
            onError={(err) => showToast(t("toast.error", { error: err }), "error")}
          />
        ))}

      {/* Three-column workbench */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        {/* Left column: Branch Tree + Turn Outline */}
        {!leftSidebarCollapsed && (
          <aside
            data-testid="left-sidebar"
            className="nf-sidebar flex w-[256px] shrink-0 flex-col overflow-hidden border-r nf-border"
          >
            <BranchTree
              sessions={sessions}
              branchEdges={branchEdges}
              selectedSession={selectedSession}
              onSelectSession={handleSelectSession}
              onReturnToBranch={handleReturnToBranchStable}
              onCopySessionId={handleCopySessionIdStable}
              lockedSessionId={lockedSessionId}
              onToggleLockSession={handleToggleLockBranch}
              onDeleteBranch={handleDeleteBranchStable}
              returningSessionId={returningSessionId}
              deletingBranchId={deletingBranchId}
            />
            <TurnOutline
              turns={outlineItems}
              activeTurnId={activeTurnId}
              commentCountsByTurn={commentCountsByTurn}
              onSelectTurn={handleSelectTurn}
            />
          </aside>
        )}

        {/* Center column: Conversation & Opened Files */}
        <div
          ref={centerColumnRef}
          className="relative flex min-w-0 flex-1 flex-col overflow-hidden"
        >
          {findBarOpen && (
            <FindBar
              containerRef={centerColumnRef}
              activeScopeKey={`${selectedSession?.id ?? ""}:${activeCenterTab}:${turns.length}:${scrollRequestNonce}`}
              focusNonce={findFocusNonce}
              onQueryChange={setFindQuery}
              onClose={handleCloseFindBar}
            />
          )}
          {openFiles.length > 0 && (
            <div
              role="tablist"
              aria-label="Center views"
              data-testid="center-file-tabs"
              className="nf-scroll flex h-9 shrink-0 items-center gap-1 overflow-x-auto border-b nf-border bg-black/[0.02] px-2.5 dark:bg-white/[0.025]"
            >
              <button
                type="button"
                role="tab"
                data-testid="center-tab-conversation"
                aria-selected={activeCenterTab === "conversation"}
                onClick={() => setActiveCenterTab("conversation")}
                className={`inline-flex shrink-0 items-center gap-1.5 rounded-md px-2.5 py-1 text-[11.5px] font-medium transition-colors ${
                  activeCenterTab === "conversation"
                    ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700/90 dark:text-neutral-50"
                    : "text-neutral-600 hover:bg-black/[0.04] hover:text-neutral-900 dark:text-neutral-400 dark:hover:bg-white/[0.06] dark:hover:text-neutral-100"
                }`}
              >
                <span>{t("reader.tabConversation")}</span>
              </button>

              {openFiles.map((tab) => {
                const isSelected = activeCenterTab === tab.path;
                const fileCommentCount = draftCountByFilePath[tab.path] ?? 0;
                return (
                  <div
                    key={tab.path}
                    className={`group inline-flex max-w-[200px] shrink-0 items-center rounded-md text-[11.5px] font-medium transition-colors ${
                      isSelected
                        ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700/90 dark:text-neutral-50"
                        : "text-neutral-600 hover:bg-black/[0.04] hover:text-neutral-900 dark:text-neutral-400 dark:hover:bg-white/[0.06] dark:hover:text-neutral-100"
                    }`}
                  >
                    <button
                      type="button"
                      role="tab"
                      data-testid={`center-tab-file-${tab.fileName}`}
                      aria-selected={isSelected}
                      title={tab.displayPath}
                      onClick={() => setActiveCenterTab(tab.path)}
                      className="flex min-w-0 items-center gap-1.5 py-1 pl-2.5 pr-1 text-left"
                    >
                      <span className="truncate font-mono text-[11px]">
                        {tab.fileName}
                      </span>
                      {fileCommentCount > 0 && (
                        <span className="shrink-0 rounded-full bg-amber-500/20 px-1.5 py-0.2 text-[9.5px] font-semibold text-amber-800 dark:text-amber-300">
                          {fileCommentCount}
                        </span>
                      )}
                    </button>
                    <button
                      type="button"
                      data-testid={`close-tab-file-${tab.fileName}`}
                      aria-label={`${t("common.close")} ${tab.fileName}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        handleCloseFileTab(tab.path);
                      }}
                      className="mr-1 rounded px-1 py-0.5 text-[10px] text-neutral-400 hover:bg-black/[0.07] hover:text-neutral-800 dark:hover:bg-white/[0.1] dark:hover:text-neutral-100"
                    >
                      ✕
                    </button>
                  </div>
                );
              })}
            </div>
          )}

          <div
            className={
              activeCenterTab === "conversation"
                ? "flex min-h-0 flex-1 flex-col overflow-hidden"
                : "hidden"
            }
          >
            <MarkdownReader
              session={selectedSession}
              turns={turns}
              totalTurns={totalTurns || turns.length}
              hasEarlierTurns={hasEarlierTurns}
              hasLaterTurns={hasLaterTurns}
              isLoadingTurnWindow={isLoadingTurnWindow}
              loadedStepsByTurn={loadedStepsByTurn}
              annotations={annotations}
              bookmarks={bookmarks}
              activeTurnId={activeTurnId}
              activeAnnotationId={activeAnnotationId}
              activeBookmarkId={activeBookmarkId}
              autoExpandOnScroll={Boolean(preferences.auto_expand_on_scroll)}
              closePopoverOnOutsideClick={closePopoverOnOutsideClick}
              findQuery={activeCenterTab === "conversation" ? findQuery : ""}
              scrollRequestNonce={scrollRequestNonce}
              isLoading={isLoadingDetail}
              onCreateAnnotation={handleCreateAnnotationStable}
              onCreateBookmark={handleCreateBookmark}
              onSelectAnnotation={handleSelectAnnotation}
              onSelectBookmark={handleSelectBookmark}
              onActiveTurnChange={handleActiveTurnChange}
              onOpenBranchModal={handleOpenBranch}
              onLoadEarlierTurns={handleLoadEarlierTurns}
              onLoadNewerTurns={handleLoadNewerTurns}
              onJumpToLatest={handleJumpToLatest}
              onRefreshSession={handleRefreshSession}
              isRefreshing={isRefreshingSession}
              onLoadTurnSteps={handleLoadTurnSteps}
              onOpenExternalUrl={handleOpenExternalUrlStable}
              onOpenLocalFile={handleOpenLocalFileStable}
              onPopoverOpenChange={setCommentPopoverOpen}
              scrollContainerRef={scrollContainerRef}
            />
          </div>

          {activeFileTab && (
            <FileViewer
              file={fileContentsByPath[activeFileTab.path] ?? null}
              fallbackPath={activeFileTab.path}
              fallbackDisplayPath={activeFileTab.displayPath}
              isLoading={
                loadingFilePath === activeFileTab.path &&
                !fileContentsByPath[activeFileTab.path]
              }
              error={fileErrorByPath[activeFileTab.path] ?? null}
              targetLineStart={activeFileTab.lineStart}
              targetLineEnd={activeFileTab.lineEnd}
              turnDiff={activeFileTab.turnDiff}
              turnIndex={activeFileTab.turnIndex}
              preferredMode={activeFileTab.preferredMode}
              codeTheme={codeTheme}
              onCodeThemeChange={handleCodeThemeChange}
              closePopoverOnOutsideClick={closePopoverOnOutsideClick}
              scrollRequestNonce={scrollRequestNonce}
              annotations={activeFileAnnotations}
              bookmarks={activeFileBookmarks}
              annotationNumberById={fileDraftNumberById}
              activeAnnotationId={activeAnnotationId}
              activeBookmarkId={activeBookmarkId}
              onCreateAnnotation={handleCreateAnnotationStable}
              onCreateBookmark={handleCreateBookmark}
              onSelectAnnotation={handleSelectAnnotation}
              onSelectBookmark={handleSelectBookmark}
              onOpenExternalUrl={handleOpenExternalUrlStable}
              onOpenLocalFile={handleOpenLocalFileStable}
              onReload={() =>
                void handleOpenLocalFile(
                  activeFileTab.path,
                  activeFileTab.lineStart,
                  activeFileTab.lineEnd,
                  true,
                )
              }
              onRevealInFinder={() => void handleRevealFileInFinder(activeFileTab.path)}
              onPopoverOpenChange={setCommentPopoverOpen}
            />
          )}
        </div>

        {/* Right column: Draft Comments Sidebar */}
        {!rightSidebarCollapsed && (
          <DraftCommentsSidebar
            annotations={scopedDraftAnnotations}
            sentAnnotations={scopedSentAnnotations}
            bookmarks={bookmarks}
            sentCount={sentCount}
            commentScope={commentScope}
            onCommentScopeChange={setCommentScope}
            uncheckedDraftIds={uncheckedDraftIds}
            onToggleDraftSelected={handleToggleDraftSelected}
            onToggleAllDraftsSelected={handleToggleAllDraftsSelected}
            activeTurnIndex={activeTurnIndex}
            activeFileName={activeFileTab?.fileName ?? null}
            totalDraftCount={draftAnnotations.length}
            totalSentCount={sentCount}
            turnIndexById={turnIndexById}
            activeAnnotationId={activeAnnotationId}
            activeBookmarkId={activeBookmarkId}
            clearNoteNonce={clearNoteNonce}
            autoEnter={autoEnter}
            onAutoEnterChange={setAutoEnter}
            overlayContext={overlayContext}
            selectedSession={selectedSession}
            defaultTerminal={preferences.default_terminal}
            mismatchPending={mismatchPending}
            accessibilityMissing={accessibilityMissing}
            isSending={isSending}
            onLocate={handleLocateAnnotation}
            onLocateBookmark={handleLocateBookmark}
            onUpdateAnnotation={handleUpdateAnnotationStable}
            onUpdateBookmark={handleUpdateBookmark}
            onDeleteAnnotation={handleDeleteAnnotationStable}
            onDeleteBookmark={handleDeleteBookmark}
            onRequeueAnnotation={handleRequeueAnnotationStable}
            onSend={handleSendStable}
            onCopyOnly={handleCopyOnlyStable}
            onPasteAnyway={handlePasteAnywayStable}
            onCancelMismatch={handleCancelMismatchStable}
            onOpenAccessibilitySettings={handleOpenAccessibilityStable}
            onDismissAccessibility={handleDismissAccessibilityStable}
          />
        )}
      </div>

      {/* Toast notification */}
      {toast && (
        <div
          role="status"
          aria-live="polite"
          className={`fixed bottom-4 left-1/2 z-50 max-w-lg -translate-x-1/2 rounded-full border px-4 py-2 text-xs font-medium shadow-lg backdrop-blur-md ${
            toast.tone === "error"
              ? "border-red-400/50 bg-red-600/95 text-white"
              : "nf-border bg-neutral-900/92 text-white dark:bg-neutral-100/95 dark:text-neutral-900"
          }`}
        >
          {toast.text}
        </div>
      )}

      {/* Modals */}
      {branchTargetTurn &&
        selectedSession &&
        (renderBranchModal ? (
          renderBranchModal({
            targetTurn: branchTargetTurn,
            session: selectedSession,
            sessionDetail: branchSessionDetail,
            draftAnnotations,
            onClose: () => setBranchTargetTurn(null),
            onLaunched: handleBranchLaunched,
          })
        ) : (
          <BranchModal
            targetTurn={branchTargetTurn}
            session={selectedSession}
            sessionDetail={branchSessionDetail}
            draftAnnotations={draftAnnotations}
            feedbackTemplate={
              lang === "zh"
                ? preferences.feedback_template_zh
                : preferences.feedback_template_en
            }
            defaultTerminal={preferences.default_terminal}
            summonedApp={overlayContext?.summoned_app ?? null}
            onClose={() => setBranchTargetTurn(null)}
            onLaunched={handleBranchLaunched}
          />
        ))}

      {worktreesOpen &&
        (renderWorktreesModal ? (
          renderWorktreesModal({
            onClose: () => setWorktreesOpen(false),
          })
        ) : (
          <WorktreeManager
            defaultTerminal={preferences.default_terminal}
            onClose={() => setWorktreesOpen(false)}
            onToast={showToast}
            onRemoved={handleWorktreeRemoved}
          />
        ))}

      {settingsOpen &&
        (renderSettingsModal ? (
          renderSettingsModal({
            preferences,
            onSaved: handleSettingsSaved,
            onClose: () => setSettingsOpen(false),
          })
        ) : (
          <SettingsModal
            preferences={preferences}
            appearance={appearance}
            onAppearanceChange={handleAppearanceChange}
            codeTheme={codeTheme}
            onCodeThemeChange={handleCodeThemeChange}
            closePopoverOnOutsideClick={closePopoverOnOutsideClick}
            onClosePopoverOnOutsideClickChange={handleClosePopoverOnOutsideClickChange}
            appVersion={appVersion}
            updateStatus={updateStatus}
            updateInfo={updateInfo}
            onCheckForUpdate={() => void handleManualCheckForUpdate()}
            onSaved={handleSettingsSaved}
            onClose={() => setSettingsOpen(false)}
          />
        ))}

      {aboutOpen && (
        <AboutModal
          appVersion={appVersion}
          updateStatus={updateStatus}
          updateInfo={updateInfo}
          onCheckForUpdate={() => void handleManualCheckForUpdate()}
          onApplyUpdate={() => void handleApplyUpdate()}
          onOpenGitHub={() => void handleOpenGitHubRepo()}
          onClose={() => setAboutOpen(false)}
        />
      )}
    </div>
  );
}

export default App;
