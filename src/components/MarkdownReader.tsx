import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import { useI18n } from "../i18n";
import {
  captureTextAnchor,
  getAnchorableTextContent,
  isIgnoredAnchorNode,
  resolveAnchorRange,
  type TextAnchor,
} from "../lib/anchorEngine";
import {
  computeCachePercent,
  formatTokens,
  parseMarkdownLink,
  sortDraftAnnotations,
  stableTextHash,
  summarizeTurnPrompt,
} from "../lib/formatters";
import { tauriApi } from "../lib/tauriApi";
import { CommentPopover } from "./CommentPopover";
import type {
  Annotation,
  Bookmark,
  ModifiedFileSummary,
  OpenLocalFileOptions,
  SessionSummary,
  ToolCallSummary,
  Turn,
  TurnStepsPayload,
} from "../types/domain";

export interface MarkdownReaderProps {
  session: SessionSummary | null;
  turns: Turn[];
  totalTurns?: number;
  hasEarlierTurns?: boolean;
  hasLaterTurns?: boolean;
  isLoadingTurnWindow?: boolean;
  loadedStepsByTurn?: Record<string, TurnStepsPayload>;
  annotations: Annotation[];
  bookmarks?: Bookmark[];
  activeTurnId?: string | null;
  activeAnnotationId: string | null;
  activeBookmarkId?: string | null;
  autoExpandOnScroll?: boolean;
  closePopoverOnOutsideClick?: boolean;
  findQuery?: string;
  scrollRequestNonce?: number;
  isLoading?: boolean;
  onCreateAnnotation: (anchor: TextAnchor, body: string) => void;
  onCreateBookmark?: (anchor: TextAnchor, note: string) => void;
  onSelectAnnotation: (annotationId: string) => void;
  onSelectBookmark?: (bookmarkId: string) => void;
  onActiveTurnChange?: (turnId: string) => void;
  onOpenBranchModal: (turn: Turn) => void;
  onLoadEarlierTurns?: () => void;
  onLoadNewerTurns?: () => void;
  onJumpToLatest?: () => void;
  onRefreshSession?: () => void | Promise<void>;
  isRefreshing?: boolean;
  onLoadTurnSteps?: (turnId: string) => Promise<void>;
  onOpenExternalUrl?: (url: string) => void;
  onOpenLocalFile?: (
    path: string,
    lineStart?: number,
    lineEnd?: number,
    options?: OpenLocalFileOptions,
  ) => void;
  onPopoverOpenChange?: (open: boolean) => void;
  scrollContainerRef?: RefObject<HTMLDivElement | null>;
}

interface PendingSelection {
  anchor: TextAnchor;
  position: { top: number; left: number };
}

type RenderGroup =
  | { kind: "steps"; key: string; thinkings: string[]; toolCalls: ToolCallSummary[] }
  | { kind: "text"; key: string; text: string; isIntermediate: boolean };

function buildRenderGroups(turn: Turn): RenderGroup[] {
  const groups: RenderGroup[] = [];
  if (turn.assistant_blocks.length === 0) {
    if (turn.thinking || turn.tool_calls.length > 0) {
      groups.push({
        kind: "steps",
        key: `${turn.id}-legacy-steps`,
        thinkings: turn.thinking ? [turn.thinking] : [],
        toolCalls: turn.tool_calls,
      });
    }
    if (turn.assistant_markdown.trim().length > 0) {
      groups.push({
        kind: "text",
        key: `${turn.id}-legacy-text`,
        text: turn.assistant_markdown,
        isIntermediate: false,
      });
    }
    return groups;
  }

  let currentSteps: { thinkings: string[]; toolCalls: ToolCallSummary[] } | null = null;
  let stepIndex = 0;

  const flushSteps = () => {
    if (currentSteps && (currentSteps.thinkings.length > 0 || currentSteps.toolCalls.length > 0)) {
      groups.push({
        kind: "steps",
        key: `${turn.id}-steps-${stepIndex}`,
        thinkings: currentSteps.thinkings,
        toolCalls: currentSteps.toolCalls,
      });
      stepIndex += 1;
    }
    currentSteps = null;
  };

  turn.assistant_blocks.forEach((block, idx) => {
    if (block.kind === "thinking") {
      if (!currentSteps) {
        currentSteps = { thinkings: [], toolCalls: [] };
      }
      currentSteps.thinkings.push(block.text);
    } else if (block.kind === "tool_call") {
      if (!currentSteps) {
        currentSteps = { thinkings: [], toolCalls: [] };
      }
      currentSteps.toolCalls.push(block.tool_call);
    } else {
      flushSteps();
      groups.push({
        kind: "text",
        key: `${turn.id}-text-${idx}`,
        text: block.text,
        isIntermediate: block.is_intermediate,
      });
    }
  });
  flushSteps();

  return groups;
}

function extractCodeBlockMeta(children: ReactNode): { language: string; lineCount: number } {
  let language = "";
  let text = "";

  const walk = (node: ReactNode): void => {
    if (typeof node === "string" || typeof node === "number") {
      text += String(node);
      return;
    }
    if (Array.isArray(node)) {
      node.forEach(walk);
      return;
    }
    if (node && typeof node === "object" && "props" in node) {
      const props = (node as { props?: { className?: string; children?: ReactNode } }).props;
      if (!language && typeof props?.className === "string") {
        const match = /language-([\w+-]+)/i.exec(props.className);
        if (match) {
          language = match[1].toLowerCase();
        }
      }
      if (props?.children !== undefined) {
        walk(props.children);
      }
    }
  };

  walk(children);
  const normalized = text.replace(/\r\n/g, "\n").replace(/\n$/, "");
  const lineCount = normalized.length === 0 ? 1 : normalized.split("\n").length;
  return { language, lineCount };
}

function CodeBlock({ children }: { children?: ReactNode }) {
  const { t } = useI18n();
  const [copied, setCopied] = useState(false);
  const preRef = useRef<HTMLPreElement | null>(null);
  const timerRef = useRef<number | null>(null);

  const { language, lineCount } = useMemo(() => extractCodeBlockMeta(children), [children]);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    };
  }, []);

  const handleCopy = async () => {
    const codeText = preRef.current?.textContent ?? "";
    try {
      await navigator.clipboard?.writeText(codeText);
    } catch {
      // Ignore clipboard failures in restricted test environments.
    }
    setCopied(true);
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
    }
    timerRef.current = window.setTimeout(() => setCopied(false), 1600);
  };

  return (
    <div
      className="nf-code-surface my-3 overflow-hidden rounded-lg border"
      style={{ borderColor: "var(--nf-code-border)" }}
    >
      <div
        data-nf-ignore-anchor="true"
        className="flex items-center justify-between border-b px-2.5 py-1"
        style={{
          background: "var(--nf-code-header)",
          borderColor: "var(--nf-code-border)",
        }}
      >
        <span className="font-mono text-[10px] font-medium uppercase tracking-wide opacity-60">
          {language || "code"}
        </span>
        <button
          type="button"
          data-nf-ignore-anchor="true"
          onClick={handleCopy}
          className="rounded px-1.5 py-0.5 text-[10.5px] font-medium opacity-75 transition-opacity hover:opacity-100"
        >
          {copied ? t("reader.copied") : t("reader.copyCode")}
        </button>
      </div>
      <div className="flex overflow-x-auto" style={{ background: "var(--nf-code-bg)" }}>
        <div
          aria-hidden="true"
          data-nf-ignore-anchor="true"
          data-testid="codeblock-line-numbers"
          className="nf-code-gutter shrink-0 select-none px-2.5 py-[0.85rem] text-right font-mono text-[12.5px] leading-[1.55]"
        >
          {Array.from({ length: lineCount }, (_, idx) => (
            <div key={idx}>{idx + 1}</div>
          ))}
        </div>
        <pre ref={preRef} className="min-w-0 flex-1 !bg-transparent">
          {children}
        </pre>
      </div>
    </div>
  );
}

function safeMarkdownUrlTransform(url: string): string {
  const trimmed = url.trim();
  if (/^(javascript|vbscript|data):/i.test(trimmed)) {
    return "";
  }
  return trimmed;
}

const MarkdownContent = memo(function MarkdownContent({
  text,
  onOpenExternalUrl,
  onOpenLocalFile,
}: {
  text: string;
  onOpenExternalUrl?: (url: string) => void;
  onOpenLocalFile?: (
    path: string,
    lineStart?: number,
    lineEnd?: number,
    options?: OpenLocalFileOptions,
  ) => void;
}) {
  const onOpenExternalUrlRef = useRef(onOpenExternalUrl);
  const onOpenLocalFileRef = useRef(onOpenLocalFile);
  onOpenExternalUrlRef.current = onOpenExternalUrl;
  onOpenLocalFileRef.current = onOpenLocalFile;

  const components = useMemo<Components>(
    () => ({
      pre: ({ children }) => <CodeBlock>{children}</CodeBlock>,
      a: ({ href, children, node: _node, ...rest }) => {
        const parsed = parseMarkdownLink(href);
        const isExternal = parsed?.kind === "external";
        const isFile = parsed?.kind === "file";
        const title = isExternal
          ? parsed.url
          : isFile
            ? parsed.path
            : rest.title;
        return (
          <a
            {...rest}
            href={href}
            title={title}
            data-link-kind={parsed?.kind ?? "unknown"}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              if (!parsed) {
                return;
              }
              if (parsed.kind === "external") {
                onOpenExternalUrlRef.current?.(parsed.url);
              } else if (parsed.kind === "file") {
                onOpenLocalFileRef.current?.(
                  parsed.path,
                  parsed.lineStart,
                  parsed.lineEnd,
                );
              }
            }}
            className="cursor-pointer underline decoration-blue-500/50 underline-offset-2 hover:text-blue-600 hover:decoration-blue-500 dark:hover:text-blue-400"
          >
            {children}
            {isExternal && (
              <span
                aria-hidden="true"
                data-nf-ignore-anchor="true"
                className="ml-0.5 inline-block text-[10px] opacity-65"
              >
                ↗
              </span>
            )}
          </a>
        );
      },
    }),
    [],
  );

  return (
    <ReactMarkdown
      remarkPlugins={[remarkGfm]}
      rehypePlugins={[rehypeHighlight]}
      urlTransform={safeMarkdownUrlTransform}
      components={components}
    >
      {text}
    </ReactMarkdown>
  );
});

const READER_SPLIT_TEXT_NODES = new WeakSet<Text>();

function clearHighlights(container: HTMLElement) {
  const badges = container.querySelectorAll("sup[data-nf-badge]");
  badges.forEach((badge) => badge.remove());

  const marks = container.querySelectorAll("mark[data-nf-mark]");
  if (marks.length === 0) {
    return;
  }
  const touchedParents = new Set<Node>();
  marks.forEach((mark) => {
    const parent = mark.parentNode;
    if (!parent) {
      return;
    }
    touchedParents.add(parent);
    while (mark.firstChild) {
      parent.insertBefore(mark.firstChild, mark);
    }
    parent.removeChild(mark);
  });

  touchedParents.forEach((parent) => {
    let child = parent.firstChild;
    while (child) {
      const next = child.nextSibling;
      if (
        child.nodeType === Node.TEXT_NODE &&
        READER_SPLIT_TEXT_NODES.has(child as Text) &&
        child.previousSibling?.nodeType === Node.TEXT_NODE
      ) {
        (child.previousSibling as Text).appendData((child as Text).data);
        READER_SPLIT_TEXT_NODES.delete(child as Text);
        parent.removeChild(child);
      }
      child = next;
    }
  });
}

interface TextSegment {
  node: Text;
  start: number;
  end: number;
}

const BLOCK_SEPARATOR = "\n";

function getTurnProseLayout(
  container: HTMLElement,
  turnId: string,
): { turnText: string; blockBase: number; blockEnd: number } {
  const article = container.closest("[data-turn-id]");
  const blocks = article
    ? Array.from(article.querySelectorAll<HTMLElement>("[data-turn-prose]")).filter(
        (node) => node.getAttribute("data-turn-prose") === turnId,
      )
    : [container];

  let cursor = 0;
  let blockBase = 0;
  let blockEnd = 0;
  const parts: string[] = [];

  for (const block of blocks) {
    const text = getAnchorableTextContent(block);
    const start = cursor;
    const end = start + text.length;
    if (block === container) {
      blockBase = start;
      blockEnd = end;
    }
    parts.push(text);
    cursor = end + BLOCK_SEPARATOR.length;
  }

  return {
    turnText: parts.join(BLOCK_SEPARATOR),
    blockBase,
    blockEnd,
  };
}

function collectTextSegments(container: HTMLElement): TextSegment[] {
  const doc = container.ownerDocument;
  const walker = doc.createTreeWalker(container, NodeFilter.SHOW_TEXT);
  const segments: TextSegment[] = [];
  let offset = 0;
  let current = walker.nextNode();
  while (current) {
    if (!isIgnoredAnchorNode(current, container)) {
      const textNode = current as Text;
      const len = textNode.data.length;
      segments.push({ node: textNode, start: offset, end: offset + len });
      offset += len;
    }
    current = walker.nextNode();
  }
  return segments;
}

type HighlightVariant = "draft" | "sent" | "bookmark" | "pending";

const READER_STRUCTURAL_CONTAINERS = new Set([
  "UL",
  "OL",
  "TABLE",
  "THEAD",
  "TBODY",
  "TFOOT",
  "TR",
  "DL",
  "DIV",
  "SECTION",
  "ARTICLE",
  "BLOCKQUOTE",
]);

function applyHighlightRange(
  container: HTMLElement,
  rangeStart: number,
  rangeEnd: number,
  itemId: string,
  displayNumber: number | null,
  variant: HighlightVariant,
  isActive: boolean,
  onSelect: (id: string) => void,
): HTMLElement | null {
  const segments = collectTextSegments(container);
  const overlapping = segments.filter(
    (seg) => seg.end > rangeStart && seg.start < rangeEnd,
  );
  if (overlapping.length === 0) {
    return null;
  }

  let firstMark: HTMLElement | null = null;
  let lastMark: HTMLElement | null = null;

  // Wrap right-to-left so splitting later text nodes never shifts earlier offsets.
  for (let i = overlapping.length - 1; i >= 0; i -= 1) {
    const seg = overlapping[i];
    const localStart = Math.max(0, rangeStart - seg.start);
    const localEnd = Math.min(seg.node.data.length, rangeEnd - seg.start);
    if (localStart >= localEnd) {
      continue;
    }

    const sliceText = seg.node.data.slice(localStart, localEnd);
    const parentTag = seg.node.parentElement?.tagName ?? "";
    if (
      sliceText.trim().length === 0 &&
      (sliceText.includes("\n") || READER_STRUCTURAL_CONTAINERS.has(parentTag))
    ) {
      continue;
    }

    let targetNode = seg.node;
    if (localEnd < targetNode.data.length) {
      READER_SPLIT_TEXT_NODES.add(targetNode.splitText(localEnd));
    }
    if (localStart > 0) {
      targetNode = targetNode.splitText(localStart);
      READER_SPLIT_TEXT_NODES.add(targetNode);
    }

    const mark = container.ownerDocument.createElement("mark");
    mark.setAttribute("data-nf-mark", itemId);
    if (variant !== "draft") {
      mark.setAttribute("data-nf-status", variant);
    }
    const baseClass =
      variant === "pending"
        ? "nf-highlight nf-highlight-pending"
        : variant === "sent"
          ? "nf-highlight nf-highlight-sent"
          : variant === "bookmark"
            ? "nf-highlight nf-highlight-bookmark"
            : "nf-highlight";
    mark.className = isActive ? `${baseClass} nf-highlight-active` : baseClass;
    if (variant !== "pending") {
      mark.addEventListener("click", (e) => {
        e.stopPropagation();
        onSelect(itemId);
      });
    }

    targetNode.parentNode?.insertBefore(mark, targetNode);
    mark.appendChild(targetNode);

    if (!lastMark) {
      lastMark = mark;
    }
    firstMark = mark;
  }

  if (lastMark && variant !== "pending") {
    const badge = container.ownerDocument.createElement("sup");
    badge.setAttribute("data-nf-badge", itemId);
    badge.className =
      variant === "sent"
        ? "nf-highlight-badge nf-highlight-badge-sent"
        : variant === "bookmark"
          ? "nf-highlight-badge nf-highlight-badge-bookmark"
          : "nf-highlight-badge";
    badge.textContent =
      variant === "sent"
        ? "✓"
        : variant === "bookmark"
          ? "★"
          : String(displayNumber ?? 1);
    badge.addEventListener("click", (e) => {
      e.stopPropagation();
      onSelect(itemId);
    });
    lastMark.parentNode?.insertBefore(badge, lastMark.nextSibling);
  }

  return firstMark;
}

interface HighlightableProseBlockProps {
  turnId: string;
  text: string;
  isIntermediate: boolean;
  annotations: Annotation[];
  bookmarks: Bookmark[];
  pendingAnchor: TextAnchor | null;
  annotationNumberById: Record<string, number>;
  activeAnnotationId: string | null;
  activeBookmarkId: string | null;
  scrollRequestNonce: number;
  onSelectAnnotation: (annotationId: string) => void;
  onSelectBookmark?: (bookmarkId: string) => void;
  onSelectionCapture: (container: HTMLElement, turnId: string) => void;
  onOpenExternalUrl?: (url: string) => void;
  onOpenLocalFile?: (
    path: string,
    lineStart?: number,
    lineEnd?: number,
    options?: OpenLocalFileOptions,
  ) => void;
}

const HighlightableProseBlock = memo(function HighlightableProseBlock({
  turnId,
  text,
  isIntermediate,
  annotations,
  bookmarks,
  pendingAnchor,
  annotationNumberById,
  activeAnnotationId,
  activeBookmarkId,
  scrollRequestNonce,
  onSelectAnnotation,
  onSelectBookmark,
  onSelectionCapture,
  onOpenExternalUrl,
  onOpenLocalFile,
}: HighlightableProseBlockProps) {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const contentHash = useMemo(() => stableTextHash(text), [text]);
  const lastScrolledKeyRef = useRef<string>("");

  useLayoutEffect(() => {
    const el = hostRef.current;
    if (!el) {
      return;
    }

    const { turnText, blockBase, blockEnd } = getTurnProseLayout(el, turnId);
    type HighlightCandidate = {
      id: string;
      variant: HighlightVariant;
      priority: number;
      start: number;
      end: number;
    };

    const candidates: HighlightCandidate[] = [];
    if (pendingAnchor) {
      const match = resolveAnchorRange(turnText, pendingAnchor);
      if (match && match.start >= blockBase && match.end <= blockEnd) {
        candidates.push({
          id: "__pending__",
          variant: "pending",
          priority: -1,
          start: match.start - blockBase,
          end: match.end - blockBase,
        });
      }
    }
    for (const ann of annotations) {
      const match = resolveAnchorRange(turnText, ann);
      if (!match || match.start < blockBase || match.end > blockEnd) {
        continue;
      }
      const isSent = ann.status === "sent";
      candidates.push({
        id: ann.id,
        variant: isSent ? "sent" : "draft",
        priority: isSent ? 2 : 0,
        start: match.start - blockBase,
        end: match.end - blockBase,
      });
    }
    for (const bm of bookmarks) {
      const match = resolveAnchorRange(turnText, bm);
      if (!match || match.start < blockBase || match.end > blockEnd) {
        continue;
      }
      candidates.push({
        id: bm.id,
        variant: "bookmark",
        priority: 1,
        start: match.start - blockBase,
        end: match.end - blockBase,
      });
    }

    candidates.sort(
      (a, b) => a.priority - b.priority || a.start - b.start || a.end - b.end,
    );

    // Avoid overlapping DOM splits corrupting adjacent ranges; keep drafts, then bookmarks, then sent.
    const accepted: HighlightCandidate[] = [];
    for (const candidate of candidates) {
      const overlaps = accepted.some(
        (item) => candidate.start < item.end && candidate.end > item.start,
      );
      if (!overlaps) {
        accepted.push(candidate);
      }
    }

    // Apply descending so earlier offsets remain untouched across multiple marks.
    accepted.sort((a, b) => b.start - a.start);

    let activeMark: HTMLElement | null = null;
    for (const item of accepted) {
      const displayNum =
        item.variant === "draft" ? (annotationNumberById[item.id] ?? 1) : null;
      const isActive =
        item.variant === "bookmark"
          ? item.id === activeBookmarkId
          : item.id === activeAnnotationId;
      const firstMark = applyHighlightRange(
        el,
        item.start,
        item.end,
        item.id,
        displayNum,
        item.variant,
        isActive,
        item.variant === "bookmark"
          ? (id) => onSelectBookmark?.(id)
          : onSelectAnnotation,
      );
      if (isActive && firstMark) {
        activeMark = firstMark;
      }
    }

    const activeTargetKey = activeBookmarkId
      ? `bm:${activeBookmarkId}`
      : activeAnnotationId
        ? `ann:${activeAnnotationId}`
        : "";
    const scrollKey = `${activeTargetKey}:${scrollRequestNonce}`;
    if (activeMark && activeTargetKey && scrollKey !== lastScrolledKeyRef.current) {
      lastScrolledKeyRef.current = scrollKey;
      activeMark.scrollIntoView?.({ behavior: "smooth", block: "center" });
    }

    return () => {
      clearHighlights(el);
    };
  }, [
    turnId,
    annotations,
    bookmarks,
    pendingAnchor,
    annotationNumberById,
    activeAnnotationId,
    activeBookmarkId,
    scrollRequestNonce,
    onSelectAnnotation,
    onSelectBookmark,
    contentHash,
  ]);

  return (
    <div
      key={contentHash}
      ref={hostRef}
      data-turn-prose={turnId}
      onMouseUp={() => {
        if (hostRef.current) {
          onSelectionCapture(hostRef.current, turnId);
        }
      }}
      className={
        isIntermediate
          ? "nf-prose my-2.5 border-l-2 nf-border pl-3.5 text-[13.5px] text-neutral-600 dark:text-neutral-300"
          : "nf-prose"
      }
    >
      <MarkdownContent
        text={text}
        onOpenExternalUrl={onOpenExternalUrl}
        onOpenLocalFile={onOpenLocalFile}
      />
    </div>
  );
});

interface CollapsedStepsPillProps {
  thinkings: string[];
  toolCalls: ToolCallSummary[];
  lazyThinkingCount?: number;
  lazyToolCallCount?: number;
  isLazy?: boolean;
  onRequestLoad?: () => Promise<void>;
}

const CollapsedStepsPill = memo(function CollapsedStepsPill({
  thinkings,
  toolCalls,
  lazyThinkingCount = 0,
  lazyToolCallCount = 0,
  isLazy = false,
  onRequestLoad,
}: CollapsedStepsPillProps) {
  const { t } = useI18n();
  const [expanded, setExpanded] = useState(false);
  const [loadingSteps, setLoadingSteps] = useState(false);

  const effectiveThinkingCount = Math.max(thinkings.length, lazyThinkingCount);
  const effectiveToolCount = Math.max(toolCalls.length, lazyToolCallCount);

  const labelParts: string[] = [];
  if (effectiveThinkingCount > 0) {
    labelParts.push(t("reader.thinking"));
  }
  if (effectiveToolCount === 1) {
    labelParts.push(t("reader.toolCallSingle"));
  } else if (effectiveToolCount > 1) {
    labelParts.push(t("reader.toolCalls", { count: effectiveToolCount }));
  }

  const handleToggle = () => {
    const nextExpanded = !expanded;
    setExpanded(nextExpanded);
    if (
      nextExpanded &&
      isLazy &&
      thinkings.length === 0 &&
      toolCalls.length === 0 &&
      onRequestLoad
    ) {
      setLoadingSteps(true);
      void onRequestLoad().finally(() => {
        setLoadingSteps(false);
      });
    }
  };

  return (
    <div data-nf-ignore-anchor="true" className="my-2.5">
      <button
        type="button"
        aria-expanded={expanded}
        onClick={handleToggle}
        className="inline-flex items-center gap-1.5 rounded-full border nf-border bg-black/[0.03] px-2.5 py-1 text-[11.5px] font-medium text-neutral-600 transition-colors hover:bg-black/[0.06] dark:bg-white/[0.05] dark:text-neutral-300 dark:hover:bg-white/[0.09]"
      >
        <span aria-hidden="true" className="text-[10px]">
          {expanded ? "▾" : "▸"}
        </span>
        <span>{labelParts.join(" · ")}</span>
      </button>

      {expanded && (
        <div className="mt-2 space-y-2 rounded-lg border nf-border bg-black/[0.02] p-2.5 text-xs dark:bg-white/[0.03]">
          {loadingSteps && thinkings.length === 0 && toolCalls.length === 0 && (
            <div className="py-1 text-[11.5px] text-neutral-500">
              {t("reader.loadingSteps")}
            </div>
          )}
          {thinkings.map((thought, idx) => (
            <div key={`think-${idx}`} className="rounded-md bg-black/[0.03] p-2 dark:bg-white/[0.04]">
              <div className="mb-1 text-[10.5px] font-semibold uppercase tracking-wide text-neutral-500">
                {t("reader.thinking")}
              </div>
              <p className="whitespace-pre-wrap text-[12px] text-neutral-600 dark:text-neutral-300">
                {thought}
              </p>
            </div>
          ))}
          {toolCalls.map((tc, idx) => (
            <div
              key={tc.id || `tc-${idx}`}
              className="rounded-md border nf-border bg-white/75 p-2 dark:bg-neutral-900/60"
            >
              <div className="flex items-center gap-2">
                <span className="font-mono text-[11px] font-semibold text-neutral-800 dark:text-neutral-100">
                  {tc.name}
                </span>
                {tc.is_error && (
                  <span className="rounded bg-red-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-red-700 dark:text-red-300">
                    {t("reader.toolError")}
                  </span>
                )}
              </div>
              {tc.input_summary && (
                <div className="mt-1">
                  <span className="mr-1.5 text-[10px] font-medium uppercase text-neutral-400">
                    {t("reader.toolInput")}
                  </span>
                  <code className="break-all font-mono text-[11px] text-neutral-600 dark:text-neutral-300">
                    {tc.input_summary}
                  </code>
                </div>
              )}
              {tc.output_summary && (
                <div className="mt-1">
                  <span className="mr-1.5 text-[10px] font-medium uppercase text-neutral-400">
                    {t("reader.toolOutput")}
                  </span>
                  <code className="break-all font-mono text-[11px] text-neutral-500 dark:text-neutral-400">
                    {tc.output_summary}
                  </code>
                </div>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
});

const imageDataUrlCache = new Map<string, string | null>();

function imageBasename(pathOrDataUrl: string): string {
  if (pathOrDataUrl.startsWith("data:image/")) {
    return "image";
  }
  const normalized = pathOrDataUrl.replace(/\\/g, "/");
  const idx = normalized.lastIndexOf("/");
  return idx >= 0 ? normalized.slice(idx + 1) : normalized;
}

interface TurnUserImagesProps {
  images: string[];
  onOpenPreview: (src: string, name: string) => void;
}

const TurnUserImages = memo(function TurnUserImages({
  images,
  onOpenPreview,
}: TurnUserImagesProps) {
  const { t } = useI18n();
  const [resolved, setResolved] = useState<Record<string, string | null>>(() => {
    const initial: Record<string, string | null> = {};
    for (const src of images) {
      if (src.startsWith("data:image/")) {
        initial[src] = src;
      } else if (imageDataUrlCache.has(src)) {
        initial[src] = imageDataUrlCache.get(src) ?? null;
      }
    }
    return initial;
  });

  useEffect(() => {
    let cancelled = false;
    const pending = images.filter(
      (src) => !src.startsWith("data:image/") && !imageDataUrlCache.has(src),
    );

    if (pending.length === 0) {
      const synced: Record<string, string | null> = {};
      for (const src of images) {
        synced[src] = src.startsWith("data:image/")
          ? src
          : (imageDataUrlCache.get(src) ?? null);
      }
      setResolved(synced);
      return;
    }

    for (const src of pending) {
      void tauriApi
        .readLocalImage(src)
        .then((dataUrl) => {
          imageDataUrlCache.set(src, dataUrl);
          if (!cancelled) {
            setResolved((prev) => ({ ...prev, [src]: dataUrl }));
          }
        })
        .catch(() => {
          imageDataUrlCache.set(src, null);
          if (!cancelled) {
            setResolved((prev) => ({ ...prev, [src]: null }));
          }
        });
    }

    return () => {
      cancelled = true;
    };
  }, [images]);

  if (images.length === 0) {
    return null;
  }

  return (
    <div
      data-nf-ignore-anchor="true"
      data-testid="turn-user-images"
      className="mt-2.5 flex flex-wrap gap-2"
    >
      {images.map((rawSrc, idx) => {
        const name = imageBasename(rawSrc);
        const hasLoaded = Object.prototype.hasOwnProperty.call(resolved, rawSrc);
        const dataUrl = resolved[rawSrc];

        if (!hasLoaded) {
          return (
            <div
              key={`${rawSrc}-${idx}`}
              className="h-20 w-28 animate-pulse rounded-lg border nf-border bg-black/[0.06] dark:bg-white/[0.08]"
            />
          );
        }

        if (!dataUrl) {
          return (
            <span
              key={`${rawSrc}-${idx}`}
              title={rawSrc}
              className="inline-flex items-center gap-1 rounded-md border nf-border bg-black/[0.03] px-2 py-1 text-[11px] text-neutral-500 dark:bg-white/[0.05] dark:text-neutral-400"
            >
              <span>🖼</span>
              <span className="max-w-[220px] truncate">
                {t("reader.imageUnavailable", { name })}
              </span>
            </span>
          );
        }

        return (
          <button
            key={`${rawSrc}-${idx}`}
            type="button"
            onClick={() => onOpenPreview(dataUrl, name)}
            title={name}
            className="group relative overflow-hidden rounded-lg border nf-border bg-black/[0.04] transition-transform hover:scale-[1.01] focus:outline-none focus:ring-2 focus:ring-blue-500/40 dark:bg-white/[0.05]"
          >
            <img
              src={dataUrl}
              alt={t("reader.imagePreviewAlt", { index: idx + 1 })}
              className="block max-h-44 max-w-[260px] object-contain"
              loading="lazy"
            />
          </button>
        );
      })}
    </div>
  );
});

const TurnModifiedFilesCard = memo(function TurnModifiedFilesCard({
  turnId,
  turnIndex,
  files,
  onOpenLocalFile,
}: {
  turnId: string;
  turnIndex: number;
  files: ModifiedFileSummary[];
  onOpenLocalFile?: (
    path: string,
    lineStart?: number,
    lineEnd?: number,
    options?: OpenLocalFileOptions,
  ) => void;
}) {
  const { t } = useI18n();
  const [expanded, setExpanded] = useState(false);

  const totalAdded = files.reduce((sum, f) => sum + f.added_lines, 0);
  const totalRemoved = files.reduce((sum, f) => sum + f.removed_lines, 0);
  const label =
    files.length === 1
      ? t("reader.filesChangedSingle")
      : t("reader.filesChangedPlural", { count: files.length });

  return (
    <div
      data-testid={`turn-modified-files-${turnId}`}
      className="mt-4 overflow-hidden rounded-xl border nf-border bg-black/[0.025] dark:bg-white/[0.035]"
    >
      <div className="flex items-center justify-between gap-2 px-3 py-2">
        <button
          type="button"
          aria-expanded={expanded}
          data-testid={`turn-modified-files-toggle-${turnId}`}
          onClick={() => setExpanded((prev) => !prev)}
          className="flex min-w-0 flex-1 items-center gap-2 text-left text-xs"
        >
          <span className="font-medium text-neutral-700 dark:text-neutral-200">
            {label}
          </span>
          {(totalAdded > 0 || totalRemoved > 0) && (
            <span className="flex items-center gap-1 font-mono text-[11px] font-semibold">
              {totalAdded > 0 && (
                <span className="text-emerald-600 dark:text-emerald-400">
                  +{totalAdded}
                </span>
              )}
              {totalRemoved > 0 && (
                <span className="text-red-600 dark:text-red-400">
                  -{totalRemoved}
                </span>
              )}
            </span>
          )}
          <span
            aria-hidden="true"
            className="text-[11px] text-neutral-400 transition-transform"
          >
            {expanded ? "▾" : "▸"}
          </span>
        </button>

        {onOpenLocalFile && files.length > 0 && (
          <button
            type="button"
            data-testid={`turn-modified-files-review-${turnId}`}
            onClick={() => {
              setExpanded(true);
              const first = files[0];
              onOpenLocalFile(first.path, undefined, undefined, {
                turnDiff: first.diff_preview ?? null,
                turnIndex,
                preferredMode: "diff",
              });
            }}
            className="shrink-0 rounded-lg border nf-border bg-white/80 px-2.5 py-1 text-[11px] font-medium text-neutral-700 transition-colors hover:bg-white hover:text-neutral-950 dark:bg-neutral-800/80 dark:text-neutral-200 dark:hover:bg-neutral-800"
          >
            {t("reader.reviewFiles")}
          </button>
        )}
      </div>

      {expanded && (
        <div className="divide-y divide-black/[0.05] border-t nf-border dark:divide-white/[0.06]">
          {files.map((file) => {
            const badge =
              file.kind === "created"
                ? { text: "A", cls: "bg-emerald-500/15 text-emerald-700 dark:text-emerald-300" }
                : file.kind === "deleted"
                  ? { text: "D", cls: "bg-red-500/15 text-red-700 dark:text-red-300" }
                  : { text: "M", cls: "bg-blue-500/15 text-blue-700 dark:text-blue-300" };
            return (
              <button
                key={file.path}
                type="button"
                data-testid={`modified-file-item-${file.display_path}`}
                onClick={() =>
                  onOpenLocalFile?.(file.path, undefined, undefined, {
                    turnDiff: file.diff_preview ?? null,
                    turnIndex,
                    preferredMode: "diff",
                  })
                }
                className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-xs transition-colors hover:bg-black/[0.035] dark:hover:bg-white/[0.05]"
              >
                <span
                  className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded font-mono text-[9.5px] font-bold ${badge.cls}`}
                >
                  {badge.text}
                </span>
                <span className="min-w-0 flex-1 truncate font-mono text-[11.5px] text-neutral-700 dark:text-neutral-200">
                  {file.display_path}
                </span>
                <span className="flex shrink-0 items-center gap-1 font-mono text-[10.5px] font-medium">
                  {file.added_lines > 0 && (
                    <span className="text-emerald-600 dark:text-emerald-400">
                      +{file.added_lines}
                    </span>
                  )}
                  {file.removed_lines > 0 && (
                    <span className="text-red-600 dark:text-red-400">
                      -{file.removed_lines}
                    </span>
                  )}
                </span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
});

interface TurnArticleProps {
  turn: Turn;
  isExpanded: boolean;
  onToggleExpand: (turnId: string) => void;
  turnAnnotations: Annotation[];
  turnBookmarks: Bookmark[];
  pendingAnchor: TextAnchor | null;
  annotationNumberById: Record<string, number>;
  activeAnnotationId: string | null;
  activeBookmarkId: string | null;
  scrollRequestNonce: number;
  loadedSteps?: TurnStepsPayload;
  onSelectAnnotation: (annotationId: string) => void;
  onSelectBookmark?: (bookmarkId: string) => void;
  onSelectionCapture: (container: HTMLElement, turnId: string) => void;
  onOpenBranchModal: (turn: Turn) => void;
  onLoadTurnSteps?: (turnId: string) => Promise<void>;
  onOpenImagePreview: (src: string, name: string) => void;
  onOpenExternalUrl?: (url: string) => void;
  onOpenLocalFile?: (
    path: string,
    lineStart?: number,
    lineEnd?: number,
    options?: OpenLocalFileOptions,
  ) => void;
}

const TurnArticle = memo(function TurnArticle({
  turn,
  isExpanded,
  onToggleExpand,
  turnAnnotations,
  turnBookmarks,
  pendingAnchor,
  annotationNumberById,
  activeAnnotationId,
  activeBookmarkId,
  scrollRequestNonce,
  loadedSteps,
  onSelectAnnotation,
  onSelectBookmark,
  onSelectionCapture,
  onOpenBranchModal,
  onLoadTurnSteps,
  onOpenImagePreview,
  onOpenExternalUrl,
  onOpenLocalFile,
}: TurnArticleProps) {
  const { t } = useI18n();
  const groups = useMemo(
    () => (isExpanded ? buildRenderGroups(turn) : []),
    [turn, isExpanded],
  );
  const cachePct = computeCachePercent(
    turn.last_context_tokens,
    turn.last_cache_read_tokens,
  );
  const ctxBadge =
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

  const hasLazyStepsBanner =
    isExpanded &&
    Boolean(turn.steps_lazy) &&
    ((turn.thinking_count ?? 0) > 0 || (turn.tool_call_count ?? 0) > 0) &&
    !groups.some((g) => g.kind === "steps");

  const handleRequestSteps = useCallback(async () => {
    if (onLoadTurnSteps) {
      await onLoadTurnSteps(turn.id);
    }
  }, [onLoadTurnSteps, turn.id]);

  const promptPreview = summarizeTurnPrompt(turn.user_text);

  return (
    <article
      id={`turn-${turn.id}`}
      data-turn-id={turn.id}
      data-turn-expanded={isExpanded ? "true" : "false"}
      className={
        isExpanded
          ? "scroll-mt-5"
          : "scroll-mt-5 rounded-lg border nf-border bg-black/[0.015] px-3 py-2 transition-colors hover:bg-black/[0.03] dark:bg-white/[0.02] dark:hover:bg-white/[0.04]"
      }
    >
      {/* Turn metadata header (click to expand/collapse) */}
      <div
        className={`flex flex-wrap items-center gap-2 ${
          isExpanded ? "mb-3 border-b nf-border pb-2" : ""
        }`}
      >
        <button
          type="button"
          aria-expanded={isExpanded}
          aria-label={
            isExpanded
              ? t("reader.collapseTurn", { index: turn.index })
              : t("reader.expandTurn", { index: turn.index })
          }
          data-testid={`turn-toggle-${turn.id}`}
          onClick={() => onToggleExpand(turn.id)}
          className="flex min-w-0 flex-1 items-center gap-2 text-left"
        >
          <span aria-hidden="true" className="shrink-0 text-[11px] text-neutral-400">
            {isExpanded ? "▾" : "▸"}
          </span>
          <span className="shrink-0 text-xs font-semibold text-neutral-800 dark:text-neutral-100">
            {t("reader.turnHeader", { index: turn.index })}
          </span>
          {!isExpanded && promptPreview && (
            <span className="min-w-0 flex-1 truncate text-xs text-neutral-500 dark:text-neutral-400">
              {promptPreview}
            </span>
          )}
          {isExpanded && (
            <>
              <span className="text-xs text-neutral-400">·</span>
              <span className="text-xs text-neutral-500 dark:text-neutral-400">
                {t("reader.assistantLabel")}
              </span>
            </>
          )}
        </button>

        {turnAnnotations.length > 0 && (
          <span className="shrink-0 rounded-full bg-amber-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-amber-800 dark:text-amber-300">
            {t("turnOutline.commentCount", { count: turnAnnotations.length })}
          </span>
        )}
        {turnBookmarks.length > 0 && (
          <span className="shrink-0 rounded-full bg-blue-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-blue-700 dark:text-blue-300">
            ★ {turnBookmarks.length}
          </span>
        )}
        {ctxBadge && (
          <span
            title={tooltip}
            className="shrink-0 rounded-md bg-black/[0.045] px-1.5 py-0.5 text-[10.5px] font-medium text-neutral-600 dark:bg-white/[0.07] dark:text-neutral-300"
          >
            {ctxBadge}
          </span>
        )}
        {turn.is_before_compaction && (
          <span className="shrink-0 rounded-md bg-violet-500/12 px-1.5 py-0.5 text-[10.5px] font-medium text-violet-700 dark:text-violet-300">
            {t("turnOutline.compactionBadge")}
          </span>
        )}
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            onOpenBranchModal(turn);
          }}
          className="shrink-0 rounded-md border nf-border px-2 py-0.5 text-[11px] font-medium text-neutral-600 transition-colors hover:bg-black/[0.04] hover:text-neutral-900 dark:text-neutral-300 dark:hover:bg-white/[0.07] dark:hover:text-neutral-50"
        >
          {t("reader.branchFromTurn", { index: turn.index })}
        </button>
      </div>

      {/* Lazily mount turn body & Markdown only when expanded */}
      {isExpanded && (
        <>
          {(turn.user_text.trim().length > 0 ||
            (turn.user_images && turn.user_images.length > 0)) && (
            <div className="mb-4 rounded-xl bg-black/[0.03] px-4 py-2.5 dark:bg-white/[0.045]">
              <div className="mb-0.5 text-[10.5px] font-semibold uppercase tracking-wide text-neutral-500 dark:text-neutral-400">
                {t("reader.userLabel")}
              </div>
              {turn.user_text.trim().length > 0 && (
                <p className="whitespace-pre-wrap text-[13.5px] leading-relaxed text-neutral-800 dark:text-neutral-200">
                  {turn.user_text}
                </p>
              )}
              {turn.user_images && turn.user_images.length > 0 && (
                <TurnUserImages
                  images={turn.user_images}
                  onOpenPreview={onOpenImagePreview}
                />
              )}
            </div>
          )}

          {turn.is_truncated && (
            <div className="mb-3 rounded-lg border border-amber-400/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-800 dark:text-amber-200">
              {t("reader.truncatedWarning")}
            </div>
          )}

          <div className="space-y-1">
          {hasLazyStepsBanner && (
            <CollapsedStepsPill
              thinkings={loadedSteps?.thinkings ?? []}
              toolCalls={loadedSteps?.tool_calls ?? []}
              lazyThinkingCount={turn.thinking_count ?? 0}
              lazyToolCallCount={turn.tool_call_count ?? 0}
              isLazy={!loadedSteps}
              onRequestLoad={handleRequestSteps}
            />
          )}
          {groups.map((group) =>
            group.kind === "steps" ? (
              <CollapsedStepsPill
                key={group.key}
                thinkings={group.thinkings}
                toolCalls={group.toolCalls}
              />
            ) : (
              <HighlightableProseBlock
                key={group.key}
                turnId={turn.id}
                text={group.text}
                isIntermediate={group.isIntermediate}
                annotations={turnAnnotations}
                bookmarks={turnBookmarks}
                pendingAnchor={pendingAnchor}
                annotationNumberById={annotationNumberById}
                activeAnnotationId={activeAnnotationId}
                activeBookmarkId={activeBookmarkId}
                scrollRequestNonce={scrollRequestNonce}
                onSelectAnnotation={onSelectAnnotation}
                onSelectBookmark={onSelectBookmark}
                onSelectionCapture={onSelectionCapture}
                onOpenExternalUrl={onOpenExternalUrl}
                onOpenLocalFile={onOpenLocalFile}
              />
            ),
          )}
          </div>

          {turn.modified_files && turn.modified_files.length > 0 && (
            <TurnModifiedFilesCard
              turnId={turn.id}
              turnIndex={turn.index}
              files={turn.modified_files}
              onOpenLocalFile={onOpenLocalFile}
            />
          )}
        </>
      )}
    </article>
  );
});

const EMPTY_ANNOTATIONS: Annotation[] = [];
const EMPTY_BOOKMARKS: Bookmark[] = [];

export const MarkdownReader = memo(function MarkdownReader({
  session,
  turns,
  totalTurns,
  hasEarlierTurns = false,
  hasLaterTurns = false,
  isLoadingTurnWindow = false,
  loadedStepsByTurn,
  annotations,
  bookmarks = EMPTY_BOOKMARKS,
  activeTurnId = null,
  activeAnnotationId,
  activeBookmarkId = null,
  autoExpandOnScroll = false,
  closePopoverOnOutsideClick = false,
  findQuery = "",
  scrollRequestNonce = 0,
  isLoading = false,
  onCreateAnnotation,
  onCreateBookmark,
  onSelectAnnotation,
  onSelectBookmark,
  onActiveTurnChange,
  onOpenBranchModal,
  onLoadEarlierTurns,
  onLoadNewerTurns,
  onJumpToLatest,
  onRefreshSession,
  isRefreshing = false,
  onLoadTurnSteps,
  onOpenExternalUrl,
  onOpenLocalFile,
  onPopoverOpenChange,
  scrollContainerRef,
}: MarkdownReaderProps) {
  const { t } = useI18n();
  const [pendingSelection, setPendingSelection] = useState<PendingSelection | null>(
    null,
  );
  // By default only the latest turn is expanded; earlier turns stay collapsed until opened.
  const [turnOpenOverrides, setTurnOpenOverrides] = useState<Record<string, boolean>>({});
  const [showScrollToBottom, setShowScrollToBottom] = useState(false);
  const [lightboxImage, setLightboxImage] = useState<{ src: string; name: string } | null>(
    null,
  );
  const lastScrollSpyTurnRef = useRef<string | null>(null);
  const prevScrollNonceRef = useRef<number>(scrollRequestNonce);
  const scrollSpyRafRef = useRef<number | null>(null);
  const programmaticScrollUntilRef = useRef<number>(0);
  const activeTurnIdRef = useRef<string | null>(activeTurnId);
  activeTurnIdRef.current = activeTurnId;

  const handleOpenImagePreview = useCallback((src: string, name: string) => {
    setLightboxImage({ src, name });
  }, []);

  useEffect(() => {
    if (!lightboxImage) {
      return;
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        setLightboxImage(null);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [lightboxImage]);

  useEffect(() => {
    onPopoverOpenChange?.(pendingSelection !== null);
  }, [pendingSelection, onPopoverOpenChange]);

  useEffect(() => {
    setPendingSelection(null);
    setTurnOpenOverrides({});
    setShowScrollToBottom(false);
    setLightboxImage(null);
    lastScrollSpyTurnRef.current = null;
  }, [session?.id]);

  // Suppress scroll-spy briefly after explicit programmatic scroll requests (outline/locate clicks),
  // and expand the explicitly targeted turn so the located passage/turn is visible.
  useEffect(() => {
    if (scrollRequestNonce !== prevScrollNonceRef.current) {
      prevScrollNonceRef.current = scrollRequestNonce;
      lastScrollSpyTurnRef.current = null;
      programmaticScrollUntilRef.current = Date.now() + 450;
      if (activeTurnIdRef.current) {
        const targetId = activeTurnIdRef.current;
        setTurnOpenOverrides((prev) =>
          prev[targetId] === true ? prev : { ...prev, [targetId]: true },
        );
      }
    }
  }, [scrollRequestNonce]);

  useEffect(() => {
    return () => {
      if (scrollSpyRafRef.current !== null) {
        cancelAnimationFrame(scrollSpyRafRef.current);
      }
    };
  }, []);

  // Optional auto-expand on scroll (default OFF): only expands turns passed by passive scroll
  // when the user explicitly enables `autoExpandOnScroll` in Settings.
  useEffect(() => {
    if (!autoExpandOnScroll || !activeTurnId) {
      return;
    }
    setTurnOpenOverrides((prev) =>
      prev[activeTurnId] === true ? prev : { ...prev, [activeTurnId]: true },
    );
  }, [autoExpandOnScroll, activeTurnId]);

  useEffect(() => {
    if (hasLaterTurns) {
      setShowScrollToBottom(true);
    }
  }, [hasLaterTurns]);

  const latestTurnId = turns.length > 0 ? turns[turns.length - 1].id : null;

  const handleToggleTurnExpand = useCallback(
    (turnId: string) => {
      let nextOpen = false;
      setTurnOpenOverrides((prev) => {
        const currentlyOpen = prev[turnId] ?? (turnId === latestTurnId);
        nextOpen = !currentlyOpen;
        return { ...prev, [turnId]: nextOpen };
      });
      if (nextOpen && onActiveTurnChange) {
        lastScrollSpyTurnRef.current = null;
        onActiveTurnChange(turnId);
      }
    },
    [latestTurnId, onActiveTurnChange],
  );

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

  const annotationNumberById = useMemo(() => {
    const map: Record<string, number> = {};
    draftAnnotations.forEach((ann, idx) => {
      map[ann.id] = idx + 1;
    });
    return map;
  }, [draftAnnotations]);

  const annotationsByTurn = useMemo(() => {
    const map: Record<string, Annotation[]> = {};
    const sentAnnotations = sortDraftAnnotations(
      annotations.filter((ann) => ann.status === "sent"),
      turnIndexById,
    );
    for (const ann of [...draftAnnotations, ...sentAnnotations]) {
      const list = map[ann.turn_id] ?? [];
      list.push(ann);
      map[ann.turn_id] = list;
    }
    return map;
  }, [annotations, draftAnnotations, turnIndexById]);

  const bookmarksByTurn = useMemo(() => {
    const map: Record<string, Bookmark[]> = {};
    for (const bm of bookmarks) {
      const list = map[bm.turn_id] ?? [];
      list.push(bm);
      map[bm.turn_id] = list;
    }
    return map;
  }, [bookmarks]);

  const handleSelectionCapture = useCallback(
    (container: HTMLElement, turnId: string) => {
      const selection = window.getSelection();
      if (!selection || selection.rangeCount === 0 || selection.isCollapsed) {
        return;
      }
      const range = selection.getRangeAt(0);
      const localAnchor = captureTextAnchor(container, range, turnId);
      if (!localAnchor) {
        return;
      }
      const { blockBase } = getTurnProseLayout(container, turnId);
      const anchor: TextAnchor = {
        ...localAnchor,
        start_offset: localAnchor.start_offset + blockBase,
        end_offset: localAnchor.end_offset + blockBase,
      };
      const rect =
        typeof range.getBoundingClientRect === "function"
          ? range.getBoundingClientRect()
          : null;
      setPendingSelection({
        anchor,
        position: {
          top: rect && rect.bottom > 0 ? rect.bottom + 8 : 120,
          left: rect && rect.left > 0 ? rect.left : 280,
        },
      });
    },
    [],
  );

  const handleSaveComment = useCallback(
    (body: string) => {
      if (!pendingSelection) {
        return;
      }
      onCreateAnnotation(pendingSelection.anchor, body);
      setPendingSelection(null);
      window.getSelection()?.removeAllRanges();
    },
    [pendingSelection, onCreateAnnotation],
  );

  const handleSaveBookmark = useCallback(
    (note: string) => {
      if (!pendingSelection || !onCreateBookmark) {
        return;
      }
      onCreateBookmark(pendingSelection.anchor, note);
      setPendingSelection(null);
      window.getSelection()?.removeAllRanges();
    },
    [pendingSelection, onCreateBookmark],
  );

  const handleCancelComment = useCallback(() => {
    setPendingSelection(null);
  }, []);

  const handleScrollToBottom = useCallback(() => {
    if (hasLaterTurns && onJumpToLatest) {
      onJumpToLatest();
      return;
    }
    const el = scrollContainerRef?.current;
    if (el) {
      programmaticScrollUntilRef.current = Date.now() + 450;
      if (typeof el.scrollTo === "function") {
        el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
      } else {
        el.scrollTop = el.scrollHeight;
      }
    }
    if (latestTurnId && onActiveTurnChange) {
      onActiveTurnChange(latestTurnId);
    }
    setShowScrollToBottom(false);
  }, [hasLaterTurns, onJumpToLatest, scrollContainerRef, latestTurnId, onActiveTurnChange]);

  const handleScroll = useCallback(
    (event: React.UIEvent<HTMLDivElement>) => {
      const el = event.currentTarget;
      const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
      setShowScrollToBottom(hasLaterTurns || distanceFromBottom > 180);

      // Update activeTurnId to follow the turn currently near the upper viewport reading line.
      if (onActiveTurnChange && Date.now() >= programmaticScrollUntilRef.current) {
        const detectActiveTurn = () => {
          scrollSpyRafRef.current = null;
          const containerRect = el.getBoundingClientRect();
          if (containerRect.height <= 0) {
            return;
          }
          const anchorY = containerRect.top + Math.min(120, containerRect.height * 0.25);
          const articles = el.querySelectorAll<HTMLElement>('article[id^="turn-"]');
          if (articles.length === 0) {
            return;
          }
          const distFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
          let candidateId: string | null = null;
          if (!hasEarlierTurns && el.scrollTop <= 16) {
            candidateId = articles[0].id.slice("turn-".length);
          } else if (!hasLaterTurns && distFromBottom <= 24) {
            candidateId = articles[articles.length - 1].id.slice("turn-".length);
          } else {
            for (const article of articles) {
              const rect = article.getBoundingClientRect();
              const turnId = article.id.slice("turn-".length);
              if (!candidateId) {
                candidateId = turnId;
              }
              if (rect.top <= anchorY) {
                candidateId = turnId;
              } else {
                break;
              }
            }
          }
          if (candidateId && candidateId !== activeTurnIdRef.current) {
            lastScrollSpyTurnRef.current = candidateId;
            onActiveTurnChange(candidateId);
          }
        };

        if (scrollSpyRafRef.current === null) {
          scrollSpyRafRef.current = requestAnimationFrame(detectActiveTurn);
        }
      }

      if (isLoadingTurnWindow) {
        return;
      }
      if (hasEarlierTurns && onLoadEarlierTurns && el.scrollTop <= 80) {
        onLoadEarlierTurns();
      } else if (
        hasLaterTurns &&
        onLoadNewerTurns &&
        el.scrollTop + el.clientHeight >= el.scrollHeight - 80
      ) {
        onLoadNewerTurns();
      }
    },
    [
      onActiveTurnChange,
      isLoadingTurnWindow,
      hasEarlierTurns,
      hasLaterTurns,
      onLoadEarlierTurns,
      onLoadNewerTurns,
    ],
  );

  const normalizedFindQuery = findQuery.trim().toLowerCase();
  const findExpandedTurnIds = useMemo(() => {
    const ids = new Set<string>();
    if (!normalizedFindQuery) {
      return ids;
    }
    for (const turn of turns) {
      if (ids.size >= 20) {
        break;
      }
      if (
        turn.user_text.toLowerCase().includes(normalizedFindQuery) ||
        turn.assistant_markdown.toLowerCase().includes(normalizedFindQuery)
      ) {
        ids.add(turn.id);
      }
    }
    return ids;
  }, [turns, normalizedFindQuery]);

  const windowFirstIndex = turns[0]?.index ?? 0;
  const windowLastIndex = turns[turns.length - 1]?.index ?? 0;
  const effectiveTotalTurns = totalTurns ?? turns.length;

  return (
    <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
      <div
        ref={scrollContainerRef}
        data-testid="reader-scroll-container"
        onScroll={handleScroll}
        className="nf-scroll min-h-0 flex-1 overflow-y-auto px-7 py-6"
      >
        {!session ? (
          <div className="flex h-full items-center justify-center text-sm text-neutral-500">
            {t("reader.empty")}
          </div>
        ) : isLoading && turns.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center gap-2 text-sm text-neutral-500">
            <div className="h-4 w-4 animate-spin rounded-full border-2 border-neutral-400 border-t-transparent" />
            <span>{t("reader.loading")}</span>
          </div>
        ) : (
          <div
            className={`mx-auto max-w-[740px] space-y-8 pb-16 transition-opacity ${
              isLoading ? "opacity-60" : ""
            }`}
          >
            {hasEarlierTurns && (
              <div className="flex items-center justify-between rounded-lg border nf-border bg-black/[0.025] px-3 py-2 text-xs dark:bg-white/[0.035]">
                <span className="text-neutral-500 dark:text-neutral-400">
                  {t("reader.windowStatus", {
                    start: windowFirstIndex,
                    end: windowLastIndex,
                    total: effectiveTotalTurns,
                  })}
                </span>
                <button
                  type="button"
                  data-testid="load-earlier-turns-btn"
                  disabled={isLoadingTurnWindow}
                  onClick={() => onLoadEarlierTurns?.()}
                  className="rounded-md border nf-border bg-white/80 px-2.5 py-1 text-[11.5px] font-medium text-neutral-700 transition-colors hover:bg-white disabled:opacity-50 dark:bg-neutral-800 dark:text-neutral-200 dark:hover:bg-neutral-700"
                >
                  {isLoadingTurnWindow
                    ? t("reader.loadingTurns")
                    : t("reader.loadEarlier", { count: 15 })}
                </button>
              </div>
            )}

            {turns.map((turn) => {
              const turnAnnotations = annotationsByTurn[turn.id] ?? EMPTY_ANNOTATIONS;
              const turnBookmarks = bookmarksByTurn[turn.id] ?? EMPTY_BOOKMARKS;
              const isExpanded =
                findExpandedTurnIds.has(turn.id) ||
                (turnOpenOverrides[turn.id] ?? turn.id === latestTurnId);

              return (
                <TurnArticle
                  key={turn.id}
                  turn={turn}
                  isExpanded={isExpanded}
                  onToggleExpand={handleToggleTurnExpand}
                  turnAnnotations={turnAnnotations}
                  turnBookmarks={turnBookmarks}
                  pendingAnchor={
                    pendingSelection?.anchor.turn_id === turn.id
                      ? pendingSelection.anchor
                      : null
                  }
                  annotationNumberById={annotationNumberById}
                  activeAnnotationId={activeAnnotationId}
                  activeBookmarkId={activeBookmarkId}
                  scrollRequestNonce={scrollRequestNonce}
                  loadedSteps={loadedStepsByTurn?.[turn.id]}
                  onSelectAnnotation={onSelectAnnotation}
                  onSelectBookmark={onSelectBookmark}
                  onSelectionCapture={handleSelectionCapture}
                  onOpenBranchModal={onOpenBranchModal}
                  onLoadTurnSteps={onLoadTurnSteps}
                  onOpenImagePreview={handleOpenImagePreview}
                  onOpenExternalUrl={onOpenExternalUrl}
                  onOpenLocalFile={onOpenLocalFile}
                />
              );
            })}

            {hasLaterTurns && (
              <div className="flex items-center justify-between rounded-lg border nf-border bg-black/[0.025] px-3 py-2 text-xs dark:bg-white/[0.035]">
                <span className="text-neutral-500 dark:text-neutral-400">
                  {t("reader.windowStatus", {
                    start: windowFirstIndex,
                    end: windowLastIndex,
                    total: effectiveTotalTurns,
                  })}
                </span>
                <button
                  type="button"
                  data-testid="load-newer-turns-btn"
                  disabled={isLoadingTurnWindow}
                  onClick={() => onLoadNewerTurns?.()}
                  className="rounded-md border nf-border bg-white/80 px-2.5 py-1 text-[11.5px] font-medium text-neutral-700 transition-colors hover:bg-white disabled:opacity-50 dark:bg-neutral-800 dark:text-neutral-200 dark:hover:bg-neutral-700"
                >
                  {isLoadingTurnWindow
                    ? t("reader.loadingTurns")
                    : t("reader.loadNewer", { count: 15 })}
                </button>
              </div>
            )}
          </div>
        )}
      </div>

      {session && turns.length > 0 && (
        <div className="absolute bottom-5 right-6 z-20 flex flex-col items-end gap-2">
          {onRefreshSession && (
            <button
              type="button"
              data-testid="refresh-session-btn"
              aria-label={t("reader.refreshSession")}
              title={t("reader.refreshSession")}
              disabled={isRefreshing}
              onClick={() => void onRefreshSession()}
              className="inline-flex items-center gap-1.5 rounded-full border nf-border bg-white/95 px-3 py-1.5 text-xs font-medium text-neutral-700 shadow-lg backdrop-blur-md transition-all hover:bg-white hover:text-neutral-950 disabled:cursor-wait disabled:opacity-70 dark:bg-neutral-800/95 dark:text-neutral-200 dark:hover:bg-neutral-800 dark:hover:text-white"
            >
              <span
                aria-hidden="true"
                className={
                  isRefreshing ? "inline-block animate-spin" : "inline-block"
                }
              >
                ↻
              </span>
              <span>{t("reader.refreshSession")}</span>
            </button>
          )}
          {showScrollToBottom && (
            <button
              type="button"
              data-testid="scroll-to-bottom-btn"
              aria-label={t("reader.scrollToBottom")}
              onClick={handleScrollToBottom}
              className="inline-flex items-center gap-1.5 rounded-full border nf-border bg-white/95 px-3 py-1.5 text-xs font-medium text-neutral-700 shadow-lg backdrop-blur-md transition-all hover:bg-white hover:text-neutral-950 dark:bg-neutral-800/95 dark:text-neutral-200 dark:hover:bg-neutral-800 dark:hover:text-white"
            >
              <span aria-hidden="true">↓</span>
              <span>{t("reader.scrollToBottom")}</span>
            </button>
          )}
        </div>
      )}

      {pendingSelection && (
        <CommentPopover
          mode="add"
          quote={pendingSelection.anchor.quote}
          position={pendingSelection.position}
          closeOnOutsideClick={closePopoverOnOutsideClick}
          onSave={handleSaveComment}
          onSaveBookmark={onCreateBookmark ? handleSaveBookmark : undefined}
          onCancel={handleCancelComment}
        />
      )}

      {lightboxImage && (
        <div
          role="dialog"
          aria-modal="true"
          data-testid="image-lightbox"
          onClick={() => setLightboxImage(null)}
          className="fixed inset-0 z-50 flex flex-col items-center justify-center bg-black/80 p-6 backdrop-blur-xs"
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="relative flex max-h-[90vh] max-w-[92vw] flex-col items-center gap-2"
          >
            <button
              type="button"
              onClick={() => setLightboxImage(null)}
              aria-label={t("reader.imageLightboxClose")}
              className="self-end rounded-md bg-white/15 px-2.5 py-1 text-xs font-medium text-white transition-colors hover:bg-white/25"
            >
              {t("reader.imageLightboxClose")}
            </button>
            <img
              src={lightboxImage.src}
              alt={lightboxImage.name}
              className="max-h-[82vh] max-w-[90vw] rounded-lg object-contain shadow-2xl"
            />
            {lightboxImage.name && (
              <div className="max-w-[80vw] truncate text-xs text-white/80">
                {lightboxImage.name}
              </div>
            )}
          </div>
        </div>
      )}
    </main>
  );
});
