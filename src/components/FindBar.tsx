import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { useI18n } from "../i18n";
import { isIgnoredAnchorNode } from "../lib/anchorEngine";

export interface FindBarProps {
  containerRef: RefObject<HTMLElement | null>;
  activeScopeKey: string;
  focusNonce: number;
  onQueryChange?: (query: string) => void;
  onClose: () => void;
}

interface TextSeg {
  node: Text;
  start: number;
  end: number;
}

interface CustomHighlightRegistry {
  set: (name: string, highlight: unknown) => void;
  delete: (name: string) => void;
}

function getCssHighlights(): CustomHighlightRegistry | null {
  const cssObj = (globalThis as unknown as { CSS?: { highlights?: CustomHighlightRegistry } })
    .CSS;
  const HighlightCtor = (globalThis as unknown as { Highlight?: new (...ranges: Range[]) => unknown })
    .Highlight;
  if (cssObj?.highlights && typeof HighlightCtor === "function") {
    return cssObj.highlights;
  }
  return null;
}

function clearCssFindHighlights(): void {
  const registry = getCssHighlights();
  if (!registry) {
    return;
  }
  registry.delete("nf-find-match");
  registry.delete("nf-find-active");
}

function applyCssFindHighlights(ranges: Range[], activeIdx: number): void {
  const registry = getCssHighlights();
  if (!registry) {
    return;
  }
  const HighlightCtor = (
    globalThis as unknown as { Highlight: new (...args: Range[]) => unknown }
  ).Highlight;

  if (ranges.length === 0) {
    registry.delete("nf-find-match");
    registry.delete("nf-find-active");
    return;
  }

  const allRanges = ranges.filter((_, idx) => idx !== activeIdx);
  if (allRanges.length > 0) {
    registry.set("nf-find-match", new HighlightCtor(...allRanges));
  } else {
    registry.delete("nf-find-match");
  }

  const activeRange = ranges[activeIdx];
  if (activeRange) {
    registry.set("nf-find-active", new HighlightCtor(activeRange));
  } else {
    registry.delete("nf-find-active");
  }
}

function resolveSearchRoot(container: HTMLElement | null): HTMLElement | null {
  if (!container) {
    return null;
  }
  const fileViewer = container.querySelector<HTMLElement>('[data-testid="file-viewer"]');
  if (fileViewer) {
    return (
      fileViewer.querySelector<HTMLElement>('[data-testid="file-diff-view"]') ??
      fileViewer.querySelector<HTMLElement>('[data-testid="file-source-code"]') ??
      fileViewer.querySelector<HTMLElement>('[data-testid="file-markdown-preview"]') ??
      fileViewer
    );
  }
  return (
    container.querySelector<HTMLElement>('[data-testid="reader-scroll-container"]') ??
    container
  );
}

function isInsideFindBar(node: Node): boolean {
  let cur: Node | null = node.nodeType === Node.ELEMENT_NODE ? node : node.parentNode;
  while (cur) {
    if (
      cur.nodeType === Node.ELEMENT_NODE &&
      (cur as HTMLElement).getAttribute("data-nf-find-bar") === "true"
    ) {
      return true;
    }
    cur = cur.parentNode;
  }
  return false;
}

function collectSearchRanges(
  root: HTMLElement,
  query: string,
  caseSensitive: boolean,
): Range[] {
  if (!query) {
    return [];
  }
  const doc = root.ownerDocument;
  const walker = doc.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const segs: TextSeg[] = [];
  let combined = "";
  let current = walker.nextNode();
  while (current) {
    if (!isInsideFindBar(current) && !isIgnoredAnchorNode(current, root)) {
      const textNode = current as Text;
      const value = textNode.data;
      if (value.length > 0) {
        const start = combined.length;
        combined += value;
        segs.push({ node: textNode, start, end: combined.length });
      }
    }
    current = walker.nextNode();
  }

  if (segs.length === 0) {
    return [];
  }

  const haystack = caseSensitive ? combined : combined.toLowerCase();
  const needle = caseSensitive ? query : query.toLowerCase();
  const ranges: Range[] = [];
  const maxMatches = 1000;

  let segIdx = 0;
  let pos = 0;
  while (pos <= haystack.length - needle.length && ranges.length < maxMatches) {
    const found = haystack.indexOf(needle, pos);
    if (found < 0) {
      break;
    }
    const foundEnd = found + needle.length;
    while (segIdx < segs.length && segs[segIdx].end <= found) {
      segIdx += 1;
    }
    if (segIdx >= segs.length) {
      break;
    }
    const startSeg = segs[segIdx];
    let endSegIdx = segIdx;
    while (endSegIdx < segs.length && segs[endSegIdx].end < foundEnd) {
      endSegIdx += 1;
    }
    if (endSegIdx >= segs.length) {
      break;
    }
    const endSeg = segs[endSegIdx];
    try {
      const range = doc.createRange();
      range.setStart(startSeg.node, found - startSeg.start);
      range.setEnd(endSeg.node, foundEnd - endSeg.start);
      ranges.push(range);
    } catch {
      // Skip any detached range safely.
    }
    pos = found + Math.max(1, needle.length);
  }

  return ranges;
}

export function FindBar({
  containerRef,
  activeScopeKey,
  focusNonce,
  onQueryChange,
  onClose,
}: FindBarProps) {
  const { t } = useI18n();
  const [query, setQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [matchCount, setMatchCount] = useState(0);
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const rangesRef = useRef<Range[]>([]);

  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [focusNonce]);

  useEffect(() => {
    onQueryChange?.(query);
  }, [query, onQueryChange]);

  const scrollToRange = useCallback((range: Range | undefined) => {
    if (!range) {
      return;
    }
    const el =
      range.startContainer.nodeType === Node.ELEMENT_NODE
        ? (range.startContainer as HTMLElement)
        : range.startContainer.parentElement;
    el?.scrollIntoView?.({ behavior: "smooth", block: "center" });
  }, []);

  const recomputeMatches = useCallback(
    (preserveIndex: boolean) => {
      const root = resolveSearchRoot(containerRef.current);
      if (!root || !query.trim()) {
        rangesRef.current = [];
        setMatchCount(0);
        setActiveIndex(0);
        clearCssFindHighlights();
        return;
      }
      const nextRanges = collectSearchRanges(root, query, caseSensitive);
      rangesRef.current = nextRanges;
      setMatchCount(nextRanges.length);
      if (nextRanges.length === 0) {
        setActiveIndex(0);
        clearCssFindHighlights();
        return;
      }
      setActiveIndex((prev) => {
        const nextIdx = preserveIndex
          ? Math.min(prev, nextRanges.length - 1)
          : 0;
        applyCssFindHighlights(nextRanges, nextIdx);
        scrollToRange(nextRanges[nextIdx]);
        return nextIdx;
      });
    },
    [containerRef, query, caseSensitive, scrollToRange],
  );

  // Recompute matches whenever query, case-sensitivity, or active center view changes.
  // Also run a short delayed pass so newly auto-expanded turns are picked up smoothly.
  useEffect(() => {
    recomputeMatches(false);
    if (!query.trim()) {
      return;
    }
    const timer = window.setTimeout(() => {
      recomputeMatches(true);
    }, 60);
    return () => window.clearTimeout(timer);
  }, [query, caseSensitive, activeScopeKey, recomputeMatches]);

  useEffect(() => {
    return () => {
      clearCssFindHighlights();
      onQueryChange?.("");
    };
  }, [onQueryChange]);

  const stepMatch = useCallback(
    (delta: 1 | -1) => {
      const ranges = rangesRef.current;
      if (ranges.length === 0) {
        return;
      }
      setActiveIndex((prev) => {
        const next = (prev + delta + ranges.length) % ranges.length;
        applyCssFindHighlights(ranges, next);
        scrollToRange(ranges[next]);
        return next;
      });
    },
    [scrollToRange],
  );

  return (
    <div
      data-nf-find-bar="true"
      data-testid="find-bar"
      role="search"
      className="absolute right-4 top-2.5 z-40 flex items-center gap-1.5 rounded-xl border nf-border bg-white/95 px-2.5 py-1.5 shadow-xl backdrop-blur-md dark:bg-neutral-900/95"
      onMouseDown={(e) => e.stopPropagation()}
      onMouseUp={(e) => e.stopPropagation()}
    >
      <input
        ref={inputRef}
        type="text"
        data-testid="find-bar-input"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder={t("findBar.placeholder")}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing || e.keyCode === 229) {
            return;
          }
          if (e.key === "Enter") {
            e.preventDefault();
            e.stopPropagation();
            stepMatch(e.shiftKey ? -1 : 1);
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onClose();
          }
        }}
        className="w-48 bg-transparent text-xs text-neutral-900 outline-none placeholder:text-neutral-400 dark:text-neutral-100"
      />

      <span
        data-testid="find-bar-count"
        className="min-w-[44px] text-right font-mono text-[10.5px] text-neutral-500 dark:text-neutral-400"
      >
        {query.trim().length === 0
          ? ""
          : matchCount === 0
            ? t("findBar.noMatches")
            : `${activeIndex + 1} / ${matchCount}`}
      </span>

      <button
        type="button"
        data-testid="find-bar-case-toggle"
        aria-pressed={caseSensitive}
        title={t("findBar.caseSensitive")}
        onClick={() => setCaseSensitive((prev) => !prev)}
        className={`rounded px-1.5 py-0.5 font-mono text-[10.5px] font-semibold transition-colors ${
          caseSensitive
            ? "bg-blue-500/18 text-blue-700 dark:bg-blue-400/25 dark:text-blue-200"
            : "text-neutral-500 hover:bg-black/[0.05] dark:text-neutral-400 dark:hover:bg-white/[0.08]"
        }`}
      >
        Aa
      </button>

      <button
        type="button"
        data-testid="find-bar-prev"
        disabled={matchCount === 0}
        title={t("findBar.previous")}
        aria-label={t("findBar.previous")}
        onClick={() => stepMatch(-1)}
        className="rounded px-1.5 py-0.5 text-xs text-neutral-600 transition-colors hover:bg-black/[0.05] disabled:opacity-35 dark:text-neutral-300 dark:hover:bg-white/[0.08]"
      >
        ↑
      </button>

      <button
        type="button"
        data-testid="find-bar-next"
        disabled={matchCount === 0}
        title={t("findBar.next")}
        aria-label={t("findBar.next")}
        onClick={() => stepMatch(1)}
        className="rounded px-1.5 py-0.5 text-xs text-neutral-600 transition-colors hover:bg-black/[0.05] disabled:opacity-35 dark:text-neutral-300 dark:hover:bg-white/[0.08]"
      >
        ↓
      </button>

      <button
        type="button"
        data-testid="find-bar-close"
        title={t("findBar.close")}
        aria-label={t("findBar.close")}
        onClick={onClose}
        className="rounded px-1.5 py-0.5 text-xs text-neutral-400 transition-colors hover:bg-black/[0.05] hover:text-neutral-800 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
      >
        ✕
      </button>
    </div>
  );
}
