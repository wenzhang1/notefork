import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type Dispatch,
  type MutableRefObject,
  type RefObject,
  type SetStateAction,
} from "react";
import type { HarnessFilter } from "../components/TopBar";
import type { I18nKey } from "../i18n";
import { tauriApi } from "../lib/tauriApi";
import type {
  SessionDetail,
  SessionSummary,
  SessionWindow,
  Turn,
  TurnOutlineItem,
  TurnStepsPayload,
} from "../types/domain";

export const SESSION_PAGE_SIZE = 10;
export const TURN_WINDOW_SIZE = 15;

interface UseSessionFeedOptions {
  scrollContainerRef: RefObject<HTMLDivElement | null>;
  showToast: (text: string, tone?: "info" | "error") => void;
  tRef: MutableRefObject<
    (key: I18nKey, vars?: Record<string, string | number>) => string
  >;
  setActiveTurnId: Dispatch<SetStateAction<string | null>>;
  setScrollRequestNonce: Dispatch<SetStateAction<number>>;
}

export function useSessionFeed({
  scrollContainerRef,
  showToast,
  tRef,
  setActiveTurnId,
  setScrollRequestNonce,
}: UseSessionFeedOptions) {
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [totalSessions, setTotalSessions] = useState<number>(0);
  const [hasMoreSessions, setHasMoreSessions] = useState<boolean>(false);
  const [isLoadingMoreSessions, setIsLoadingMoreSessions] = useState<boolean>(false);
  const [sessionSearch, setSessionSearch] = useState<string>("");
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

  selectedSessionRef.current = selectedSession;
  harnessFilterRef.current = harnessFilter;
  sessionSearchRef.current = sessionSearch;
  sessionsCountRef.current = sessions.length;
  windowStartRef.current = windowStart;
  windowEndRef.current = windowEnd;
  hasEarlierTurnsRef.current = hasEarlierTurns;
  hasLaterTurnsRef.current = hasLaterTurns;
  isLoadingTurnWindowRef.current = isLoadingTurnWindow;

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

  const syncSelectedSession = useCallback((freshSessions: SessionSummary[]) => {
    setSelectedSession((prev) => {
      if (!prev) {
        return prev;
      }
      return freshSessions.find((s) => s.id === prev.id) ?? prev;
    });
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
    [fetchSessionWindow, scrollContainerRef, setActiveTurnId, setScrollRequestNonce, showToast, tRef],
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
  }, [loadSessionDetail, showToast, tRef]);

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
  }, [fetchSessionWindow, scrollContainerRef]);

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

  const handleLoadTurnSteps = useCallback(
    async (turnId: string) => {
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
    },
    [showToast, tRef],
  );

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
    [fetchSessionWindow, showToast, tRef],
  );

  return {
    sessions,
    setSessions,
    totalSessions,
    setTotalSessions,
    hasMoreSessions,
    setHasMoreSessions,
    isLoadingMoreSessions,
    sessionSearch,
    setSessionSearch,
    harnessFilter,
    setHarnessFilter,
    selectedSession,
    setSelectedSession,
    selectedSessionRef,
    harnessFilterRef,
    sessionSearchRef,
    sessionsCountRef,
    sessionDetail,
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
  };
}
