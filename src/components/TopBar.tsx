import { memo, useEffect, useMemo, useRef, useState } from "react";
import { useI18n } from "../i18n";
import {
  computeCachePercent,
  formatTokens,
  harnessDotClass,
  harnessShortLabel,
} from "../lib/formatters";
import type { HarnessKind, OverlayContext, SessionSummary } from "../types/domain";

export type HarnessFilter = "all" | HarnessKind;

export interface TopBarProps {
  harnessFilter: HarnessFilter;
  onHarnessFilterChange: (filter: HarnessFilter) => void;
  sessions: SessionSummary[];
  totalSessions?: number;
  hasMoreSessions?: boolean;
  isLoadingMoreSessions?: boolean;
  onLoadMoreSessions?: () => void;
  onSearchChange?: (query: string) => void;
  selectedSession: SessionSummary | null;
  onSelectSession: (session: SessionSummary) => void;
  onCopySessionId?: (sessionId: string) => void;
  lockedSessionId?: string | null;
  onToggleLockSession?: (session: SessionSummary) => void;
  windowDraggable?: boolean;
  onStartDrag?: () => void;
  overlayContext: OverlayContext | null;
  onToggleLang: () => void;
  onOpenWorktrees: () => void;
  onOpenSettings: () => void;
  onHideOverlay: () => void;
}

const FILTER_OPTIONS: HarnessFilter[] = [
  "all",
  "claude",
  "codex",
  "antigravity",
  "cursor",
];

export const TopBar = memo(function TopBar({
  harnessFilter,
  onHarnessFilterChange,
  sessions,
  totalSessions,
  hasMoreSessions = false,
  isLoadingMoreSessions = false,
  onLoadMoreSessions,
  onSearchChange,
  selectedSession,
  onSelectSession,
  onCopySessionId,
  lockedSessionId = null,
  onToggleLockSession,
  windowDraggable = true,
  onStartDrag,
  overlayContext,
  onToggleLang,
  onOpenWorktrees,
  onOpenSettings,
  onHideOverlay,
}: TopBarProps) {
  const { lang, t } = useI18n();
  const [pickerOpen, setPickerOpen] = useState(false);
  const [search, setSearch] = useState("");
  const pickerRef = useRef<HTMLDivElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!pickerOpen) {
      return;
    }
    searchInputRef.current?.focus();
    const handlePointerDown = (event: MouseEvent) => {
      if (pickerRef.current && !pickerRef.current.contains(event.target as Node)) {
        setPickerOpen(false);
      }
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) {
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setPickerOpen(false);
      }
    };
    window.addEventListener("mousedown", handlePointerDown);
    window.addEventListener("keydown", handleKeyDown, true);
    return () => {
      window.removeEventListener("mousedown", handlePointerDown);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [pickerOpen]);

  useEffect(() => {
    if (!onSearchChange) {
      return;
    }
    const timer = window.setTimeout(() => {
      onSearchChange(search.trim());
    }, 180);
    return () => window.clearTimeout(timer);
  }, [search, onSearchChange]);

  const filteredSessions = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (q.length === 0 || onSearchChange) {
      return sessions;
    }
    return sessions.filter((s) => {
      return (
        s.title.toLowerCase().includes(q) ||
        (s.branch_label ?? "").toLowerCase().includes(q) ||
        s.cwd.toLowerCase().includes(q) ||
        s.id.toLowerCase().includes(q)
      );
    });
  }, [sessions, search, onSearchChange]);

  const filterLabel = (filter: HarnessFilter) => {
    switch (filter) {
      case "all":
        return t("topBar.filter.all");
      case "claude":
        return t("topBar.filter.claude");
      case "codex":
        return t("topBar.filter.codex");
      case "antigravity":
        return t("topBar.filter.antigravity");
      case "cursor":
        return t("topBar.filter.cursor");
    }
  };

  const isCurrentLocked = Boolean(
    selectedSession && lockedSessionId && selectedSession.id === lockedSessionId,
  );

  return (
    <header
      data-testid="topbar-header"
      data-draggable={windowDraggable ? "true" : "false"}
      onMouseDown={(e) => {
        if (!windowDraggable || !onStartDrag || e.button !== 0) {
          return;
        }
        const target = e.target as HTMLElement | null;
        if (
          target?.closest(
            'button, input, select, textarea, a, [role="button"], [data-no-drag="true"]',
          )
        ) {
          return;
        }
        onStartDrag();
      }}
      className={`flex h-12 shrink-0 items-center gap-3 border-b nf-border px-3.5 select-none ${
        windowDraggable ? "cursor-grab active:cursor-grabbing" : ""
      }`}
    >
      {/* Session picker / search (with harness filter switch inside dropdown) */}
      <div ref={pickerRef} className="relative flex min-w-0 flex-1 max-w-lg items-center gap-1.5">
        <button
          type="button"
          onClick={() => {
            setPickerOpen((prev) => !prev);
            setSearch("");
          }}
          aria-expanded={pickerOpen}
          className="flex min-w-0 flex-1 items-center gap-2 rounded-lg border nf-border bg-white/70 px-2.5 py-1 text-left text-xs transition-colors hover:bg-white dark:bg-neutral-800/60 dark:hover:bg-neutral-800"
        >
          {selectedSession ? (
            <>
              <span
                className={`h-2 w-2 shrink-0 rounded-full ${harnessDotClass(selectedSession.harness)}`}
              />
              <span className="truncate font-medium text-neutral-900 dark:text-neutral-100">
                {selectedSession.title || selectedSession.id}
              </span>
              <span className="shrink-0 text-[10px] text-neutral-400">
                {harnessShortLabel(selectedSession.harness)}
              </span>
              {selectedSession.branch_label && (
                <span className="shrink-0 rounded bg-black/[0.06] px-1.5 py-0.5 text-[10px] font-medium text-neutral-600 dark:bg-white/[0.1] dark:text-neutral-300">
                  {selectedSession.branch_label}
                </span>
              )}
            </>
          ) : (
            <span className="truncate text-neutral-500">
              {t("topBar.sessionPlaceholder")}
            </span>
          )}
          <span className="ml-auto shrink-0 text-[10px] text-neutral-400">▾</span>
        </button>

        {selectedSession && onToggleLockSession && (
          <button
            type="button"
            data-testid="toggle-lock-session"
            aria-pressed={isCurrentLocked}
            aria-label={
              isCurrentLocked
                ? t("topBar.unlockSession")
                : t("topBar.lockSession")
            }
            title={
              isCurrentLocked
                ? t("topBar.unlockSession")
                : t("topBar.lockSession")
            }
            onClick={() => onToggleLockSession(selectedSession)}
            className={`shrink-0 rounded-lg border px-2 py-1 text-[11px] font-medium transition-colors ${
              isCurrentLocked
                ? "border-amber-400/70 bg-amber-500/15 text-amber-800 hover:bg-amber-500/25 dark:text-amber-300"
                : "nf-border bg-white/70 text-neutral-500 hover:bg-white hover:text-neutral-900 dark:bg-neutral-800/60 dark:text-neutral-400 dark:hover:bg-neutral-800 dark:hover:text-neutral-100"
            }`}
          >
            {isCurrentLocked ? "🔒" : "🔓"}
          </button>
        )}

        {selectedSession && onCopySessionId && (
          <button
            type="button"
            data-testid="copy-current-session-id"
            aria-label={t("topBar.copySessionId")}
            title={`${t("topBar.copySessionId")}: ${selectedSession.id}`}
            onClick={() => onCopySessionId(selectedSession.id)}
            className="shrink-0 rounded-lg border nf-border bg-white/70 px-2 py-1 font-mono text-[10.5px] font-medium text-neutral-600 transition-colors hover:bg-white hover:text-neutral-900 dark:bg-neutral-800/60 dark:text-neutral-300 dark:hover:bg-neutral-800 dark:hover:text-neutral-50"
          >
            ID
          </button>
        )}

        {pickerOpen && (
          <div className="absolute left-0 right-0 top-[calc(100%+6px)] z-50 overflow-hidden rounded-xl border nf-border bg-white shadow-xl dark:bg-neutral-900">
            <div className="space-y-2 border-b nf-border p-2">
              <div
                role="group"
                aria-label="Harness filter"
                className="grid grid-cols-5 gap-0.5 rounded-lg bg-black/[0.045] p-0.5 dark:bg-white/[0.06]"
              >
                {FILTER_OPTIONS.map((filter) => {
                  const active = harnessFilter === filter;
                  return (
                    <button
                      key={filter}
                      type="button"
                      aria-pressed={active}
                      onClick={() => onHarnessFilterChange(filter)}
                      className={`rounded-md px-2 py-1 text-center text-xs font-medium transition-colors ${
                        active
                          ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700/90 dark:text-neutral-50"
                          : "text-neutral-600 hover:text-neutral-900 dark:text-neutral-400 dark:hover:text-neutral-100"
                      }`}
                    >
                      {filterLabel(filter)}
                    </button>
                  );
                })}
              </div>
              <input
                ref={searchInputRef}
                type="search"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder={t("topBar.searchSessions")}
                className="w-full rounded-md border nf-border bg-neutral-50 px-2.5 py-1.5 text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800"
              />
            </div>
            <div
              data-testid="session-picker-list"
              onScroll={(e) => {
                if (!hasMoreSessions || isLoadingMoreSessions || !onLoadMoreSessions) {
                  return;
                }
                const el = e.currentTarget;
                if (el.scrollTop + el.clientHeight >= el.scrollHeight - 36) {
                  onLoadMoreSessions();
                }
              }}
              className="nf-scroll max-h-72 overflow-y-auto py-1"
            >
              {filteredSessions.length === 0 ? (
                <div className="px-3 py-4 text-center text-xs text-neutral-500">
                  {t("topBar.noSessions")}
                </div>
              ) : (
                <>
                  {filteredSessions.map((session) => {
                    const isSelected = selectedSession?.id === session.id;
                    const cachePct = computeCachePercent(
                      session.last_context_tokens,
                      session.last_cache_read_tokens,
                    );
                    return (
                      <div
                        key={session.id}
                        className={`group/item flex w-full items-start gap-1 pr-2 transition-colors ${
                          isSelected
                            ? "bg-blue-500/10 text-neutral-900 dark:text-neutral-50"
                            : "hover:bg-black/[0.04] dark:hover:bg-white/[0.05]"
                        }`}
                      >
                        <button
                          type="button"
                          onClick={() => {
                            onSelectSession(session);
                            setPickerOpen(false);
                          }}
                          className="flex min-w-0 flex-1 items-start gap-2 px-3 py-2 text-left text-xs"
                        >
                          <span
                            className={`mt-1 h-2 w-2 shrink-0 rounded-full ${harnessDotClass(session.harness)}`}
                          />
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1.5">
                              <span className="truncate font-medium">
                                {session.title || session.id}
                              </span>
                              <span className="shrink-0 text-[10px] text-neutral-400">
                                {harnessShortLabel(session.harness)}
                              </span>
                              {session.branch_label && (
                                <span className="shrink-0 rounded bg-black/[0.06] px-1 py-0.5 text-[10px] text-neutral-600 dark:bg-white/[0.1] dark:text-neutral-300">
                                  {session.branch_label}
                                </span>
                              )}
                            </div>
                            <div className="mt-0.5 flex items-center gap-2 truncate text-[10.5px] text-neutral-500">
                              <span className="truncate">{session.cwd}</span>
                              {session.last_context_tokens !== null && (
                                <span className="shrink-0">
                                  {cachePct !== null
                                    ? `${formatTokens(session.last_context_tokens)} ctx · ${cachePct}%`
                                    : `${formatTokens(session.last_context_tokens)} ctx`}
                                </span>
                              )}
                            </div>
                          </div>
                        </button>
                        {onToggleLockSession && (
                          <button
                            type="button"
                            data-testid={`lock-session-${session.id}`}
                            aria-pressed={lockedSessionId === session.id}
                            aria-label={
                              lockedSessionId === session.id
                                ? t("topBar.unlockSession")
                                : t("topBar.lockSession")
                            }
                            title={
                              lockedSessionId === session.id
                                ? t("topBar.unlockSession")
                                : t("topBar.lockSession")
                            }
                            onClick={(e) => {
                              e.stopPropagation();
                              onToggleLockSession(session);
                            }}
                            className={`mt-2 shrink-0 rounded px-1 py-0.5 text-[10px] leading-none transition-opacity ${
                              lockedSessionId === session.id
                                ? "bg-amber-500/15 text-amber-700 opacity-100 dark:text-amber-300"
                                : "text-neutral-400 opacity-0 hover:bg-black/[0.07] hover:text-neutral-800 focus:opacity-100 group-hover/item:opacity-100 dark:hover:bg-white/[0.1] dark:hover:text-neutral-100"
                            }`}
                          >
                            {lockedSessionId === session.id ? "🔒" : "🔓"}
                          </button>
                        )}
                        {onCopySessionId && (
                          <button
                            type="button"
                            data-testid={`copy-session-id-${session.id}`}
                            aria-label={t("topBar.copySessionId")}
                            title={`${t("topBar.copySessionId")}: ${session.id}`}
                            onClick={(e) => {
                              e.stopPropagation();
                              onCopySessionId(session.id);
                            }}
                            className="mt-2 shrink-0 rounded px-1.5 py-0.5 font-mono text-[9.5px] font-medium text-neutral-400 opacity-0 transition-opacity hover:bg-black/[0.07] hover:text-neutral-800 focus:opacity-100 group-hover/item:opacity-100 dark:hover:bg-white/[0.1] dark:hover:text-neutral-100"
                          >
                            ID
                          </button>
                        )}
                      </div>
                    );
                  })}
                  {(hasMoreSessions ||
                    (totalSessions !== undefined && totalSessions > filteredSessions.length)) && (
                    <div className="flex items-center justify-between border-t nf-border px-3 py-1.5 text-[11px] text-neutral-500">
                      <span>
                        {t("topBar.showingCount", {
                          shown: filteredSessions.length,
                          total: totalSessions ?? filteredSessions.length,
                        })}
                      </span>
                      {hasMoreSessions && onLoadMoreSessions && (
                        <button
                          type="button"
                          disabled={isLoadingMoreSessions}
                          onClick={onLoadMoreSessions}
                          className="rounded px-2 py-0.5 font-medium text-blue-600 hover:bg-blue-500/10 disabled:opacity-50 dark:text-blue-400"
                        >
                          {isLoadingMoreSessions
                            ? t("topBar.loadingMore")
                            : t("topBar.loadMore")}
                        </button>
                      )}
                    </div>
                  )}
                </>
              )}
            </div>
          </div>
        )}
      </div>

      {/* Summoned app indicator */}
      {overlayContext?.summoned_app?.name && (
        <span className="hidden xl:inline-flex shrink-0 items-center gap-1 rounded-full bg-black/[0.045] px-2 py-0.5 text-[11px] text-neutral-500 dark:bg-white/[0.06] dark:text-neutral-400">
          {t("topBar.summonedFrom", { app: overlayContext.summoned_app.name })}
        </span>
      )}

      {/* Right actions */}
      <div className="ml-auto flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          onClick={onToggleLang}
          aria-label={t("topBar.langToggle")}
          title={lang === "en" ? "Switch to 中文" : "Switch to English"}
          className="rounded-md border nf-border px-2 py-1 text-[11px] font-medium text-neutral-700 transition-colors hover:bg-black/[0.04] dark:text-neutral-300 dark:hover:bg-white/[0.06]"
        >
          {t("topBar.langToggle")}
        </button>

        <button
          type="button"
          onClick={onOpenWorktrees}
          className="rounded-md border nf-border px-2 py-1 text-[11px] font-medium text-neutral-700 transition-colors hover:bg-black/[0.04] dark:text-neutral-300 dark:hover:bg-white/[0.06]"
        >
          {t("topBar.worktrees")}
        </button>

        <button
          type="button"
          onClick={onOpenSettings}
          className="rounded-md border nf-border px-2 py-1 text-[11px] font-medium text-neutral-700 transition-colors hover:bg-black/[0.04] dark:text-neutral-300 dark:hover:bg-white/[0.06]"
        >
          {t("topBar.settings")}
        </button>

        <button
          type="button"
          onClick={onHideOverlay}
          className="rounded-md bg-black/[0.05] px-2 py-1 text-[11px] font-medium text-neutral-500 transition-colors hover:bg-black/[0.09] hover:text-neutral-800 dark:bg-white/[0.07] dark:text-neutral-400 dark:hover:bg-white/[0.12] dark:hover:text-neutral-100"
        >
          {t("topBar.hideOverlay", { key: "Esc" })}
        </button>
      </div>
    </header>
  );
});
