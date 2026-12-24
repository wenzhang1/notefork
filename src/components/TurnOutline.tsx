import { memo, useEffect, useMemo, useRef, useState } from "react";
import { useI18n } from "../i18n";
import {
  computeCachePercent,
  formatTokens,
  summarizeTurnPrompt,
} from "../lib/formatters";
import type { TurnOutlineItem } from "../types/domain";

export interface TurnOutlineProps {
  turns: TurnOutlineItem[];
  activeTurnId: string | null;
  commentCountsByTurn: Record<string, number>;
  onSelectTurn: (turn: TurnOutlineItem) => void;
}

export const TurnOutline = memo(function TurnOutline({
  turns,
  activeTurnId,
  commentCountsByTurn,
  onSelectTurn,
}: TurnOutlineProps) {
  const { t } = useI18n();
  const [filter, setFilter] = useState("");
  const itemRefs = useRef<Record<string, HTMLButtonElement | null>>({});

  useEffect(() => {
    if (!activeTurnId || filter.trim().length > 0) {
      return;
    }
    const el = itemRefs.current[activeTurnId];
    if (el && typeof el.scrollIntoView === "function") {
      el.scrollIntoView({ behavior: "smooth", block: "nearest" });
    }
  }, [activeTurnId, filter, turns.length]);

  const filteredTurns = useMemo(() => {
    // Show newest turns first so the latest turn is immediately visible at the top.
    const ordered = [...turns].sort((a, b) => b.index - a.index);
    const q = filter.trim().toLowerCase();
    if (q.length === 0) {
      return ordered;
    }
    return ordered.filter((turn) => {
      return (
        `#${turn.index}`.includes(q) ||
        turn.user_text.toLowerCase().includes(q) ||
        turn.headings.some((h) => h.toLowerCase().includes(q))
      );
    });
  }, [turns, filter]);

  return (
    <section className="flex min-h-0 flex-1 flex-col px-2.5 py-2.5">
      <div className="mb-1.5 flex items-center justify-between px-1">
        <h2 className="text-[11px] font-semibold uppercase tracking-wide text-neutral-500 dark:text-neutral-400">
          {t("turnOutline.title", { count: turns.length })}
        </h2>
      </div>

      {turns.length > 0 && (
        <div className="mb-2 px-0.5">
          <input
            type="search"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder={t("turnOutline.searchPlaceholder")}
            className="w-full rounded-md border nf-border bg-white/75 px-2 py-1 text-[11.5px] outline-none placeholder:text-neutral-400 focus:border-blue-500/60 dark:bg-neutral-800/60"
          />
        </div>
      )}

      <div className="nf-scroll min-h-0 flex-1 space-y-1 overflow-y-auto pr-0.5">
        {filteredTurns.length === 0 ? (
          <p className="px-1 py-2 text-xs text-neutral-500">
            {t("turnOutline.empty")}
          </p>
        ) : (
          filteredTurns.map((turn) => {
            const active = activeTurnId === turn.id;
            const commentCount = commentCountsByTurn[turn.id] ?? 0;
            const cachePct = computeCachePercent(
              turn.last_context_tokens,
              turn.last_cache_read_tokens,
            );
            const ctxBadgeText =
              turn.last_context_tokens !== null
                ? cachePct !== null
                  ? t("turn.ctxBadge", {
                      ctx: formatTokens(turn.last_context_tokens),
                      cache: cachePct,
                    })
                  : t("turn.ctxOnlyBadge", {
                      ctx: formatTokens(turn.last_context_tokens),
                    })
                : null;
            const tooltip = t("turn.tokensTooltip", {
              input: formatTokens(turn.last_context_tokens),
              cache: formatTokens(turn.last_cache_read_tokens),
              output: formatTokens(turn.total_output_tokens),
            });

            return (
              <button
                key={turn.id}
                ref={(el) => {
                  itemRefs.current[turn.id] = el;
                }}
                data-testid={`outline-turn-${turn.id}`}
                data-active={active ? "true" : "false"}
                type="button"
                onClick={() => onSelectTurn(turn)}
                title={tooltip}
                className={`flex w-full flex-col gap-1 rounded-lg px-2 py-1.5 text-left transition-colors ${
                  active
                    ? "bg-blue-500/12 text-neutral-900 dark:bg-blue-400/15 dark:text-neutral-50"
                    : "text-neutral-700 hover:bg-black/[0.04] dark:text-neutral-300 dark:hover:bg-white/[0.05]"
                }`}
              >
                <div className="flex w-full items-start gap-1.5">
                  <span className="shrink-0 font-mono text-[10.5px] font-semibold text-neutral-400">
                    #{turn.index}
                  </span>
                  <span className="min-w-0 flex-1 truncate text-xs font-medium">
                    {summarizeTurnPrompt(turn.user_text) || `Turn #${turn.index}`}
                  </span>
                  {commentCount > 0 && (
                    <span
                      className="shrink-0 rounded-full bg-amber-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-amber-800 dark:text-amber-300"
                      aria-label={`${commentCount} comments`}
                    >
                      {t("turnOutline.commentCount", { count: commentCount })}
                    </span>
                  )}
                </div>

                {turn.headings.length > 0 && (
                  <div className="space-y-0.5 pl-5">
                    {turn.headings.slice(0, 2).map((heading, idx) => (
                      <div
                        key={`${turn.id}-h-${idx}`}
                        className="truncate text-[10.5px] text-neutral-500 dark:text-neutral-400"
                      >
                        {heading}
                      </div>
                    ))}
                  </div>
                )}

                {(ctxBadgeText || turn.is_before_compaction || turn.is_truncated) && (
                  <div className="flex flex-wrap items-center gap-1 pl-5">
                    {ctxBadgeText && (
                      <span
                        title={tooltip}
                        className="rounded bg-black/[0.05] px-1.5 py-0.5 text-[10px] font-medium text-neutral-600 dark:bg-white/[0.07] dark:text-neutral-400"
                      >
                        {ctxBadgeText}
                      </span>
                    )}
                    {turn.is_before_compaction && (
                      <span className="rounded bg-violet-500/12 px-1.5 py-0.5 text-[9.5px] font-medium text-violet-700 dark:text-violet-300">
                        {t("turnOutline.compactionBadge")}
                      </span>
                    )}
                    {turn.is_truncated && (
                      <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[9.5px] font-medium text-amber-800 dark:text-amber-300">
                        {t("turnOutline.truncatedBadge")}
                      </span>
                    )}
                  </div>
                )}
              </button>
            );
          })
        )}
      </div>
    </section>
  );
});
