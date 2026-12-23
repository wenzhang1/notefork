import type { Annotation } from "../types/domain";

export interface TextAnchor {
  turn_id: string;
  quote: string;
  prefix: string;
  suffix: string;
  start_offset: number;
  end_offset: number;
}

const CONTEXT_WINDOW_CHARS = 32;
const IGNORED_ANCHOR_SELECTOR =
  '[data-nf-ignore-anchor="true"], button, .nf-highlight-badge';

export function isIgnoredAnchorNode(
  node: Node,
  container: HTMLElement,
): boolean {
  let current: Node | null =
    node.nodeType === Node.ELEMENT_NODE ? node : node.parentNode;
  while (current && current !== container) {
    if (
      current.nodeType === Node.ELEMENT_NODE &&
      (current as Element).matches(IGNORED_ANCHOR_SELECTOR)
    ) {
      return true;
    }
    current = current.parentNode;
  }
  return false;
}

export function getAnchorableTextContent(container: HTMLElement): string {
  const doc = container.ownerDocument;
  if (!doc) {
    return "";
  }
  const walker = doc.createTreeWalker(container, NodeFilter.SHOW_TEXT);
  let text = "";
  let current = walker.nextNode();
  while (current) {
    if (!isIgnoredAnchorNode(current, container)) {
      text += current.textContent ?? "";
    }
    current = walker.nextNode();
  }
  return text;
}

function getOffsetWithinContainer(
  container: HTMLElement,
  targetNode: Node,
  targetOffset: number,
): number | null {
  if (!container.contains(targetNode) && container !== targetNode) {
    return null;
  }

  const doc = container.ownerDocument;
  if (!doc) {
    return null;
  }

  if (isIgnoredAnchorNode(targetNode, container)) {
    return null;
  }

  // Fast and exact path when the boundary node is a Text node inside container.
  if (targetNode.nodeType === Node.TEXT_NODE) {
    const walker = doc.createTreeWalker(container, NodeFilter.SHOW_TEXT);
    let offset = 0;
    let current = walker.nextNode();
    while (current) {
      if (!isIgnoredAnchorNode(current, container)) {
        if (current === targetNode) {
          const len = (current.textContent ?? "").length;
          return offset + Math.max(0, Math.min(targetOffset, len));
        }
        offset += (current.textContent ?? "").length;
      }
      current = walker.nextNode();
    }
    return null;
  }

  // Element boundary fallback skipping ignored UI chrome nodes.
  try {
    const preRange = doc.createRange();
    preRange.setStart(container, 0);
    preRange.setEnd(targetNode, targetOffset);
    const walker = doc.createTreeWalker(container, NodeFilter.SHOW_TEXT);
    let offset = 0;
    let current = walker.nextNode();
    while (current) {
      if (!isIgnoredAnchorNode(current, container)) {
        const len = (current.textContent ?? "").length;
        if (len > 0) {
          const startPos = preRange.comparePoint(current, 0);
          const endPos = preRange.comparePoint(current, len);
          if (startPos === 0 && endPos === 0) {
            offset += len;
          } else if (startPos > 0) {
            break;
          }
        }
      }
      current = walker.nextNode();
    }
    return offset;
  } catch {
    return null;
  }
}

export function captureTextAnchor(
  container: HTMLElement,
  range: Range,
  turnId: string,
): TextAnchor | null {
  if (range.collapsed) {
    return null;
  }

  const rawStart = getOffsetWithinContainer(
    container,
    range.startContainer,
    range.startOffset,
  );
  const rawEnd = getOffsetWithinContainer(
    container,
    range.endContainer,
    range.endOffset,
  );
  if (rawStart === null || rawEnd === null) {
    return null;
  }

  const startOffset = Math.min(rawStart, rawEnd);
  const endOffset = Math.max(rawStart, rawEnd);
  if (startOffset === endOffset) {
    return null;
  }

  const fullText = getAnchorableTextContent(container);
  const quote = fullText.slice(startOffset, endOffset);
  if (quote.trim().length === 0) {
    return null;
  }

  const prefix = fullText.slice(
    Math.max(0, startOffset - CONTEXT_WINDOW_CHARS),
    startOffset,
  );
  const suffix = fullText.slice(
    endOffset,
    Math.min(fullText.length, endOffset + CONTEXT_WINDOW_CHARS),
  );

  return {
    turn_id: turnId,
    quote,
    prefix,
    suffix,
    start_offset: startOffset,
    end_offset: endOffset,
  };
}

function trailingCommonLength(actual: string, expected: string): number {
  const max = Math.min(actual.length, expected.length);
  let count = 0;
  for (let i = 1; i <= max; i += 1) {
    if (actual[actual.length - i] === expected[expected.length - i]) {
      count += 1;
    } else {
      break;
    }
  }
  return count;
}

function leadingCommonLength(actual: string, expected: string): number {
  const max = Math.min(actual.length, expected.length);
  let count = 0;
  for (let i = 0; i < max; i += 1) {
    if (actual[i] === expected[i]) {
      count += 1;
    } else {
      break;
    }
  }
  return count;
}

function findAllOccurrences(haystack: string, needle: string): number[] {
  const indices: number[] = [];
  if (needle.length === 0) {
    return indices;
  }
  let searchFrom = 0;
  while (searchFrom <= haystack.length - needle.length) {
    const idx = haystack.indexOf(needle, searchFrom);
    if (idx === -1) {
      break;
    }
    indices.push(idx);
    searchFrom = idx + 1;
  }
  return indices;
}

export function resolveAnchorRange(
  fullText: string,
  anchor: Pick<
    Annotation,
    "quote" | "prefix" | "suffix" | "start_offset" | "end_offset"
  >,
): { start: number; end: number } | null {
  const { quote, prefix, suffix, start_offset } = anchor;
  if (!quote || quote.length === 0) {
    return null;
  }

  // Priority 1: Exact substring match at stored start_offset (when context also agrees or no context was stored).
  if (start_offset >= 0 && start_offset + quote.length <= fullText.length) {
    const sliceAtOffset = fullText.slice(start_offset, start_offset + quote.length);
    if (sliceAtOffset === quote) {
      const actualPrefix = fullText.slice(
        Math.max(0, start_offset - prefix.length),
        start_offset,
      );
      const actualSuffix = fullText.slice(
        start_offset + quote.length,
        start_offset + quote.length + suffix.length,
      );
      const prefixMatches = prefix.length === 0 || actualPrefix === prefix;
      const suffixMatches = suffix.length === 0 || actualSuffix === suffix;
      if (prefixMatches && suffixMatches) {
        return { start: start_offset, end: start_offset + quote.length };
      }
    }
  }

  // Priority 2: Score all occurrences of `quote` by prefix + suffix match + proximity to start_offset.
  const occurrences = findAllOccurrences(fullText, quote);
  if (occurrences.length === 0) {
    return null;
  }

  let bestStart = occurrences[0];
  let bestScore = Number.NEGATIVE_INFINITY;

  for (const idx of occurrences) {
    const actualPrefix = fullText.slice(
      Math.max(0, idx - prefix.length),
      idx,
    );
    const actualSuffix = fullText.slice(
      idx + quote.length,
      idx + quote.length + suffix.length,
    );

    const prefixChars = trailingCommonLength(actualPrefix, prefix);
    const suffixChars = leadingCommonLength(actualSuffix, suffix);
    const exactPrefixBonus = prefix.length > 0 && actualPrefix === prefix ? 50 : 0;
    const exactSuffixBonus = suffix.length > 0 && actualSuffix === suffix ? 50 : 0;
    const exactOffsetBonus = idx === start_offset ? 5 : 0;
    const distance = Math.abs(idx - start_offset);
    const proximityScore = 4 / (1 + distance);

    const score =
      (prefixChars + suffixChars) * 10 +
      exactPrefixBonus +
      exactSuffixBonus +
      exactOffsetBonus +
      proximityScore;

    if (score > bestScore) {
      bestScore = score;
      bestStart = idx;
    }
  }

  return { start: bestStart, end: bestStart + quote.length };
}
