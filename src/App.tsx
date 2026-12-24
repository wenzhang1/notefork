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
import { DraftCommentsSidebar, type SidebarScope } from "./components/DraftCommentsSidebar";
import { FileViewer } from "./components/FileViewer";
import { FindBar } from "./components/FindBar";
import { MarkdownReader } from "./components/MarkdownReader";
import { PendingLinkBanner } from "./components/PendingLinkBanner";
import { SettingsModal } from "./components/SettingsModal";
import { TopBar, type HarnessFilter } from "./components/TopBar";
import { TurnOutline } from "./components/TurnOutline";
import { WorktreeManager } from "./components/WorktreeManager";
import type { TextAnchor } from "./lib/anchorEngine";
import {
  DEFAULT_FEEDBACK_TEMPLATE_EN,
  DEFAULT_FEEDBACK_TEMPLATE_ZH,
  formatFeedbackPrompt,
} from "./lib/feedbackFormatter";
import {
  isGuiChatHost,
  parseFileTurnId,
  resolveDispatchTarget,
  sortDraftAnnotations,
} from "./lib/formatters";
import {
  loadSavedAppearanceSettings,
  resolveActiveCodeTheme,
  resolveAppTheme,
  saveAppearanceSettings,
  type AppearanceSettings,
  type CodeThemeId,
} from "./lib/codeThemes";
import { tauriApi } from "./lib/tauriApi";
import type {
  Annotation,
  AppUpdateStatus,
  Bookmark,
  BranchEdge,
  BranchLaunchResult,
  LocalFileContent,
  OpenLocalFileOptions,
  OverlayContext,
  PendingLink,
  SessionDetail,
  SessionSummary,
  SessionWindow,
  Turn,
  TurnOutlineItem,
  TurnStepsPayload,
  UpdateCheckResult,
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

interface OpenedFileTab {
  path: string;
  fileName: string;
  displayPath: string;
  lineStart?: number;
  lineEnd?: number;
  turnDiff?: string | null;
  turnIndex?: number;
  preferredMode?: "preview" | "source" | "diff";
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

function createAnnotationId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `ann-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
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

  const SESSION_PAGE_SIZE = 10;
  const TURN_WINDOW_SIZE = 15;

  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [totalSessions, setTotalSessions] = useState<number>(0);
  const [hasMoreSessions, setHasMoreSessions] = useState<boolean>(false);
  const [isLoadingMoreSessions, setIsLoadingMoreSessions] = useState<boolean>(false);
  const [sessionSearch, setSessionSearch] = useState<string>("");
  const [branchEdges, setBranchEdges] = useState<BranchEdge[]>([]);
  const [pendingLinks, setPendingLinks] = useState<PendingLink[]>([]);
  const [harnessFilter, setHarnessFilter] = useState<HarnessFilter>("all");
  const [selectedSession, setSelectedSession] = useState<SessionSummary | null>(null);
  const [sessionDetail, setSessionDetail] = useState<SessionDetail | null>(null);
  const [turnOutline, setTurnOutline] = useState<TurnOutlineItem[]>([]);
  const [totalTurns, setTotalTurns] = useState<number>(0);
  const [windowStart, setWindowStart] = useState<number>(0);
  const [windowEnd, setWindowEnd] = useState<number>(0);
  const [hasEarlierTurns, setHasEarlierTurns] = useState<boolean>(false);
  const [hasLaterTurns, setHasLaterTurns] = useState<boolean>(false);
  const [isLoadingTurnWindow, setIsLoadingTurnWindow] = useState<boolean>(false);
  const [loadedStepsByTurn, setLoadedStepsByTurn] = useState<
    Record<string, TurnStepsPayload>
  >({});
  const [isLoadingDetail, setIsLoadingDetail] = useState<boolean>(false);
  const [isRefreshingSession, setIsRefreshingSession] = useState<boolean>(false);
  const [annotations, setAnnotations] = useState<Annotation[]>([]);
  const [bookmarks, setBookmarks] = useState<Bookmark[]>([]);
  const [preferences, setPreferences] = useState<UserPreferences>(DEFAULT_PREFERENCES);
  const [overlayContext, setOverlayContext] = useState<OverlayContext | null>(null);

  const [activeTurnId, setActiveTurnId] = useState<string | null>(null);
  const [commentScope, setCommentScope] = useState<SidebarScope>("turn");
  const [uncheckedDraftIds, setUncheckedDraftIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [activeAnnotationId, setActiveAnnotationId] = useState<string | null>(null);
  const [activeBookmarkId, setActiveBookmarkId] = useState<string | null>(null);
  const [lockedSessionId, setLockedSessionId] = useState<string | null>(null);
  const [scrollRequestNonce, setScrollRequestNonce] = useState(0);
  const [clearNoteNonce, setClearNoteNonce] = useState(0);
  const [autoEnter, setAutoEnter] = useState(false);

  const [mismatchPending, setMismatchPending] = useState(false);
  const [accessibilityMissing, setAccessibilityMissing] = useState(false);
  const [isSending, setIsSending] = useState(false);
  const [returningSessionId, setReturningSessionId] = useState<string | null>(null);
  const [deletingBranchId, setDeletingBranchId] = useState<string | null>(null);
  const [commentPopoverOpen, setCommentPopoverOpen] = useState(false);
  const [toast, setToast] = useState<ToastMessage | null>(null);

  // Task 9 modal/banner state
  const [branchTargetTurn, setBranchTargetTurn] = useState<Turn | null>(null);
  const [worktreesOpen, setWorktreesOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [aboutOpen, setAboutOpen] = useState(false);
  const [latestCandidateSessionId, setLatestCandidateSessionId] = useState<string | null>(
    null,
  );
  const [appVersion, setAppVersion] = useState<string>("0.3.2");
  const [updateStatus, setUpdateStatus] = useState<AppUpdateStatus>("idle");
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);

  // Collapsible sidebars (persisted locally for wide code/diff review)
  const [leftSidebarCollapsed, setLeftSidebarCollapsed] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem("notefork:leftSidebarCollapsed") === "1";
    } catch {
      return false;
    }
  });
  const [rightSidebarCollapsed, setRightSidebarCollapsed] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem("notefork:rightSidebarCollapsed") === "1";
    } catch {
      return false;
    }
  });

  const handleToggleLeftSidebar = useCallback(() => {
    setLeftSidebarCollapsed((prev) => {
      const next = !prev;
      try {
        window.localStorage.setItem("notefork:leftSidebarCollapsed", next ? "1" : "0");
      } catch {
        // Ignore storage errors in restricted environments.
      }
      return next;
    });
  }, []);

  const handleToggleRightSidebar = useCallback(() => {
    setRightSidebarCollapsed((prev) => {
      const next = !prev;
      try {
        window.localStorage.setItem("notefork:rightSidebarCollapsed", next ? "1" : "0");
      } catch {
        // Ignore storage errors in restricted environments.
      }
      return next;
    });
  }, []);

  // Appearance (Light / Dark / System / Time schedule) & per-mode code highlight themes
  const [appearance, setAppearance] = useState<AppearanceSettings>(() =>
    loadSavedAppearanceSettings(),
  );
  const [systemPrefersDark, setSystemPrefersDark] = useState<boolean>(() => {
    try {
      return Boolean(window.matchMedia?.("(prefers-color-scheme: dark)").matches);
    } catch {
      return false;
    }
  });
  const [scheduleClockTick, setScheduleClockTick] = useState<number>(0);

  useEffect(() => {
    if (typeof window.matchMedia !== "function") {
      return;
    }
    const mql = window.matchMedia("(prefers-color-scheme: dark)");
    setSystemPrefersDark(mql.matches);
    const onChange = (event: MediaQueryListEvent) => {
      setSystemPrefersDark(event.matches);
    };
    if (typeof mql.addEventListener === "function") {
      mql.addEventListener("change", onChange);
      return () => mql.removeEventListener("change", onChange);
    }
    return undefined;
  }, []);

  useEffect(() => {
    if (appearance.followSystemTheme || appearance.manualThemeMode !== "schedule") {
      return;
    }
    const timer = window.setInterval(() => {
      setScheduleClockTick((tick) => tick + 1);
    }, 60_000);
    return () => window.clearInterval(timer);
  }, [appearance.followSystemTheme, appearance.manualThemeMode]);

  const resolvedAppTheme = useMemo(() => {
    void scheduleClockTick;
    return resolveAppTheme(appearance, systemPrefersDark);
  }, [appearance, systemPrefersDark, scheduleClockTick]);

  const codeTheme = useMemo(
    () => resolveActiveCodeTheme(appearance, resolvedAppTheme),
    [appearance, resolvedAppTheme],
  );

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", resolvedAppTheme);
    document.documentElement.setAttribute("data-code-theme", codeTheme);
    document.documentElement.style.setProperty(
      "--nf-bg-alpha",
      String(appearance.overlayOpacity ?? 0.96),
    );
  }, [resolvedAppTheme, codeTheme, appearance.overlayOpacity]);

  const handleAppearanceChange = useCallback(
    (next: AppearanceSettings) => {
      setAppearance(next);
      const nextResolved = resolveAppTheme(next, systemPrefersDark);
      const nextCode = resolveActiveCodeTheme(next, nextResolved);
      saveAppearanceSettings(next, nextCode);
    },
    [systemPrefersDark],
  );

  const handleCodeThemeChange = useCallback(
    (nextTheme: CodeThemeId) => {
      setAppearance((prev) => {
        const next: AppearanceSettings = prev.syncCodeThemeWithAppearance
          ? resolvedAppTheme === "dark"
            ? { ...prev, codeThemeDark: nextTheme }
            : { ...prev, codeThemeLight: nextTheme }
          : { ...prev, codeThemeUnified: nextTheme };
        saveAppearanceSettings(next, nextTheme);
        return next;
      });
    },
    [resolvedAppTheme],
  );

  // Optional auto-close comment popover on outside click (default false)
  const [closePopoverOnOutsideClick, setClosePopoverOnOutsideClick] = useState<boolean>(
    () => {
      try {
        return (
          window.localStorage.getItem("notefork:closePopoverOnOutsideClick") === "1"
        );
      } catch {
        return false;
      }
    },
  );
  const handleClosePopoverOnOutsideClickChange = useCallback((next: boolean) => {
    setClosePopoverOnOutsideClick(next);
    try {
      window.localStorage.setItem(
        "notefork:closePopoverOnOutsideClick",
        next ? "1" : "0",
      );
    } catch {
      // Ignore storage errors.
    }
  }, []);

  // In-page FindBar (Cmd/Ctrl + F)
  const [findBarOpen, setFindBarOpen] = useState(false);
  const [findFocusNonce, setFindFocusNonce] = useState(0);
  const [findQuery, setFindQuery] = useState("");
  const centerColumnRef = useRef<HTMLDivElement | null>(null);
  const handleCloseFindBar = useCallback(() => {
    setFindBarOpen(false);
    setFindQuery("");
  }, []);

  // In-session file viewer tabs
  const [openFiles, setOpenFiles] = useState<OpenedFileTab[]>([]);
  const [activeCenterTab, setActiveCenterTab] = useState<string>("conversation");
  const [fileContentsByPath, setFileContentsByPath] = useState<
    Record<string, LocalFileContent>
  >({});
  const [loadingFilePath, setLoadingFilePath] = useState<string | null>(null);
  const [fileErrorByPath, setFileErrorByPath] = useState<Record<string, string>>({});

  const scrollContainerRef = useRef<HTMLDivElement | null>(null);
  const selectedSessionRef = useRef<SessionSummary | null>(null);
  const harnessFilterRef = useRef<HarnessFilter>("all");
  const sessionSearchRef = useRef<string>("");
  const sessionsCountRef = useRef<number>(0);
  const windowStartRef = useRef<number>(0);
  const windowEndRef = useRef<number>(0);
  const hasEarlierTurnsRef = useRef<boolean>(false);
  const hasLaterTurnsRef = useRef<boolean>(false);
  const isLoadingTurnWindowRef = useRef<boolean>(false);
  const isRefreshingSessionRef = useRef<boolean>(false);
  const detailRequestSeqRef = useRef<number>(0);
  const toastTimerRef = useRef<number | null>(null);
  const popoverOpenRef = useRef(false);
  const lockedSessionIdRef = useRef<string | null>(null);
  const manualCheckUpdateRef = useRef<() => void>(() => {});
  const tRef = useRef(t);

  selectedSessionRef.current = selectedSession;
  harnessFilterRef.current = harnessFilter;
  sessionSearchRef.current = sessionSearch;
  sessionsCountRef.current = sessions.length;
  windowStartRef.current = windowStart;
  windowEndRef.current = windowEnd;
  hasEarlierTurnsRef.current = hasEarlierTurns;
  hasLaterTurnsRef.current = hasLaterTurns;
  isLoadingTurnWindowRef.current = isLoadingTurnWindow;
  popoverOpenRef.current = commentPopoverOpen;
  lockedSessionIdRef.current = lockedSessionId;
  tRef.current = t;

  const fetchSessionPage = useCallback(
    async (
      filter: HarnessFilter,
      offset: number,
      limit: number,
      search: string,
    ): Promise<{ sessions: SessionSummary[]; total: number; has_more: boolean }> => {
      const harnessParam = filter === "all" ? null : filter;
      const searchParam = search.trim().length > 0 ? search.trim() : null;
      try {
        const page = await tauriApi.listSessionsPage(
          harnessParam,
          offset,
          limit,
          searchParam,
        );
        if (page && Array.isArray(page.sessions)) {
          return page;
        }
      } catch {
        // Fallback to listSessions below (e.g. legacy test mocks without list_sessions_page).
      }
      const all = await tauriApi.listSessions();
      const filtered = Array.isArray(all)
        ? all.filter((s) => {
            if (harnessParam && s.harness !== harnessParam) {
              return false;
            }
            if (searchParam) {
              const q = searchParam.toLowerCase();
              return (
                s.title.toLowerCase().includes(q) ||
                s.cwd.toLowerCase().includes(q) ||
                s.id.toLowerCase().includes(q) ||
                (s.branch_label ?? "").toLowerCase().includes(q)
              );
            }
            return true;
          })
        : [];
      const slice = filtered.slice(offset, offset + limit);
      return {
        sessions: slice,
        total: filtered.length,
        has_more: offset + slice.length < filtered.length,
      };
    },
    [],
  );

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

  const syncSelectedSession = useCallback((freshSessions: SessionSummary[]) => {
    setSelectedSession((prev) => {
      if (!prev) {
        return prev;
      }
      return freshSessions.find((s) => s.id === prev.id) ?? prev;
    });
  }, []);

  const refreshPendingLinks = useCallback(async () => {
    try {
      const links = await tauriApi.listPendingLinks();
      setPendingLinks(links);
    } catch {
      // Non-fatal background refresh failure.
    }
  }, []);

  const fetchSessionWindow = useCallback(
    async (
      session: SessionSummary,
      endExclusive: number | null,
      limit: number,
      focusTurnIndex: number | null = null,
    ): Promise<SessionWindow> => {
      try {
        const win = await tauriApi.getSessionWindow(
          session.harness,
          session.file_path,
          endExclusive,
          limit,
          focusTurnIndex,
        );
        if (win && Array.isArray(win.turns)) {
          return win;
        }
      } catch {
        // Fallback to legacy getSessionDetail (e.g. older test mocks without get_session_window).
      }
      const detail = await tauriApi.getSessionDetail(
        session.harness,
        session.file_path,
      );
      const all = detail.turns ?? [];
      const total = all.length;
      let start = 0;
      let end = total;
      if (total > 0) {
        if (focusTurnIndex !== null) {
          const pos = all.findIndex((turn) => turn.index === focusTurnIndex);
          const anchor = pos >= 0 ? pos : total - 1;
          const half = Math.floor(limit / 2);
          end = Math.min(total, anchor + limit - half);
          start = Math.max(0, end - limit);
        } else if (endExclusive !== null) {
          end = Math.min(total, endExclusive);
          start = Math.max(0, end - limit);
        } else {
          end = total;
          start = Math.max(0, end - limit);
        }
      }
      const outline: TurnOutlineItem[] = all.map((turn) => ({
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
      return {
        summary: detail.summary,
        total_turns: total,
        window_start: start,
        window_end: end,
        has_earlier: start > 0,
        has_later: end < total,
        outline,
        turns: all.slice(start, end),
        is_git_repo: detail.is_git_repo,
        git_repo_root: detail.git_repo_root,
      };
    },
    [],
  );

  const loadSessionDetail = useCallback(
    async (
      session: SessionSummary,
      preserveScroll: boolean,
      options?: { forceScrollToLatest?: boolean },
    ) => {
      const reqSeq = ++detailRequestSeqRef.current;
      const forceScrollToLatest = Boolean(options?.forceScrollToLatest);
      const savedScrollTop =
        preserveScroll && !forceScrollToLatest
          ? scrollContainerRef.current?.scrollTop ?? null
          : null;
      if (!preserveScroll) {
        setSessionDetail(null);
        setTurnOutline([]);
        setTotalTurns(0);
        setWindowStart(0);
        setWindowEnd(0);
        setHasEarlierTurns(false);
        setHasLaterTurns(false);
        setLoadedStepsByTurn({});
        setIsLoadingDetail(true);
      }
      try {
        const win = await fetchSessionWindow(
          session,
          null,
          TURN_WINDOW_SIZE,
          null,
        );
        if (
          detailRequestSeqRef.current !== reqSeq ||
          selectedSessionRef.current?.id !== session.id
        ) {
          return false;
        }
        setSessionDetail({
          summary: win.summary,
          turns: win.turns,
          is_git_repo: win.is_git_repo,
          git_repo_root: win.git_repo_root,
        });
        setTurnOutline(win.outline);
        setTotalTurns(win.total_turns);
        setWindowStart(win.window_start);
        setWindowEnd(win.window_end);
        setHasEarlierTurns(win.has_earlier);
        setHasLaterTurns(win.has_later);
        if (forceScrollToLatest && win.turns.length > 0) {
          // Summon / manual refresh: keep the current content on screen while
          // fetching, then jump (and expand) the newest turn so fresh output
          // is visible immediately.
          const latestTurn = win.turns[win.turns.length - 1];
          setActiveTurnId(latestTurn.id);
          setScrollRequestNonce((n) => n + 1);
          requestAnimationFrame(() => {
            const latestEl = document.getElementById(`turn-${latestTurn.id}`);
            if (latestEl?.scrollIntoView) {
              latestEl.scrollIntoView({ behavior: "auto", block: "start" });
            } else if (scrollContainerRef.current) {
              scrollContainerRef.current.scrollTop =
                scrollContainerRef.current.scrollHeight;
            }
          });
        } else if (preserveScroll && savedScrollTop !== null) {
          requestAnimationFrame(() => {
            if (scrollContainerRef.current) {
              scrollContainerRef.current.scrollTop = savedScrollTop;
            }
          });
        } else if (win.turns.length > 0) {
          // Default focus on the latest turn (user's preferred reading direction).
          const latestTurn = win.turns[win.turns.length - 1];
          setActiveTurnId(latestTurn.id);
          if (win.turns.length > 1) {
            requestAnimationFrame(() => {
              const latestEl = document.getElementById(`turn-${latestTurn.id}`);
              if (latestEl?.scrollIntoView) {
                latestEl.scrollIntoView({ behavior: "auto", block: "start" });
              } else if (scrollContainerRef.current) {
                scrollContainerRef.current.scrollTop =
                  scrollContainerRef.current.scrollHeight;
              }
            });
          }
        }
        return true;
      } catch (err) {
        if (detailRequestSeqRef.current === reqSeq) {
          showToast(tRef.current("toast.error", { error: String(err) }), "error");
        }
        return false;
      } finally {
        if (
          !preserveScroll &&
          detailRequestSeqRef.current === reqSeq &&
          selectedSessionRef.current?.id === session.id
        ) {
          setIsLoadingDetail(false);
        }
      }
    },
    [fetchSessionWindow, showToast],
  );

  const handleRefreshSession = useCallback(async () => {
    const current = selectedSessionRef.current;
    if (!current || isRefreshingSessionRef.current) {
      return;
    }
    isRefreshingSessionRef.current = true;
    setIsRefreshingSession(true);
    try {
      const refreshed = await loadSessionDetail(current, true, {
        forceScrollToLatest: true,
      });
      if (refreshed) {
        showToast(tRef.current("toast.sessionRefreshed"));
      }
    } finally {
      isRefreshingSessionRef.current = false;
      setIsRefreshingSession(false);
    }
  }, [loadSessionDetail, showToast]);

  const handleLoadEarlierTurns = useCallback(async () => {
    const current = selectedSessionRef.current;
    if (
      !current ||
      isLoadingTurnWindowRef.current ||
      !hasEarlierTurnsRef.current ||
      windowStartRef.current <= 0
    ) {
      return;
    }
    const reqSeq = detailRequestSeqRef.current;
    const prevScrollHeight = scrollContainerRef.current?.scrollHeight ?? 0;
    const prevScrollTop = scrollContainerRef.current?.scrollTop ?? 0;
    setIsLoadingTurnWindow(true);
    try {
      const win = await fetchSessionWindow(
        current,
        windowStartRef.current,
        TURN_WINDOW_SIZE,
        null,
      );
      if (
        detailRequestSeqRef.current !== reqSeq ||
        selectedSessionRef.current?.id !== current.id
      ) {
        return;
      }
      setSessionDetail((prev) => {
        if (!prev) {
          return {
            summary: win.summary,
            turns: win.turns,
            is_git_repo: win.is_git_repo,
            git_repo_root: win.git_repo_root,
          };
        }
        const existingIds = new Set(prev.turns.map((turn) => turn.id));
        const prepended = win.turns.filter((turn) => !existingIds.has(turn.id));
        return {
          ...prev,
          turns: [...prepended, ...prev.turns],
        };
      });
      setTurnOutline(win.outline);
      setTotalTurns(win.total_turns);
      setWindowStart(win.window_start);
      setHasEarlierTurns(win.has_earlier);
      requestAnimationFrame(() => {
        const scroller = scrollContainerRef.current;
        if (scroller && prevScrollHeight > 0) {
          const delta = scroller.scrollHeight - prevScrollHeight;
          if (delta > 0) {
            scroller.scrollTop = prevScrollTop + delta;
          }
        }
      });
    } catch {
      // Non-fatal pagination error.
    } finally {
      if (detailRequestSeqRef.current === reqSeq) {
        setIsLoadingTurnWindow(false);
      }
    }
  }, [fetchSessionWindow]);

  const handleLoadNewerTurns = useCallback(async () => {
    const current = selectedSessionRef.current;
    if (
      !current ||
      isLoadingTurnWindowRef.current ||
      !hasLaterTurnsRef.current
    ) {
      return;
    }
    const reqSeq = detailRequestSeqRef.current;
    setIsLoadingTurnWindow(true);
    try {
      const nextEnd = windowEndRef.current + TURN_WINDOW_SIZE;
      const win = await fetchSessionWindow(
        current,
        nextEnd,
        TURN_WINDOW_SIZE,
        null,
      );
      if (
        detailRequestSeqRef.current !== reqSeq ||
        selectedSessionRef.current?.id !== current.id
      ) {
        return;
      }
      setSessionDetail((prev) => {
        if (!prev) {
          return {
            summary: win.summary,
            turns: win.turns,
            is_git_repo: win.is_git_repo,
            git_repo_root: win.git_repo_root,
          };
        }
        const existingIds = new Set(prev.turns.map((turn) => turn.id));
        const appended = win.turns.filter((turn) => !existingIds.has(turn.id));
        return {
          ...prev,
          turns: [...prev.turns, ...appended],
        };
      });
      setTurnOutline(win.outline);
      setTotalTurns(win.total_turns);
      setWindowEnd(win.window_end);
      setHasLaterTurns(win.has_later);
    } catch {
      // Non-fatal pagination error.
    } finally {
      if (detailRequestSeqRef.current === reqSeq) {
        setIsLoadingTurnWindow(false);
      }
    }
  }, [fetchSessionWindow]);

  const handleLoadTurnSteps = useCallback(async (turnId: string) => {
    const current = selectedSessionRef.current;
    if (!current) {
      return;
    }
    try {
      const payload = await tauriApi.getTurnSteps(
        current.harness,
        current.file_path,
        turnId,
      );
      if (selectedSessionRef.current?.id !== current.id) {
        return;
      }
      if (payload) {
        setLoadedStepsByTurn((prev) => ({
          ...prev,
          [turnId]: payload,
        }));
      }
    } catch (err) {
      showToast(tRef.current("toast.error", { error: String(err) }), "error");
    }
  }, [showToast]);

  const loadSessionAnnotations = useCallback(async (sessionId: string) => {
    try {
      const list = await tauriApi.listAnnotations(sessionId, true);
      if (selectedSessionRef.current?.id !== sessionId) {
        return;
      }
      setAnnotations(list);
    } catch {
      // Keep current list on transient fetch errors.
    }
  }, []);

  const loadSessionBookmarks = useCallback(async (sessionId: string) => {
    try {
      const list = await tauriApi.listBookmarks(sessionId);
      setBookmarks(Array.isArray(list) ? list : []);
    } catch {
      setBookmarks([]);
    }
  }, []);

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
  }, [setLang, fetchSessionPage]);

  // Silent background update check (3s after mount + every 6 hours)
  useEffect(() => {
    let cancelled = false;
    const runSilentCheck = async () => {
      try {
        const res = await tauriApi.checkForUpdate();
        if (cancelled || !res || typeof res.has_update !== "boolean") {
          return;
        }
        setUpdateInfo(res);
        setAppVersion(res.current_version);
        if (res.has_update) {
          setUpdateStatus((prev) =>
            prev === "downloading" || prev === "ready" ? prev : "available",
          );
        } else {
          setUpdateStatus((prev) =>
            prev === "downloading" || prev === "ready" ? prev : "up_to_date",
          );
        }
      } catch {
        // Silent failure on background check (offline or test environment).
      }
    };
    const initialTimer = window.setTimeout(() => {
      void runSilentCheck();
    }, 3000);
    const intervalId = window.setInterval(() => {
      void runSilentCheck();
    }, 6 * 60 * 60 * 1000);
    return () => {
      cancelled = true;
      window.clearTimeout(initialTimer);
      window.clearInterval(intervalId);
    };
  }, []);

  // Refetch first 10 sessions when harness filter or search query changes
  const isFirstFilterMountRef = useRef(true);
  useEffect(() => {
    if (isFirstFilterMountRef.current) {
      isFirstFilterMountRef.current = false;
      return;
    }
    let cancelled = false;
    (async () => {
      try {
        const page = await fetchSessionPage(
          harnessFilter,
          0,
          SESSION_PAGE_SIZE,
          sessionSearch,
        );
        if (cancelled) {
          return;
        }
        setSessions(page.sessions);
        setTotalSessions(page.total);
        setHasMoreSessions(page.has_more);
      } catch {
        // Keep current list on transient errors.
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [harnessFilter, sessionSearch, fetchSessionPage]);

  const handleLoadMoreSessions = useCallback(async () => {
    if (isLoadingMoreSessions || !hasMoreSessions) {
      return;
    }
    setIsLoadingMoreSessions(true);
    try {
      const offset = sessionsCountRef.current;
      const page = await fetchSessionPage(
        harnessFilterRef.current,
        offset,
        SESSION_PAGE_SIZE,
        sessionSearchRef.current,
      );
      setSessions((prev) => {
        const seen = new Set(prev.map((s) => `${s.harness}:${s.id}`));
        const appended = page.sessions.filter(
          (s) => !seen.has(`${s.harness}:${s.id}`),
        );
        return [...prev, ...appended];
      });
      setTotalSessions(page.total);
      setHasMoreSessions(page.has_more);
    } catch {
      // Non-fatal pagination error.
    } finally {
      setIsLoadingMoreSessions(false);
    }
  }, [isLoadingMoreSessions, hasMoreSessions, fetchSessionPage]);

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
    setMismatchPending(false);
    setAccessibilityMissing(false);
    setActiveAnnotationId(null);
    setActiveBookmarkId(null);
    setCommentScope("turn");
    setUncheckedDraftIds(new Set());
    setOpenFiles([]);
    setActiveCenterTab("conversation");
    setFileContentsByPath({});
    setLoadingFilePath(null);
    setFileErrorByPath({});
    void loadSessionDetail(selectedSessionRefForLoad, false);
    void loadSessionAnnotations(selectedSessionRefForLoad.id);
    void loadSessionBookmarks(selectedSessionRefForLoad.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedSessionId, loadSessionDetail, loadSessionAnnotations, loadSessionBookmarks]);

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

        // Switch to the detected active session when:
        //  1) we positively identified the exact session in the focused window (session_match_exact), OR
        //  2) the user is currently viewing a different harness (or no session).
        // If detection was only an mtime fallback guess and the user is already viewing a session
        // of the same harness, keep the user's current selection instead of yanking them away.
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

          // Locking only prevents switching to another session; it must never
          // prevent refreshing. Always reload the detail of the session that
          // stays selected on summon, even when its id did not change (e.g.
          // continuing in the same Codex/Claude session, or a locked session).
          // When the id did change, the selectedSessionId effect reloads fresh
          // detail with default scroll-to-latest behavior.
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
  }, [loadSessionDetail, refreshPendingLinks, syncSelectedSession]);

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
    branchTargetTurn,
    worktreesOpen,
    settingsOpen,
    aboutOpen,
    findBarOpen,
    mismatchPending,
    commentPopoverOpen,
    handleToggleLeftSidebar,
    handleToggleRightSidebar,
  ]);

  const filteredSessions = useMemo(() => {
    if (harnessFilter === "all") {
      return sessions;
    }
    return sessions.filter((s) => s.harness === harnessFilter);
  }, [sessions, harnessFilter]);

  const turns = useMemo(() => sessionDetail?.turns ?? [], [sessionDetail]);

  const outlineItems = useMemo<TurnOutlineItem[]>(() => {
    if (turnOutline.length > 0) {
      return turnOutline;
    }
    return turns;
  }, [turnOutline, turns]);

  const branchSessionDetail = useMemo<SessionDetail | null>(() => {
    if (!sessionDetail) {
      return null;
    }
    if (turnOutline.length <= sessionDetail.turns.length) {
      return sessionDetail;
    }
    const loadedById = new Map(sessionDetail.turns.map((turn) => [turn.id, turn]));
    const mergedTurns: Turn[] = turnOutline.map(
      (item) =>
        loadedById.get(item.id) ?? {
          id: item.id,
          index: item.index,
          user_text: item.user_text,
          assistant_blocks: [],
          assistant_markdown: "",
          headings: item.headings,
          thinking: null,
          tool_calls: [],
          timestamp: item.timestamp,
          last_context_tokens: item.last_context_tokens,
          last_cache_read_tokens: item.last_cache_read_tokens,
          total_output_tokens: item.total_output_tokens,
          is_before_compaction: item.is_before_compaction,
          is_truncated: item.is_truncated,
          native_anchor_id: item.native_anchor_id,
          thinking_count: item.thinking_count,
          tool_call_count: item.tool_call_count,
          steps_lazy: true,
        },
    );
    return {
      ...sessionDetail,
      turns: mergedTurns,
    };
  }, [sessionDetail, turnOutline]);

  const turnIndexById = useMemo(() => {
    const map: Record<string, number> = {};
    for (const turn of outlineItems) {
      map[turn.id] = turn.index;
    }
    return map;
  }, [outlineItems]);

  const draftAnnotations = useMemo(
    () =>
      sortDraftAnnotations(
        annotations.filter((ann) => ann.status === "draft"),
        turnIndexById,
      ),
    [annotations, turnIndexById],
  );

  const sentAnnotations = useMemo(
    () =>
      sortDraftAnnotations(
        annotations.filter((ann) => ann.status === "sent"),
        turnIndexById,
      ),
    [annotations, turnIndexById],
  );

  const sentCount = sentAnnotations.length;

  const activeTurnIndex = useMemo(() => {
    if (!activeTurnId) {
      return null;
    }
    return turnIndexById[activeTurnId] ?? null;
  }, [activeTurnId, turnIndexById]);

  const activeFileTab = useMemo(
    () =>
      activeCenterTab !== "conversation"
        ? openFiles.find((f) => f.path === activeCenterTab) ?? null
        : null,
    [activeCenterTab, openFiles],
  );
  const activeFilePath = activeFileTab?.path ?? null;

  const scopedDraftAnnotations = useMemo(() => {
    if (commentScope !== "turn") {
      return draftAnnotations;
    }
    if (activeFilePath) {
      return draftAnnotations.filter(
        (ann) => parseFileTurnId(ann.turn_id)?.path === activeFilePath,
      );
    }
    if (activeTurnId) {
      return draftAnnotations.filter((ann) => ann.turn_id === activeTurnId);
    }
    return draftAnnotations;
  }, [commentScope, activeFilePath, activeTurnId, draftAnnotations]);

  const scopedSentAnnotations = useMemo(() => {
    if (commentScope !== "turn") {
      return sentAnnotations;
    }
    if (activeFilePath) {
      return sentAnnotations.filter(
        (ann) => parseFileTurnId(ann.turn_id)?.path === activeFilePath,
      );
    }
    if (activeTurnId) {
      return sentAnnotations.filter((ann) => ann.turn_id === activeTurnId);
    }
    return sentAnnotations;
  }, [commentScope, activeFilePath, activeTurnId, sentAnnotations]);

  const activeFileAnnotations = useMemo(
    () =>
      activeFilePath
        ? annotations.filter(
            (ann) => parseFileTurnId(ann.turn_id)?.path === activeFilePath,
          )
        : [],
    [annotations, activeFilePath],
  );

  const activeFileBookmarks = useMemo(
    () =>
      activeFilePath
        ? bookmarks.filter(
            (bm) => parseFileTurnId(bm.turn_id)?.path === activeFilePath,
          )
        : [],
    [bookmarks, activeFilePath],
  );

  const fileDraftNumberById = useMemo(() => {
    const map: Record<string, number> = {};
    draftAnnotations.forEach((ann, idx) => {
      map[ann.id] = idx + 1;
    });
    return map;
  }, [draftAnnotations]);

  const draftCountByFilePath = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const ann of draftAnnotations) {
      const ref = parseFileTurnId(ann.turn_id);
      if (ref) {
        counts[ref.path] = (counts[ref.path] ?? 0) + 1;
      }
    }
    return counts;
  }, [draftAnnotations]);

  const selectedScopedDraftAnnotations = useMemo(
    () =>
      scopedDraftAnnotations.filter((ann) => !uncheckedDraftIds.has(ann.id)),
    [scopedDraftAnnotations, uncheckedDraftIds],
  );

  const handleToggleDraftSelected = useCallback((annotationId: string) => {
    setUncheckedDraftIds((prev) => {
      const next = new Set(prev);
      if (next.has(annotationId)) {
        next.delete(annotationId);
      } else {
        next.add(annotationId);
      }
      return next;
    });
  }, []);

  const handleToggleAllDraftsSelected = useCallback(
    (annotationIds: string[], selected: boolean) => {
      setUncheckedDraftIds((prev) => {
        const next = new Set(prev);
        for (const id of annotationIds) {
          if (selected) {
            next.delete(id);
          } else {
            next.add(id);
          }
        }
        return next;
      });
    },
    [],
  );

  const commentCountsByTurn = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const ann of draftAnnotations) {
      counts[ann.turn_id] = (counts[ann.turn_id] ?? 0) + 1;
    }
    return counts;
  }, [draftAnnotations]);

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

  const handleSelectSession = useCallback((session: SessionSummary) => {
    setSelectedSession(session);
  }, []);

  const focusTurnInWindow = useCallback(
    async (turnId: string, turnIndex: number, onAfterMount?: () => void) => {
      const existingEl = document.getElementById(`turn-${turnId}`);
      if (existingEl) {
        existingEl.scrollIntoView?.({ behavior: "smooth", block: "start" });
        onAfterMount?.();
        return;
      }
      const current = selectedSessionRef.current;
      if (!current) {
        return;
      }
      const reqSeq = ++detailRequestSeqRef.current;
      setIsLoadingTurnWindow(true);
      try {
        const win = await fetchSessionWindow(
          current,
          null,
          TURN_WINDOW_SIZE,
          turnIndex,
        );
        if (
          detailRequestSeqRef.current !== reqSeq ||
          selectedSessionRef.current?.id !== current.id
        ) {
          return;
        }
        setSessionDetail({
          summary: win.summary,
          turns: win.turns,
          is_git_repo: win.is_git_repo,
          git_repo_root: win.git_repo_root,
        });
        setTurnOutline(win.outline);
        setTotalTurns(win.total_turns);
        setWindowStart(win.window_start);
        setWindowEnd(win.window_end);
        setHasEarlierTurns(win.has_earlier);
        setHasLaterTurns(win.has_later);
        requestAnimationFrame(() => {
          const el = document.getElementById(`turn-${turnId}`);
          el?.scrollIntoView?.({ behavior: "smooth", block: "start" });
          onAfterMount?.();
        });
      } catch (err) {
        if (detailRequestSeqRef.current === reqSeq) {
          showToast(tRef.current("toast.error", { error: String(err) }), "error");
        }
      } finally {
        if (detailRequestSeqRef.current === reqSeq) {
          setIsLoadingTurnWindow(false);
        }
      }
    },
    [fetchSessionWindow, showToast],
  );

  const handleOpenExternalUrl = useCallback(
    async (url: string) => {
      try {
        await tauriApi.openExternalUrl(url);
      } catch (err) {
        showToast(tRef.current("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast],
  );

  const handleOpenLocalFile = useCallback(
    async (
      rawPath: string,
      lineStart?: number,
      lineEnd?: number,
      forceReload = false,
      options?: OpenLocalFileOptions,
    ) => {
      const current = selectedSessionRef.current;
      const workspaceRoot = current?.worktree_path ?? current?.cwd ?? null;
      const fallbackName =
        rawPath.replace(/\\/g, "/").split("/").pop() || rawPath;

      setLoadingFilePath(rawPath);
      try {
        const content = await tauriApi.readLocalFile(rawPath, workspaceRoot);
        if (!content || typeof content.path !== "string") {
          throw new Error("Unable to read local file.");
        }
        setFileContentsByPath((prev) => ({
          ...prev,
          [content.path]: content,
        }));
        setFileErrorByPath((prev) => {
          if (!prev[content.path] && !prev[rawPath]) {
            return prev;
          }
          const next = { ...prev };
          delete next[content.path];
          delete next[rawPath];
          return next;
        });
        setOpenFiles((prev) => {
          const existingIdx = prev.findIndex((f) => f.path === content.path);
          const tab: OpenedFileTab = {
            path: content.path,
            fileName: content.file_name,
            displayPath: content.display_path,
            lineStart,
            lineEnd,
            turnDiff: options?.turnDiff,
            turnIndex: options?.turnIndex,
            preferredMode: options?.preferredMode,
          };
          if (existingIdx >= 0) {
            const copy = [...prev];
            copy[existingIdx] = {
              ...copy[existingIdx],
              ...tab,
              lineStart: lineStart ?? (forceReload ? copy[existingIdx].lineStart : undefined),
              lineEnd: lineEnd ?? (forceReload ? copy[existingIdx].lineEnd : undefined),
              turnDiff:
                options?.turnDiff !== undefined
                  ? options.turnDiff
                  : forceReload
                    ? copy[existingIdx].turnDiff
                    : undefined,
              turnIndex:
                options?.turnIndex !== undefined
                  ? options.turnIndex
                  : forceReload
                    ? copy[existingIdx].turnIndex
                    : undefined,
              preferredMode:
                options?.preferredMode !== undefined
                  ? options.preferredMode
                  : forceReload
                    ? copy[existingIdx].preferredMode
                    : undefined,
            };
            return copy;
          }
          return [...prev, tab];
        });
        setActiveCenterTab(content.path);
        setScrollRequestNonce((n) => n + 1);
      } catch (err) {
        const msg = String(err);
        setOpenFiles((prev) => {
          const existingIdx = prev.findIndex((f) => f.path === rawPath);
          const nextTab: OpenedFileTab = {
            path: rawPath,
            fileName: fallbackName,
            displayPath: rawPath,
            lineStart,
            lineEnd,
            turnDiff: options?.turnDiff,
            turnIndex: options?.turnIndex,
            preferredMode: options?.preferredMode,
          };
          if (existingIdx >= 0) {
            const copy = [...prev];
            copy[existingIdx] = { ...copy[existingIdx], ...nextTab };
            return copy;
          }
          return [...prev, nextTab];
        });
        setFileErrorByPath((prev) => ({ ...prev, [rawPath]: msg }));
        setActiveCenterTab(rawPath);
        setScrollRequestNonce((n) => n + 1);
      } finally {
        setLoadingFilePath((prev) => (prev === rawPath ? null : prev));
      }
    },
    [],
  );

  const handleCloseFileTab = useCallback((filePath: string) => {
    setOpenFiles((prev) => {
      const idx = prev.findIndex((f) => f.path === filePath);
      const next = prev.filter((f) => f.path !== filePath);
      setActiveCenterTab((cur) => {
        if (cur !== filePath) {
          return cur;
        }
        if (next.length === 0) {
          return "conversation";
        }
        return next[Math.max(0, idx - 1)]?.path ?? "conversation";
      });
      return next;
    });
  }, []);

  const handleRevealFileInFinder = useCallback(
    async (filePath: string) => {
      try {
        await tauriApi.revealWorktree(filePath, false);
      } catch (err) {
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, t],
  );

  const handleSelectTurn = useCallback(
    (turn: TurnOutlineItem) => {
      setActiveBookmarkId(null);
      setActiveAnnotationId(null);
      setActiveCenterTab("conversation");
      setActiveTurnId(turn.id);
      setScrollRequestNonce((n) => n + 1);
      void focusTurnInWindow(turn.id, turn.index);
    },
    [focusTurnInWindow],
  );

  const handleActiveTurnChange = useCallback((turnId: string) => {
    setActiveTurnId(turnId);
  }, []);

  const handleSelectAnnotation = useCallback(
    (annotationId: string) => {
      setActiveBookmarkId(null);
      setActiveAnnotationId(annotationId);
      setCommentScope((prev) => (prev === "bookmarks" ? "turn" : prev));
      setScrollRequestNonce((n) => n + 1);
      const target = annotations.find((a) => a.id === annotationId);
      if (target) {
        const fileRef = parseFileTurnId(target.turn_id);
        if (fileRef) {
          void handleOpenLocalFile(fileRef.path, fileRef.lineStart, fileRef.lineEnd);
        } else {
          setActiveCenterTab("conversation");
          setActiveTurnId(target.turn_id);
        }
      }
    },
    [annotations, handleOpenLocalFile],
  );

  const handleLocateAnnotation = useCallback(
    (annotation: Annotation) => {
      setActiveBookmarkId(null);
      setActiveAnnotationId(annotation.id);
      const fileRef = parseFileTurnId(annotation.turn_id);
      if (fileRef) {
        void handleOpenLocalFile(fileRef.path, fileRef.lineStart, fileRef.lineEnd);
        return;
      }
      setActiveCenterTab("conversation");
      setActiveTurnId(annotation.turn_id);
      const targetIndex = turnIndexById[annotation.turn_id];
      if (targetIndex !== undefined && !document.getElementById(`turn-${annotation.turn_id}`)) {
        void focusTurnInWindow(annotation.turn_id, targetIndex, () => {
          setScrollRequestNonce((n) => n + 1);
        });
      } else {
        setScrollRequestNonce((n) => n + 1);
      }
    },
    [focusTurnInWindow, handleOpenLocalFile, turnIndexById],
  );

  const handleSelectBookmark = useCallback(
    (bookmarkId: string) => {
      setActiveAnnotationId(null);
      setActiveBookmarkId(bookmarkId);
      setCommentScope("bookmarks");
      setScrollRequestNonce((n) => n + 1);
      const target = bookmarks.find((b) => b.id === bookmarkId);
      if (target) {
        const fileRef = parseFileTurnId(target.turn_id);
        if (fileRef) {
          void handleOpenLocalFile(fileRef.path, fileRef.lineStart, fileRef.lineEnd);
        } else {
          setActiveCenterTab("conversation");
          setActiveTurnId(target.turn_id);
        }
      }
    },
    [bookmarks, handleOpenLocalFile],
  );

  const handleLocateBookmark = useCallback(
    (bookmark: Bookmark) => {
      setActiveAnnotationId(null);
      setActiveBookmarkId(bookmark.id);
      const fileRef = parseFileTurnId(bookmark.turn_id);
      if (fileRef) {
        void handleOpenLocalFile(fileRef.path, fileRef.lineStart, fileRef.lineEnd);
        return;
      }
      setActiveCenterTab("conversation");
      setActiveTurnId(bookmark.turn_id);
      const targetIndex = turnIndexById[bookmark.turn_id];
      if (targetIndex !== undefined && !document.getElementById(`turn-${bookmark.turn_id}`)) {
        void focusTurnInWindow(bookmark.turn_id, targetIndex, () => {
          setScrollRequestNonce((n) => n + 1);
        });
      } else {
        setScrollRequestNonce((n) => n + 1);
      }
    },
    [focusTurnInWindow, handleOpenLocalFile, turnIndexById],
  );

  const handleCreateBookmark = useCallback(
    async (anchor: TextAnchor, note: string) => {
      const current = selectedSessionRef.current;
      if (!current) {
        return;
      }
      const bookmark: Bookmark = {
        id: `bm-${createAnnotationId()}`,
        session_id: current.id,
        turn_id: anchor.turn_id,
        quote: anchor.quote,
        prefix: anchor.prefix,
        suffix: anchor.suffix,
        start_offset: anchor.start_offset,
        end_offset: anchor.end_offset,
        note,
        created_at: new Date().toISOString(),
      };
      setBookmarks((prev) => [...prev, bookmark]);
      if (!parseFileTurnId(bookmark.turn_id)) {
        setActiveTurnId(bookmark.turn_id);
      }
      setActiveAnnotationId(null);
      setActiveBookmarkId(bookmark.id);
      try {
        await tauriApi.saveBookmark(bookmark);
        showToast(t("toast.bookmarkSaved"));
      } catch (err) {
        setBookmarks((prev) => prev.filter((item) => item.id !== bookmark.id));
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, t],
  );

  const handleUpdateBookmark = useCallback(
    async (bookmark: Bookmark, newNote: string) => {
      const updated: Bookmark = { ...bookmark, note: newNote };
      setBookmarks((prev) =>
        prev.map((item) => (item.id === bookmark.id ? updated : item)),
      );
      try {
        await tauriApi.saveBookmark(updated);
      } catch (err) {
        setBookmarks((prev) =>
          prev.map((item) => (item.id === bookmark.id ? bookmark : item)),
        );
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, t],
  );

  const handleDeleteBookmark = useCallback(
    async (bookmarkId: string) => {
      const previous = bookmarks;
      setBookmarks((prev) => prev.filter((item) => item.id !== bookmarkId));
      setActiveBookmarkId((prev) => (prev === bookmarkId ? null : prev));
      try {
        await tauriApi.deleteBookmark(bookmarkId);
        showToast(t("toast.bookmarkDeleted"));
      } catch (err) {
        setBookmarks(previous);
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [bookmarks, showToast, t],
  );

  const handleJumpToLatest = useCallback(() => {
    const current = selectedSessionRef.current;
    if (!current) {
      return;
    }
    setActiveBookmarkId(null);
    setActiveAnnotationId(null);
    void loadSessionDetail(current, false);
  }, [loadSessionDetail]);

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

  const handleManualCheckForUpdate = useCallback(async () => {
    setUpdateStatus("checking");
    setUpdateError(null);
    try {
      const res = await tauriApi.checkForUpdate();
      if (!res || typeof res.has_update !== "boolean") {
        setUpdateStatus("idle");
        return;
      }
      setUpdateInfo(res);
      setAppVersion(res.current_version);
      if (res.has_update) {
        setUpdateStatus("available");
      } else {
        setUpdateStatus("up_to_date");
        showToast(t("toast.updateUpToDate", { version: res.current_version }));
      }
    } catch (err) {
      setUpdateStatus("idle");
      showToast(t("toast.updateCheckFailed", { error: String(err) }), "error");
    }
  }, [showToast, t]);

  const handleDownloadUpdate = useCallback(async () => {
    if (!updateInfo || !updateInfo.asset_name || !updateInfo.asset_url) {
      return;
    }
    setUpdateStatus("downloading");
    setUpdateError(null);
    try {
      await tauriApi.downloadUpdate(
        updateInfo.latest_version,
        updateInfo.asset_name,
        updateInfo.asset_url,
        updateInfo.checksums_url,
      );
      setUpdateStatus("ready");
      showToast(t("toast.updateReady", { version: updateInfo.latest_version }));
    } catch (err) {
      setUpdateError(String(err));
      setUpdateStatus("error");
    }
  }, [updateInfo, showToast, t]);

  const handleApplyUpdate = useCallback(async () => {
    try {
      await tauriApi.applyUpdateAndRestart();
    } catch (err) {
      setUpdateError(String(err));
      setUpdateStatus("error");
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [showToast, t]);

  const handleCopyUpdateCommand = useCallback(async () => {
    if (!updateInfo?.install_command) {
      return;
    }
    try {
      await tauriApi.copyToClipboard(updateInfo.install_command);
    } catch {
      try {
        await navigator.clipboard?.writeText(updateInfo.install_command);
      } catch {
        // Ignore clipboard permission errors in test environments.
      }
    }
    showToast(t("toast.updateCommandCopied"));
  }, [updateInfo, showToast, t]);

  const handleRunUpdateInTerminal = useCallback(async () => {
    try {
      await tauriApi.runUpdateInTerminal();
    } catch (err) {
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [showToast, t]);

  const handleOpenReleaseUrl = useCallback(async () => {
    if (!updateInfo?.release_url) {
      return;
    }
    try {
      await tauriApi.openReleaseUrl(updateInfo.release_url);
    } catch (err) {
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [updateInfo, showToast, t]);

  const handleOpenGitHubRepo = useCallback(async () => {
    try {
      await tauriApi.openReleaseUrl("https://github.com/wenzhang1/notefork");
    } catch (err) {
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [showToast, t]);

  manualCheckUpdateRef.current = () => {
    void handleManualCheckForUpdate();
  };

  const handleCreateAnnotation = useCallback(
    async (anchor: TextAnchor, body: string) => {
      const current = selectedSessionRef.current;
      if (!current) {
        return;
      }
      const ann: Annotation = {
        id: createAnnotationId(),
        session_id: current.id,
        turn_id: anchor.turn_id,
        quote: anchor.quote,
        prefix: anchor.prefix,
        suffix: anchor.suffix,
        start_offset: anchor.start_offset,
        end_offset: anchor.end_offset,
        body,
        status: "draft",
        batch_id: null,
        created_at: new Date().toISOString(),
        sent_at: null,
      };
      setAnnotations((prev) => [...prev, ann]);
      if (!parseFileTurnId(ann.turn_id)) {
        setActiveTurnId(ann.turn_id);
      }
      setActiveAnnotationId(ann.id);
      setCommentScope((prev) => (prev === "bookmarks" ? "turn" : prev));
      try {
        await tauriApi.saveAnnotation(ann);
      } catch (err) {
        setAnnotations((prev) => prev.filter((item) => item.id !== ann.id));
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, t],
  );

  const handleUpdateAnnotation = useCallback(
    async (ann: Annotation, newBody: string) => {
      const updated: Annotation = { ...ann, body: newBody };
      setAnnotations((prev) =>
        prev.map((item) => (item.id === ann.id ? updated : item)),
      );
      try {
        await tauriApi.saveAnnotation(updated);
      } catch (err) {
        setAnnotations((prev) =>
          prev.map((item) => (item.id === ann.id ? ann : item)),
        );
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, t],
  );

  const handleDeleteAnnotation = useCallback(
    async (annotationId: string) => {
      const snapshot = annotations;
      setAnnotations((prev) => prev.filter((item) => item.id !== annotationId));
      setUncheckedDraftIds((prev) => {
        if (!prev.has(annotationId)) {
          return prev;
        }
        const next = new Set(prev);
        next.delete(annotationId);
        return next;
      });
      if (activeAnnotationId === annotationId) {
        setActiveAnnotationId(null);
      }
      try {
        await tauriApi.deleteAnnotation(annotationId);
      } catch (err) {
        setAnnotations(snapshot);
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [annotations, activeAnnotationId, showToast, t],
  );

  const handleRequeueAnnotation = useCallback(
    async (ann: Annotation) => {
      const updated: Annotation = {
        ...ann,
        status: "draft",
        batch_id: null,
        sent_at: null,
      };
      setAnnotations((prev) =>
        prev.map((item) => (item.id === ann.id ? updated : item)),
      );
      setUncheckedDraftIds((prev) => {
        if (!prev.has(ann.id)) {
          return prev;
        }
        const next = new Set(prev);
        next.delete(ann.id);
        return next;
      });
      if (!parseFileTurnId(ann.turn_id)) {
        setActiveTurnId(ann.turn_id);
      }
      setActiveAnnotationId(ann.id);
      try {
        await tauriApi.saveAnnotation(updated);
        showToast(t("toast.movedToDraft"));
      } catch (err) {
        setAnnotations((prev) =>
          prev.map((item) => (item.id === ann.id ? ann : item)),
        );
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, t],
  );

  const buildFormattedFeedback = useCallback(
    (note: string) => {
      const template =
        lang === "zh"
          ? preferences.feedback_template_zh
          : preferences.feedback_template_en;
      return formatFeedbackPrompt(
        selectedScopedDraftAnnotations,
        turnIndexById,
        note,
        template,
        lang,
      );
    },
    [lang, preferences, selectedScopedDraftAnnotations, turnIndexById],
  );

  const handleCopyOnly = useCallback(
    async (note: string) => {
      const formatted = buildFormattedFeedback(note);
      try {
        await tauriApi.copyToClipboard(formatted);
      } catch {
        try {
          await navigator.clipboard?.writeText(formatted);
        } catch {
          // Ignore clipboard permission errors in non-browser/test environments.
        }
      }
      setMismatchPending(false);
      showToast(t("toast.feedbackCopied"));
    },
    [buildFormattedFeedback, showToast, t],
  );

  const handleCopySessionId = useCallback(
    async (sessionId: string) => {
      try {
        await tauriApi.copyToClipboard(sessionId);
      } catch {
        try {
          await navigator.clipboard?.writeText(sessionId);
        } catch {
          // Ignore clipboard permission errors in non-browser/test environments.
        }
      }
      showToast(t("toast.sessionIdCopied", { id: sessionId }));
    },
    [showToast, t],
  );

  const dispatchDrafts = useCallback(
    async (forcePaste: boolean, note: string) => {
      if (!selectedSession) {
        return;
      }
      const { targetAppName, matchesSummonedHarness } = resolveDispatchTarget(
        selectedSession,
        overlayContext,
        preferences.default_terminal,
      );
      const summonedId = overlayContext?.summoned_session_id;
      const isGuiChatHarness =
        selectedSession.harness === "antigravity" ||
        selectedSession.harness === "cursor" ||
        isGuiChatHost(overlayContext?.summoned_app);
      if (
        !forcePaste &&
        matchesSummonedHarness &&
        ((summonedId && selectedSession.id !== summonedId) ||
          (!summonedId && !isGuiChatHarness))
      ) {
        setMismatchPending(true);
        return;
      }

      const formatted = buildFormattedFeedback(note);
      const draftIds = selectedScopedDraftAnnotations.map((ann) => ann.id);
      setIsSending(true);
      try {
        const result = await tauriApi.dispatchFeedback(
          selectedSession.id,
          draftIds,
          formatted,
          autoEnter,
          forcePaste,
          selectedSession.harness,
        );

        if (result.status === "accessibility_missing") {
          setMismatchPending(false);
          setAccessibilityMissing(true);
          if (!result.copied_to_clipboard) {
            showToast(result.message, "error");
          }
          return;
        }
        if (result.status === "session_mismatch") {
          setMismatchPending(true);
          return;
        }
        if (result.status === "copied_only") {
          setMismatchPending(false);
          if (result.copied_to_clipboard) {
            showToast(t("toast.feedbackCopied"));
          } else {
            showToast(result.message, "error");
          }
          return;
        }

        // "sent": mark dispatched draft comments as sent and clear extra note
        const sentSet = new Set(draftIds);
        const now = new Date().toISOString();
        setAnnotations((prev) =>
          prev.map((item) =>
            sentSet.has(item.id)
              ? {
                  ...item,
                  status: "sent",
                  batch_id: result.batch_id,
                  sent_at: now,
                }
              : item,
          ),
        );
        setUncheckedDraftIds((prev) => {
          if (prev.size === 0) {
            return prev;
          }
          const next = new Set(prev);
          for (const id of draftIds) {
            next.delete(id);
          }
          return next;
        });
        setClearNoteNonce((n) => n + 1);
        setMismatchPending(false);
        setAccessibilityMissing(false);
        setActiveAnnotationId(null);
        showToast(
          t("toast.feedbackSent", {
            app: result.target_app ?? targetAppName ?? "app",
          }),
        );
      } catch (err) {
        showToast(t("toast.error", { error: String(err) }), "error");
      } finally {
        setIsSending(false);
      }
    },
    [
      selectedSession,
      overlayContext,
      preferences.default_terminal,
      buildFormattedFeedback,
      selectedScopedDraftAnnotations,
      autoEnter,
      showToast,
      t,
    ],
  );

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

  const handleOpenWorktrees = useCallback(() => {
    setWorktreesOpen(true);
    onOpenWorktrees?.();
  }, [onOpenWorktrees]);

  const handleOpenSettings = useCallback(() => {
    setSettingsOpen(true);
    onOpenSettings?.();
  }, [onOpenSettings]);

  const handleOpenAccessibilitySettings = useCallback(async () => {
    try {
      await tauriApi.openAccessibilitySettings();
    } catch (err) {
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [showToast, t]);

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
    [showToast, syncSelectedSession, t],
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
  }, [syncSelectedSession]);

  const handleSettingsSaved = useCallback(
    (next: UserPreferences) => {
      setPreferences(next);
      setLang(normalizeLang(next.language));
      setAutoEnter(Boolean(next.auto_enter));
      setSettingsOpen(false);
      showToast(t("toast.settingsSaved"));
    },
    [setLang, showToast, t],
  );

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
    [refreshPendingLinks, showToast, syncSelectedSession, t],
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
    [branchEdges, fetchSessionPage, sessions, showToast, t],
  );

  const handlePendingLinkDismissed = useCallback(async () => {
    await refreshPendingLinks();
  }, [refreshPendingLinks]);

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
  }, []);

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
  }, []);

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

      {/* Task 9 modals */}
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
