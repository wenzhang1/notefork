import {
  Component,
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ErrorInfo,
  type ReactNode,
} from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import rehypeHighlight from "rehype-highlight";
import hljs from "highlight.js/lib/common";
import { useI18n } from "../i18n";
import {
  captureTextAnchor,
  getAnchorableTextContent,
  isIgnoredAnchorNode,
  resolveAnchorRange,
  type TextAnchor,
} from "../lib/anchorEngine";
import {
  makeFileTurnId,
  parseMarkdownLink,
  stableTextHash,
  toSubscriptNumber,
} from "../lib/formatters";
import { tauriApi } from "../lib/tauriApi";
import { CommentPopover } from "./CommentPopover";
import type { Annotation, Bookmark, LocalFileContent } from "../types/domain";

export interface FileViewerProps {
  file: LocalFileContent | null;
  fallbackPath?: string;
  fallbackDisplayPath?: string;
  isLoading: boolean;
  error: string | null;
  targetLineStart?: number;
  targetLineEnd?: number;
  turnDiff?: string | null;
  turnIndex?: number;
  preferredMode?: "preview" | "source" | "diff";
  scrollRequestNonce: number;
  annotations: Annotation[];
  bookmarks: Bookmark[];
  annotationNumberById: Record<string, number>;
  activeAnnotationId: string | null;
  activeBookmarkId: string | null;
  onCreateAnnotation: (anchor: TextAnchor, body: string) => void;
  onCreateBookmark?: (anchor: TextAnchor, note: string) => void;
  onSelectAnnotation: (annotationId: string) => void;
  onSelectBookmark?: (bookmarkId: string) => void;
  onOpenExternalUrl?: (url: string) => void;
  onOpenLocalFile?: (path: string, lineStart?: number, lineEnd?: number) => void;
  onReload: () => void;
  onRevealInFinder?: () => void;
  onPopoverOpenChange?: (open: boolean) => void;
}

type FileViewMode = "preview" | "source" | "diff";

interface PendingSelection {
  anchor: TextAnchor;
  position: { top: number; left: number };
}

type HighlightVariant = "draft" | "sent" | "bookmark";

interface TextSegment {
  node: Text;
  start: number;
  end: number;
}

// Track only Text nodes created by our own splitText() calls so cleanup can
// merge them back without ever calling container.normalize() on React-owned
// sibling Text nodes (which breaks React's insertBefore anchors on async children).
const FILE_SPLIT_TEXT_NODES = new WeakSet<Text>();

function clearFileHighlights(container: HTMLElement): void {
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
        FILE_SPLIT_TEXT_NODES.has(child as Text) &&
        child.previousSibling?.nodeType === Node.TEXT_NODE
      ) {
        (child.previousSibling as Text).appendData((child as Text).data);
        FILE_SPLIT_TEXT_NODES.delete(child as Text);
        parent.removeChild(child);
      }
      child = next;
    }
  });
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

function applyFileHighlightRange(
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

  for (let i = overlapping.length - 1; i >= 0; i -= 1) {
    const seg = overlapping[i];
    const localStart = Math.max(0, rangeStart - seg.start);
    const localEnd = Math.min(seg.node.data.length, rangeEnd - seg.start);
    if (localStart >= localEnd) {
      continue;
    }
    let targetNode = seg.node;
    if (localEnd < targetNode.data.length) {
      FILE_SPLIT_TEXT_NODES.add(targetNode.splitText(localEnd));
    }
    if (localStart > 0) {
      targetNode = targetNode.splitText(localStart);
      FILE_SPLIT_TEXT_NODES.add(targetNode);
    }

    const mark = container.ownerDocument.createElement("mark");
    mark.setAttribute("data-nf-mark", itemId);
    if (variant !== "draft") {
      mark.setAttribute("data-nf-status", variant);
    }
    const baseClass =
      variant === "sent"
        ? "nf-highlight nf-highlight-sent"
        : variant === "bookmark"
          ? "nf-highlight nf-highlight-bookmark"
          : "nf-highlight";
    mark.className = isActive ? `${baseClass} nf-highlight-active` : baseClass;
    mark.addEventListener("click", (e) => {
      e.stopPropagation();
      onSelect(itemId);
    });

    targetNode.parentNode?.insertBefore(mark, targetNode);
    mark.appendChild(targetNode);

    if (!lastMark) {
      lastMark = mark;
    }
    firstMark = mark;
  }

  if (lastMark) {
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
          : toSubscriptNumber(displayNumber ?? 1);
    badge.addEventListener("click", (e) => {
      e.stopPropagation();
      onSelect(itemId);
    });
    lastMark.parentNode?.insertBefore(badge, lastMark.nextSibling);
  }

  return firstMark;
}

function safeUrlTransform(url: string): string {
  const trimmed = url.trim();
  if (/^(javascript|vbscript|data):/i.test(trimmed)) {
    return "";
  }
  return trimmed;
}

const MARKDOWN_SANITIZE_SCHEMA = {
  ...defaultSchema,
  attributes: {
    ...defaultSchema.attributes,
    div: [...(defaultSchema.attributes?.div ?? []), "align"],
    p: [...(defaultSchema.attributes?.p ?? []), "align"],
    h1: [...(defaultSchema.attributes?.h1 ?? []), "align"],
    h2: [...(defaultSchema.attributes?.h2 ?? []), "align"],
    h3: [...(defaultSchema.attributes?.h3 ?? []), "align"],
    img: [...(defaultSchema.attributes?.img ?? []), "width", "height", "align"],
    a: [...(defaultSchema.attributes?.a ?? []), "id", "name"],
  },
};

const HLJS_LANG_MAP: Record<string, string> = {
  typescript: "typescript",
  tsx: "typescript",
  javascript: "javascript",
  jsx: "javascript",
  rust: "rust",
  python: "python",
  go: "go",
  json: "json",
  yaml: "yaml",
  toml: "ini",
  css: "css",
  xml: "xml",
  bash: "bash",
  sql: "sql",
  java: "java",
  kotlin: "kotlin",
  swift: "swift",
  c: "c",
  cpp: "cpp",
  ruby: "ruby",
  php: "php",
  markdown: "markdown",
  diff: "diff",
};

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

function splitHighlightedHtmlByLine(html: string): string[] {
  const rawLines = html.split("\n");
  const openTagStack: string[] = [];
  const tagRegex = /<\/?span\b[^>]*>/gi;

  return rawLines.map((line) => {
    const prefix = openTagStack.join("");
    let match: RegExpExecArray | null;
    tagRegex.lastIndex = 0;
    while ((match = tagRegex.exec(line)) !== null) {
      const token = match[0];
      if (token.startsWith("</")) {
        openTagStack.pop();
      } else {
        openTagStack.push(token);
      }
    }
    const suffix = "</span>".repeat(openTagStack.length);
    return `${prefix}${line}${suffix}`;
  });
}

function highlightCodeLines(content: string, language: string): string[] {
  const normalized = content.replace(/\r\n/g, "\n");
  const hljsLang = HLJS_LANG_MAP[language.toLowerCase()];
  if (hljsLang && hljs.getLanguage(hljsLang)) {
    try {
      const highlighted = hljs.highlight(normalized, {
        language: hljsLang,
        ignoreIllegals: true,
      }).value;
      return splitHighlightedHtmlByLine(highlighted);
    } catch {
      // Fall back to escaped plain text lines below.
    }
  }
  return normalized.split("\n").map(escapeHtml);
}

function resolveRelativePath(baseFilePath: string, relativeSrc: string): string {
  const cleanSrc = relativeSrc.replace(/^file:\/\//i, "");
  if (cleanSrc.startsWith("/")) {
    return cleanSrc;
  }
  const dir = baseFilePath.replace(/\\/g, "/").replace(/\/[^/]+$/, "");
  const segments = `${dir}/${cleanSrc}`.split("/");
  const resolved: string[] = [];
  for (const seg of segments) {
    if (!seg || seg === ".") {
      continue;
    }
    if (seg === "..") {
      resolved.pop();
    } else {
      resolved.push(seg);
    }
  }
  return `/${resolved.join("/")}`;
}

const LocalMarkdownImage = memo(function LocalMarkdownImage({
  src,
  alt,
  baseFilePath,
  width,
  height,
}: {
  src?: string;
  alt?: string;
  baseFilePath: string;
  width?: string | number;
  height?: string | number;
}) {
  const isRemote = Boolean(src && /^(https?:|data:)/i.test(src));
  const [resolvedSrc, setResolvedSrc] = useState<string | null>(
    isRemote ? (src ?? null) : null,
  );

  useEffect(() => {
    if (!src) {
      setResolvedSrc(null);
      return;
    }
    if (/^(https?:|data:)/i.test(src)) {
      setResolvedSrc(src);
      return;
    }
    let cancelled = false;
    const fullPath = resolveRelativePath(baseFilePath, src);
    void tauriApi
      .readLocalImage(fullPath)
      .then((dataUrl) => {
        if (!cancelled) {
          setResolvedSrc(dataUrl);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setResolvedSrc(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [src, baseFilePath]);

  if (!resolvedSrc) {
    return <span data-nf-ignore-anchor="true" className="hidden" aria-hidden="true" />;
  }
  return (
    <img
      src={resolvedSrc}
      alt={alt ?? ""}
      width={width}
      height={height}
      className="inline-block max-w-full rounded"
    />
  );
});

class MarkdownPreviewBoundary extends Component<
  { resetKey: string; fallbackMessage: string; children: ReactNode },
  { hasError: boolean; errorText: string }
> {
  state = { hasError: false, errorText: "" };

  static getDerivedStateFromError(error: Error) {
    return { hasError: true, errorText: error.message || String(error) };
  }

  componentDidUpdate(prevProps: { resetKey: string }) {
    if (prevProps.resetKey !== this.props.resetKey && this.state.hasError) {
      this.setState({ hasError: false, errorText: "" });
    }
  }

  componentDidCatch(_error: Error, _info: ErrorInfo) {
    // Handled gracefully via fallback UI instead of unmounting the app.
  }

  render() {
    if (this.state.hasError) {
      return (
        <div
          role="alert"
          className="rounded-xl border border-amber-400/40 bg-amber-500/10 p-4 text-xs text-amber-800 dark:text-amber-200"
        >
          <p className="font-medium">{this.props.fallbackMessage}</p>
          {this.state.errorText && (
            <p className="mt-1 font-mono text-[11px] opacity-80">{this.state.errorText}</p>
          )}
        </div>
      );
    }
    return this.props.children;
  }
}

function findLineNumber(node: Node | null): number | undefined {
  let cur: Node | null = node;
  while (cur) {
    if (cur.nodeType === Node.ELEMENT_NODE) {
      const attr = (cur as HTMLElement).getAttribute("data-line-number");
      if (attr) {
        const parsed = Number(attr);
        if (Number.isInteger(parsed) && parsed > 0) {
          return parsed;
        }
      }
    }
    cur = cur.parentNode;
  }
  return undefined;
}

export const FileViewer = memo(function FileViewer({
  file,
  fallbackPath,
  fallbackDisplayPath,
  isLoading,
  error,
  targetLineStart,
  targetLineEnd,
  turnDiff,
  turnIndex,
  preferredMode,
  scrollRequestNonce,
  annotations,
  bookmarks,
  annotationNumberById,
  activeAnnotationId,
  activeBookmarkId,
  onCreateAnnotation,
  onCreateBookmark,
  onSelectAnnotation,
  onSelectBookmark,
  onOpenExternalUrl,
  onOpenLocalFile,
  onReload,
  onRevealInFinder,
  onPopoverOpenChange,
}: FileViewerProps) {
  const { t } = useI18n();
  const hasTurnDiff = Boolean(turnDiff && turnDiff.trim().length > 0);
  const hasGitDiff = Boolean(file?.git_diff && file.git_diff.trim().length > 0);
  const hasAnyDiff = hasTurnDiff || hasGitDiff;
  const [diffSource, setDiffSource] = useState<"turn" | "git">(() =>
    hasTurnDiff ? "turn" : "git",
  );
  const [viewMode, setViewMode] = useState<FileViewMode>(() => {
    if (preferredMode === "diff" && hasAnyDiff) {
      return "diff";
    }
    if (targetLineStart && targetLineStart > 0) {
      return "source";
    }
    if (file?.is_markdown) {
      return "preview";
    }
    return "source";
  });
  const [pendingSelection, setPendingSelection] = useState<PendingSelection | null>(null);
  const anchorContainerRef = useRef<HTMLDivElement | null>(null);
  const lineRefs = useRef<Record<number, HTMLDivElement | null>>({});
  const lastScrolledKeyRef = useRef<string>("");

  const effectivePath = file?.path ?? fallbackPath ?? "";
  const effectiveDisplayPath = file?.display_path ?? fallbackDisplayPath ?? effectivePath;
  const activeDiffText =
    diffSource === "turn"
      ? (turnDiff ?? file?.git_diff ?? null)
      : (file?.git_diff ?? turnDiff ?? null);

  // Reset mode when switching to a different file, jumping to line numbers, or opening a turn diff
  useEffect(() => {
    if (!file && !hasTurnDiff) {
      return;
    }
    setDiffSource(hasTurnDiff ? "turn" : "git");
    if (preferredMode === "diff" && hasAnyDiff) {
      setViewMode("diff");
    } else if (targetLineStart && targetLineStart > 0) {
      setViewMode("source");
    } else if (file) {
      setViewMode(file.is_markdown ? "preview" : "source");
    } else if (hasTurnDiff) {
      setViewMode("diff");
    }
    setPendingSelection(null);
  }, [
    file?.path,
    file?.is_markdown,
    targetLineStart,
    preferredMode,
    hasTurnDiff,
    hasAnyDiff,
    turnDiff,
    scrollRequestNonce,
  ]);

  useEffect(() => {
    onPopoverOpenChange?.(pendingSelection !== null);
  }, [pendingSelection, onPopoverOpenChange]);

  const contentHash = useMemo(
    () =>
      effectivePath
        ? stableTextHash(
            `${effectivePath}:${viewMode}:${viewMode === "diff" ? (activeDiffText ?? "") : (file?.content ?? "")}`,
          )
        : "",
    [effectivePath, viewMode, activeDiffText, file?.content],
  );

  // Scroll to requested line number in Source mode
  useEffect(() => {
    if (!file || viewMode !== "source" || !targetLineStart) {
      return;
    }
    const row = lineRefs.current[targetLineStart];
    row?.scrollIntoView?.({ behavior: "smooth", block: "center" });
  }, [file, viewMode, targetLineStart, scrollRequestNonce]);

  // Apply inline highlights for annotations & bookmarks in Preview, Source, and Diff modes
  useLayoutEffect(() => {
    const el = anchorContainerRef.current;
    if (!el || (!file && !hasTurnDiff)) {
      return;
    }
    const containerText = getAnchorableTextContent(el);
    type Candidate = {
      id: string;
      variant: HighlightVariant;
      priority: number;
      start: number;
      end: number;
    };

    const candidates: Candidate[] = [];
    for (const ann of annotations) {
      const match = resolveAnchorRange(containerText, ann);
      if (!match) {
        continue;
      }
      const isSent = ann.status === "sent";
      candidates.push({
        id: ann.id,
        variant: isSent ? "sent" : "draft",
        priority: isSent ? 2 : 0,
        start: match.start,
        end: match.end,
      });
    }
    for (const bm of bookmarks) {
      const match = resolveAnchorRange(containerText, bm);
      if (!match) {
        continue;
      }
      candidates.push({
        id: bm.id,
        variant: "bookmark",
        priority: 1,
        start: match.start,
        end: match.end,
      });
    }

    candidates.sort(
      (a, b) => a.priority - b.priority || a.start - b.start || a.end - b.end,
    );
    const accepted: Candidate[] = [];
    for (const candidate of candidates) {
      const overlaps = accepted.some(
        (item) => candidate.start < item.end && candidate.end > item.start,
      );
      if (!overlaps) {
        accepted.push(candidate);
      }
    }
    accepted.sort((a, b) => b.start - a.start);

    let activeMark: HTMLElement | null = null;
    for (const item of accepted) {
      const displayNum =
        item.variant === "draft" ? (annotationNumberById[item.id] ?? 1) : null;
      const isActive =
        item.variant === "bookmark"
          ? item.id === activeBookmarkId
          : item.id === activeAnnotationId;
      const firstMark = applyFileHighlightRange(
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
      clearFileHighlights(el);
    };
  }, [
    file,
    viewMode,
    annotations,
    bookmarks,
    annotationNumberById,
    activeAnnotationId,
    activeBookmarkId,
    scrollRequestNonce,
    onSelectAnnotation,
    onSelectBookmark,
    contentHash,
  ]);

  const handleMouseUp = useCallback(() => {
    const container = anchorContainerRef.current;
    if (!container || !effectivePath) {
      return;
    }
    const selection = window.getSelection();
    if (!selection || selection.rangeCount === 0 || selection.isCollapsed) {
      return;
    }
    const range = selection.getRangeAt(0);
    let lineStart: number | undefined;
    let lineEnd: number | undefined;
    if (viewMode === "source") {
      const startLn = findLineNumber(range.startContainer);
      const endLn = findLineNumber(range.endContainer);
      if (startLn !== undefined) {
        lineStart = endLn !== undefined ? Math.min(startLn, endLn) : startLn;
        lineEnd = endLn !== undefined ? Math.max(startLn, endLn) : startLn;
      }
    }
    const turnId = makeFileTurnId(effectivePath, lineStart, lineEnd);
    const anchor = captureTextAnchor(container, range, turnId);
    if (!anchor) {
      return;
    }
    const rect =
      typeof range.getBoundingClientRect === "function"
        ? range.getBoundingClientRect()
        : null;
    setPendingSelection({
      anchor,
      position: {
        top: rect && rect.bottom > 0 ? rect.bottom + 8 : 140,
        left: rect && rect.left > 0 ? rect.left : 280,
      },
    });
  }, [effectivePath, viewMode]);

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

  const highlightedSourceLines = useMemo(() => {
    if (!file) {
      return [];
    }
    return highlightCodeLines(file.content, file.language);
  }, [file]);

  const markdownComponents = useMemo<Components>(() => {
    const filePath = file?.path ?? "";
    return {
      img: ({ src, alt, width, height }) => (
        <LocalMarkdownImage
          src={src}
          alt={alt}
          width={width}
          height={height}
          baseFilePath={filePath}
        />
      ),
      a: ({ href, children, node: _node, ...rest }) => {
        const parsed = parseMarkdownLink(href);
        return (
          <a
            {...rest}
            href={href}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              if (!parsed) {
                return;
              }
              if (parsed.kind === "external") {
                onOpenExternalUrl?.(parsed.url);
              } else if (parsed.kind === "file") {
                onOpenLocalFile?.(parsed.path, parsed.lineStart, parsed.lineEnd);
              }
            }}
            className="cursor-pointer underline decoration-blue-500/50 underline-offset-2 hover:text-blue-600 dark:hover:text-blue-400"
          >
            {children}
          </a>
        );
      },
    };
  }, [file?.path, onOpenExternalUrl, onOpenLocalFile]);

  const diffLines = useMemo(() => {
    if (!activeDiffText) {
      return [];
    }
    return activeDiffText.replace(/\r\n/g, "\n").split("\n");
  }, [activeDiffText]);

  return (
    <div
      data-testid="file-viewer"
      className="relative flex min-h-0 flex-1 flex-col overflow-hidden"
    >
      {/* File viewer toolbar */}
      <div className="flex shrink-0 items-center justify-between gap-2 border-b nf-border bg-black/[0.015] px-4 py-2 dark:bg-white/[0.02]">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="truncate font-mono text-xs font-semibold text-neutral-800 dark:text-neutral-100">
              {effectiveDisplayPath}
            </span>
            {file && (
              <span className="shrink-0 rounded bg-black/[0.05] px-1.5 py-0.5 font-mono text-[10px] text-neutral-500 dark:bg-white/[0.08] dark:text-neutral-400">
                {file.language} · {t("fileViewer.linesCount", { count: file.line_count })}
              </span>
            )}
          </div>
          <p className="mt-0.5 text-[10.5px] text-neutral-400">
            {t("fileViewer.selectToComment")}
          </p>
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          {(file || hasAnyDiff) && (
            <div className="flex items-center rounded-lg bg-black/[0.045] p-0.5 dark:bg-white/[0.06]">
              {file?.is_markdown && (
                <button
                  type="button"
                  data-testid="file-mode-preview"
                  onClick={() => setViewMode("preview")}
                  className={`rounded-md px-2 py-0.5 text-[11px] font-medium transition-colors ${
                    viewMode === "preview"
                      ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700 dark:text-neutral-50"
                      : "text-neutral-600 hover:text-neutral-900 dark:text-neutral-400 dark:hover:text-neutral-100"
                  }`}
                >
                  {t("fileViewer.preview")}
                </button>
              )}
              {file && (
                <button
                  type="button"
                  data-testid="file-mode-source"
                  onClick={() => setViewMode("source")}
                  className={`rounded-md px-2 py-0.5 text-[11px] font-medium transition-colors ${
                    viewMode === "source"
                      ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700 dark:text-neutral-50"
                      : "text-neutral-600 hover:text-neutral-900 dark:text-neutral-400 dark:hover:text-neutral-100"
                  }`}
                >
                  {t("fileViewer.source")}
                </button>
              )}
              {hasAnyDiff && (
                <button
                  type="button"
                  data-testid="file-mode-diff"
                  onClick={() => setViewMode("diff")}
                  className={`rounded-md px-2 py-0.5 text-[11px] font-medium transition-colors ${
                    viewMode === "diff"
                      ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700 dark:text-neutral-50"
                      : "text-neutral-600 hover:text-neutral-900 dark:text-neutral-400 dark:hover:text-neutral-100"
                  }`}
                >
                  {t("fileViewer.diff")}
                </button>
              )}
            </div>
          )}

          <button
            type="button"
            onClick={onReload}
            className="rounded-md border nf-border px-2 py-1 text-[11px] font-medium text-neutral-600 transition-colors hover:bg-black/[0.04] hover:text-neutral-900 dark:text-neutral-300 dark:hover:bg-white/[0.07]"
          >
            {t("fileViewer.reload")}
          </button>

          {file && onRevealInFinder && (
            <button
              type="button"
              onClick={onRevealInFinder}
              className="rounded-md border nf-border px-2 py-1 text-[11px] font-medium text-neutral-600 transition-colors hover:bg-black/[0.04] hover:text-neutral-900 dark:text-neutral-300 dark:hover:bg-white/[0.07]"
            >
              {t("fileViewer.revealFinder")}
            </button>
          )}
        </div>
      </div>

      {/* Scrollable file body */}
      <div className="nf-scroll min-h-0 flex-1 overflow-y-auto px-7 py-5">
        {isLoading ? (
          <div className="flex h-full flex-col items-center justify-center gap-2 text-sm text-neutral-500">
            <div className="h-4 w-4 animate-spin rounded-full border-2 border-neutral-400 border-t-transparent" />
            <span>{t("fileViewer.loading")}</span>
          </div>
        ) : viewMode === "diff" && hasAnyDiff ? (
          <div className="mx-auto max-w-5xl pb-16">
            <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2 text-[11px] text-neutral-500 dark:text-neutral-400">
              <span
                data-testid="file-diff-source-label"
                className="inline-flex items-center gap-1.5 rounded-full border nf-border bg-black/[0.025] px-2.5 py-0.5 font-medium text-neutral-700 dark:bg-white/[0.04] dark:text-neutral-200"
              >
                {diffSource === "turn" && hasTurnDiff
                  ? t("fileViewer.turnDiffBadge", { index: turnIndex ?? 1 })
                  : t("fileViewer.gitDiffBadge")}
              </span>
              {hasTurnDiff && hasGitDiff && (
                <div className="flex items-center rounded-md bg-black/[0.045] p-0.5 dark:bg-white/[0.06]">
                  <button
                    type="button"
                    data-testid="file-diff-source-turn"
                    onClick={() => setDiffSource("turn")}
                    className={`rounded px-2 py-0.5 text-[10.5px] font-medium transition-colors ${
                      diffSource === "turn"
                        ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700 dark:text-neutral-50"
                        : "text-neutral-500 hover:text-neutral-800 dark:text-neutral-400 dark:hover:text-neutral-200"
                    }`}
                  >
                    {t("fileViewer.diffSourceTurn", { index: turnIndex ?? 1 })}
                  </button>
                  <button
                    type="button"
                    data-testid="file-diff-source-git"
                    onClick={() => setDiffSource("git")}
                    className={`rounded px-2 py-0.5 text-[10.5px] font-medium transition-colors ${
                      diffSource === "git"
                        ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700 dark:text-neutral-50"
                        : "text-neutral-500 hover:text-neutral-800 dark:text-neutral-400 dark:hover:text-neutral-200"
                    }`}
                  >
                    {t("fileViewer.diffSourceGit")}
                  </button>
                </div>
              )}
            </div>
            <div
              key={contentHash}
              ref={anchorContainerRef}
              data-testid="file-diff-view"
              onMouseUp={handleMouseUp}
              className="overflow-x-auto rounded-xl border nf-border bg-white/80 font-mono text-[12px] leading-relaxed dark:bg-neutral-900/60"
            >
              {diffLines.length === 0 ? (
                <div className="p-4 text-center text-xs text-neutral-500">
                  {t("fileViewer.noDiff")}
                </div>
              ) : (
                diffLines.map((line, idx) => {
                  const isAdded = line.startsWith("+") && !line.startsWith("+++");
                  const isRemoved = line.startsWith("-") && !line.startsWith("---");
                  const isHunk = line.startsWith("@@");
                  const cls = isAdded
                    ? "bg-emerald-500/12 text-emerald-900 dark:text-emerald-200"
                    : isRemoved
                      ? "bg-red-500/12 text-red-900 dark:text-red-200"
                      : isHunk
                        ? "bg-blue-500/10 font-semibold text-blue-700 dark:text-blue-300"
                        : "text-neutral-700 dark:text-neutral-300";
                  return (
                    <div key={idx} className={`whitespace-pre px-3 py-0.5 ${cls}`}>
                      {line || " "}
                      {"\n"}
                    </div>
                  );
                })
              )}
            </div>
          </div>
        ) : error ? (
          <div
            role="alert"
            className="mx-auto max-w-xl rounded-xl border border-red-400/40 bg-red-500/10 p-4 text-xs text-red-700 dark:text-red-300"
          >
            {error}
          </div>
        ) : !file ? null : viewMode === "preview" && file.is_markdown ? (
          <div
            key={contentHash}
            ref={anchorContainerRef}
            data-testid="file-markdown-preview"
            onMouseUp={handleMouseUp}
            className="nf-prose mx-auto max-w-[740px] pb-16"
          >
            <MarkdownPreviewBoundary
              resetKey={contentHash}
              fallbackMessage={t("fileViewer.previewFallback")}
            >
              <ReactMarkdown
                remarkPlugins={[remarkGfm]}
                rehypePlugins={[
                  rehypeRaw,
                  [rehypeSanitize, MARKDOWN_SANITIZE_SCHEMA],
                  rehypeHighlight,
                ]}
                urlTransform={safeUrlTransform}
                components={markdownComponents}
              >
                {file.content}
              </ReactMarkdown>
            </MarkdownPreviewBoundary>
          </div>
        ) : (
          <div
            key={contentHash}
            ref={anchorContainerRef}
            data-testid="file-source-code"
            onMouseUp={handleMouseUp}
            className="mx-auto max-w-6xl overflow-x-auto rounded-xl border nf-border bg-white/80 py-2 font-mono text-[12px] leading-[1.6] dark:bg-neutral-900/60"
          >
            {highlightedSourceLines.map((htmlLine, idx) => {
              const lineNo = idx + 1;
              const isHighlightedLine =
                targetLineStart !== undefined &&
                lineNo >= targetLineStart &&
                lineNo <= (targetLineEnd ?? targetLineStart);
              return (
                <div
                  key={lineNo}
                  ref={(el) => {
                    lineRefs.current[lineNo] = el;
                  }}
                  data-line-number={lineNo}
                  className={`flex px-2 ${
                    isHighlightedLine
                      ? "bg-blue-500/12 dark:bg-blue-400/15"
                      : "hover:bg-black/[0.02] dark:hover:bg-white/[0.025]"
                  }`}
                >
                  <span
                    data-nf-ignore-anchor="true"
                    className="mr-4 w-10 shrink-0 select-none text-right text-[11px] text-neutral-400"
                  >
                    {lineNo}
                  </span>
                  <span className="hljs min-w-0 flex-1 whitespace-pre text-neutral-800 dark:text-neutral-100">
                    <span dangerouslySetInnerHTML={{ __html: htmlLine }} />
                    {"\n"}
                  </span>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {pendingSelection && (
        <CommentPopover
          mode="add"
          quote={pendingSelection.anchor.quote}
          position={pendingSelection.position}
          onSave={handleSaveComment}
          onSaveBookmark={onCreateBookmark ? handleSaveBookmark : undefined}
          onCancel={() => setPendingSelection(null)}
        />
      )}
    </div>
  );
});
