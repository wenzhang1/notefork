import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useI18n, normalizeLang } from "./i18n";
import { BranchModal } from "./components/BranchModal";
import { BranchTree } from "./components/BranchTree";
import { DraftCommentsSidebar } from "./components/DraftCommentsSidebar";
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
import { sortDraftAnnotations } from "./lib/formatters";
import { tauriApi } from "./lib/tauriApi";
import type {
  Annotation,
  BranchEdge,
  BranchLaunchResult,
  OverlayContext,
  PendingLink,
  SessionDetail,
  SessionSummary,
  Turn,
  UserPreferences,
} from "./types/domain";

const DEFAULT_PREFERENCES: UserPreferences = {
  language: "en",
  hotkey: "Option+Space",
  auto_enter: false,
  feedback_template_en: DEFAULT_FEEDBACK_TEMPLATE_EN,
  feedback_template_zh: DEFAULT_FEEDBACK_TEMPLATE_ZH,
  hide_dock_icon: true,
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

export function App({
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
  const [isLoadingDetail, setIsLoadingDetail] = useState<boolean>(false);
  const [annotations, setAnnotations] = useState<Annotation[]>([]);
  const [preferences, setPreferences] = useState<UserPreferences>(DEFAULT_PREFERENCES);
  const [overlayContext, setOverlayContext] = useState<OverlayContext | null>(null);

  const [activeTurnId, setActiveTurnId] = useState<string | null>(null);
  const [activeAnnotationId, setActiveAnnotationId] = useState<string | null>(null);
  const [scrollRequestNonce, setScrollRequestNonce] = useState(0);
  const [clearNoteNonce, setClearNoteNonce] = useState(0);
  const [autoEnter, setAutoEnter] = useState(false);

  const [mismatchPending, setMismatchPending] = useState(false);
  const [accessibilityMissing, setAccessibilityMissing] = useState(false);
  const [isSending, setIsSending] = useState(false);
  const [returningSessionId, setReturningSessionId] = useState<string | null>(null);
  const [commentPopoverOpen, setCommentPopoverOpen] = useState(false);
  const [toast, setToast] = useState<ToastMessage | null>(null);

  // Task 9 modal/banner state
  const [branchTargetTurn, setBranchTargetTurn] = useState<Turn | null>(null);
  const [worktreesOpen, setWorktreesOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [latestCandidateSessionId, setLatestCandidateSessionId] = useState<string | null>(
    null,
  );

  const scrollContainerRef = useRef<HTMLDivElement | null>(null);
  const selectedSessionRef = useRef<SessionSummary | null>(null);
  const harnessFilterRef = useRef<HarnessFilter>("all");
  const sessionSearchRef = useRef<string>("");
  const sessionsCountRef = useRef<number>(0);
  const toastTimerRef = useRef<number | null>(null);
  const popoverOpenRef = useRef(false);
  const tRef = useRef(t);

  selectedSessionRef.current = selectedSession;
  harnessFilterRef.current = harnessFilter;
  sessionSearchRef.current = sessionSearch;
  sessionsCountRef.current = sessions.length;
  popoverOpenRef.current = commentPopoverOpen;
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

  const loadSessionDetail = useCallback(
    async (session: SessionSummary, preserveScroll: boolean) => {
      const savedScrollTop = preserveScroll
        ? scrollContainerRef.current?.scrollTop ?? null
        : null;
      let loadingTimer: number | null = null;
      if (!preserveScroll) {
        loadingTimer = window.setTimeout(() => {
          if (selectedSessionRef.current?.id === session.id) {
            setIsLoadingDetail(true);
          }
        }, 150);
      }
      try {
        const detail = await tauriApi.getSessionDetail(
          session.harness,
          session.file_path,
        );
        if (selectedSessionRef.current?.id !== session.id) {
          return;
        }
        setSessionDetail(detail);
        if (preserveScroll && savedScrollTop !== null) {
          requestAnimationFrame(() => {
            if (scrollContainerRef.current) {
              scrollContainerRef.current.scrollTop = savedScrollTop;
            }
          });
        } else if (detail.turns.length > 0) {
          setActiveTurnId(detail.turns[0].id);
        }
      } catch (err) {
        showToast(tRef.current("toast.error", { error: String(err) }), "error");
      } finally {
        if (loadingTimer !== null) {
          window.clearTimeout(loadingTimer);
        }
        if (!preserveScroll && selectedSessionRef.current?.id === session.id) {
          setIsLoadingDetail(false);
        }
      }
    },
    [showToast],
  );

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
      setOverlayContext(loadedCtx);

      const initial = pickInitialSession(loadedSessions, loadedCtx);
      if (initial) {
        setSelectedSession(initial);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [setLang, fetchSessionPage]);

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
      setIsLoadingDetail(false);
      return;
    }
    setMismatchPending(false);
    setAccessibilityMissing(false);
    setActiveAnnotationId(null);
    void loadSessionDetail(selectedSessionRefForLoad, false);
    void loadSessionAnnotations(selectedSessionRefForLoad.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedSessionId, loadSessionDetail, loadSessionAnnotations]);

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
        try {
          const limit = Math.max(SESSION_PAGE_SIZE, sessionsCountRef.current);
          const [freshPage, freshEdges, freshLinks] = await Promise.all([
            fetchSessionPage(
              harnessFilterRef.current,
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
          const freshSessions = freshPage.sessions;
          setSessions(freshSessions);
          setTotalSessions(freshPage.total);
          setHasMoreSessions(freshPage.has_more);
          setBranchEdges(freshEdges);
          setPendingLinks(freshLinks);
          if (ctx.summoned_session_id && !popoverOpenRef.current) {
            const match = freshSessions.find(
              (s) => s.id === ctx.summoned_session_id,
            );
            if (match) {
              setSelectedSession(match);
            } else {
              syncSelectedSession(freshSessions);
            }
          } else {
            syncSelectedSession(freshSessions);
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
    };

    void register();

    return () => {
      active = false;
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, [loadSessionDetail, refreshPendingLinks, syncSelectedSession]);

  // Global Esc handling: close active popover/modal first, else hide overlay
  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) {
        return;
      }
      if (event.key !== "Escape" || event.defaultPrevented) {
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
    mismatchPending,
    commentPopoverOpen,
  ]);

  const filteredSessions = useMemo(() => {
    if (harnessFilter === "all") {
      return sessions;
    }
    return sessions.filter((s) => s.harness === harnessFilter);
  }, [sessions, harnessFilter]);

  const turns = useMemo(() => sessionDetail?.turns ?? [], [sessionDetail]);

  const turnIndexById = useMemo(() => {
    const map: Record<string, number> = {};
    for (const turn of turns) {
      map[turn.id] = turn.index;
    }
    return map;
  }, [turns]);

  const draftAnnotations = useMemo(
    () =>
      sortDraftAnnotations(
        annotations.filter((ann) => ann.status === "draft"),
        turnIndexById,
      ),
    [annotations, turnIndexById],
  );

  const sentCount = useMemo(
    () => annotations.filter((ann) => ann.status === "sent").length,
    [annotations],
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

  const handleSelectTurn = useCallback((turn: Turn) => {
    setActiveTurnId(turn.id);
    const el = document.getElementById(`turn-${turn.id}`);
    el?.scrollIntoView?.({ behavior: "smooth", block: "start" });
  }, []);

  const handleSelectAnnotation = useCallback(
    (annotationId: string) => {
      setActiveAnnotationId(annotationId);
      setScrollRequestNonce((n) => n + 1);
      const target = annotations.find((a) => a.id === annotationId);
      if (target) {
        setActiveTurnId(target.turn_id);
      }
    },
    [annotations],
  );

  const handleLocateAnnotation = useCallback((annotation: Annotation) => {
    setActiveTurnId(annotation.turn_id);
    setActiveAnnotationId(annotation.id);
    setScrollRequestNonce((n) => n + 1);
  }, []);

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
      setActiveAnnotationId(ann.id);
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

  const buildFormattedFeedback = useCallback(
    (note: string) => {
      const template =
        lang === "zh"
          ? preferences.feedback_template_zh
          : preferences.feedback_template_en;
      return formatFeedbackPrompt(
        draftAnnotations,
        turnIndexById,
        note,
        template,
        lang,
      );
    },
    [lang, preferences, draftAnnotations, turnIndexById],
  );

  const handleCopyOnly = useCallback(
    async (note: string) => {
      const formatted = buildFormattedFeedback(note);
      try {
        await navigator.clipboard?.writeText(formatted);
      } catch {
        // Ignore clipboard permission errors in non-browser/test environments.
      }
      setMismatchPending(false);
      showToast(t("toast.feedbackCopied"));
    },
    [buildFormattedFeedback, showToast, t],
  );

  const dispatchDrafts = useCallback(
    async (forcePaste: boolean, note: string) => {
      if (!selectedSession) {
        return;
      }
      const summonedId = overlayContext?.summoned_session_id;
      const hasSummonedApp = Boolean(overlayContext?.summoned_app);
      if (
        !forcePaste &&
        ((summonedId && selectedSession.id !== summonedId) ||
          (!summonedId && hasSummonedApp))
      ) {
        setMismatchPending(true);
        return;
      }

      const formatted = buildFormattedFeedback(note);
      const draftIds = draftAnnotations.map((ann) => ann.id);
      setIsSending(true);
      try {
        const result = await tauriApi.dispatchFeedback(
          selectedSession.id,
          draftIds,
          formatted,
          autoEnter,
          forcePaste,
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
        setClearNoteNonce((n) => n + 1);
        setMismatchPending(false);
        setAccessibilityMissing(false);
        setActiveAnnotationId(null);
        showToast(
          t("toast.feedbackSent", {
            app: result.target_app ?? overlayContext?.summoned_app?.name ?? "app",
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
      buildFormattedFeedback,
      draftAnnotations,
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
        );
        if (result.already_running) {
          showToast(
            result.message ||
              t("toast.alreadyRunning", { app: result.activated_app }),
          );
        } else if (result.message) {
          const isClipboardFailure =
            session.harness === "antigravity" && !result.copied_identifier;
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
      showToast(t("toast.branchLinked", { label: pending.label }));
    },
    [refreshPendingLinks, showToast, syncSelectedSession, t],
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

  const handleDismissAccessibilityStable = useCallback(() => {
    setAccessibilityMissing(false);
  }, []);

  return (
    <div className="nf-shell flex h-full w-full flex-col overflow-hidden rounded-xl border nf-border shadow-2xl">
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
        overlayContext={overlayContext}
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
        <aside className="nf-sidebar flex w-[256px] shrink-0 flex-col overflow-hidden border-r nf-border">
          <BranchTree
            sessions={sessions}
            branchEdges={branchEdges}
            selectedSession={selectedSession}
            onSelectSession={handleSelectSession}
            onReturnToBranch={handleReturnToBranchStable}
            returningSessionId={returningSessionId}
          />
          <TurnOutline
            turns={turns}
            activeTurnId={activeTurnId}
            commentCountsByTurn={commentCountsByTurn}
            onSelectTurn={handleSelectTurn}
          />
        </aside>

        {/* Center column: Markdown Reader */}
        <MarkdownReader
          session={selectedSession}
          turns={turns}
          annotations={annotations}
          activeAnnotationId={activeAnnotationId}
          scrollRequestNonce={scrollRequestNonce}
          isLoading={isLoadingDetail}
          onCreateAnnotation={handleCreateAnnotationStable}
          onSelectAnnotation={handleSelectAnnotation}
          onOpenBranchModal={handleOpenBranch}
          onPopoverOpenChange={setCommentPopoverOpen}
          scrollContainerRef={scrollContainerRef}
        />

        {/* Right column: Draft Comments Sidebar */}
        <DraftCommentsSidebar
          annotations={draftAnnotations}
          sentCount={sentCount}
          turnIndexById={turnIndexById}
          activeAnnotationId={activeAnnotationId}
          clearNoteNonce={clearNoteNonce}
          autoEnter={autoEnter}
          onAutoEnterChange={setAutoEnter}
          overlayContext={overlayContext}
          selectedSession={selectedSession}
          mismatchPending={mismatchPending}
          accessibilityMissing={accessibilityMissing}
          isSending={isSending}
          onLocate={handleLocateAnnotation}
          onUpdateAnnotation={handleUpdateAnnotationStable}
          onDeleteAnnotation={handleDeleteAnnotationStable}
          onSend={handleSendStable}
          onCopyOnly={handleCopyOnlyStable}
          onPasteAnyway={handlePasteAnywayStable}
          onCancelMismatch={handleCancelMismatchStable}
          onOpenAccessibilitySettings={handleOpenAccessibilityStable}
          onDismissAccessibility={handleDismissAccessibilityStable}
        />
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
            sessionDetail,
            draftAnnotations,
            onClose: () => setBranchTargetTurn(null),
            onLaunched: handleBranchLaunched,
          })
        ) : (
          <BranchModal
            targetTurn={branchTargetTurn}
            session={selectedSession}
            sessionDetail={sessionDetail}
            draftAnnotations={draftAnnotations}
            feedbackTemplate={
              lang === "zh"
                ? preferences.feedback_template_zh
                : preferences.feedback_template_en
            }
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
            onSaved={handleSettingsSaved}
            onClose={() => setSettingsOpen(false)}
          />
        ))}
    </div>
  );
}

export default App;
