import { isIgnoredAnchorNode } from "./anchorEngine";

export type HighlightVariant = "draft" | "sent" | "bookmark" | "pending";

export interface TextSegment {
  node: Text;
  start: number;
  end: number;
}

export interface HighlightTracker {
  splitTextNodes: WeakSet<Text>;
  structuralContainers: Set<string>;
}

export const DEFAULT_STRUCTURAL_CONTAINERS = new Set([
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

/**
 * Tracks only Text nodes created by our own splitText() calls so cleanup can
 * merge them back without ever calling container.normalize() on React-owned
 * sibling Text nodes (which breaks React's insertBefore anchors on async children).
 */
export function createHighlightTracker(
  structuralContainers: Set<string> = DEFAULT_STRUCTURAL_CONTAINERS,
): HighlightTracker {
  return {
    splitTextNodes: new WeakSet<Text>(),
    structuralContainers,
  };
}

export function clearDomHighlights(
  container: HTMLElement,
  tracker: HighlightTracker,
): void {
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
        tracker.splitTextNodes.has(child as Text) &&
        child.previousSibling?.nodeType === Node.TEXT_NODE
      ) {
        (child.previousSibling as Text).appendData((child as Text).data);
        tracker.splitTextNodes.delete(child as Text);
        parent.removeChild(child);
      }
      child = next;
    }
  });
}

export function collectDomTextSegments(container: HTMLElement): TextSegment[] {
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

export function applyDomHighlightRange(
  container: HTMLElement,
  rangeStart: number,
  rangeEnd: number,
  itemId: string,
  displayNumber: number | null,
  variant: HighlightVariant,
  isActive: boolean,
  onSelect: (id: string) => void,
  tracker: HighlightTracker,
): HTMLElement | null {
  const segments = collectDomTextSegments(container);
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
      (sliceText.includes("\n") || tracker.structuralContainers.has(parentTag))
    ) {
      continue;
    }

    let targetNode = seg.node;
    if (localEnd < targetNode.data.length) {
      tracker.splitTextNodes.add(targetNode.splitText(localEnd));
    }
    if (localStart > 0) {
      targetNode = targetNode.splitText(localStart);
      tracker.splitTextNodes.add(targetNode);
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
