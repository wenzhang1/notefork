import type { Annotation } from "../types/domain";
import { formatFileAnnotationLabel, parseFileTurnId } from "./formatters";

export const DEFAULT_FEEDBACK_TEMPLATE_EN =
  "Please address the following inline review comments:\n\n{{items}}\n\n{{note}}";

export const DEFAULT_FEEDBACK_TEMPLATE_ZH =
  "请针对以下内联批注进行调整：\n\n{{items}}\n\n{{note}}";

function sortAnnotations(
  annotations: Annotation[],
  turnIndexById: Record<string, number>,
): Annotation[] {
  return [...annotations].sort((a, b) => {
    const turnA = turnIndexById[a.turn_id] ?? Number.MAX_SAFE_INTEGER;
    const turnB = turnIndexById[b.turn_id] ?? Number.MAX_SAFE_INTEGER;
    if (turnA !== turnB) {
      return turnA - turnB;
    }
    if (a.start_offset !== b.start_offset) {
      return a.start_offset - b.start_offset;
    }
    const createdCmp = a.created_at.localeCompare(b.created_at);
    if (createdCmp !== 0) {
      return createdCmp;
    }
    return a.id.localeCompare(b.id);
  });
}

function formatQuotedText(quote: string): string {
  const lines = quote.replace(/\r\n/g, "\n").split("\n");
  return lines
    .map((line, index) => {
      const openQuote = index === 0 ? '"' : "";
      const closeQuote = index === lines.length - 1 ? '"' : "";
      return `> ${openQuote}${line}${closeQuote}`;
    })
    .join("\n");
}

function formatSingleAnnotation(
  ann: Annotation,
  itemNumber: number,
  turnIndexById: Record<string, number>,
  lang: "en" | "zh",
): string {
  const fileRef = parseFileTurnId(ann.turn_id);
  const turnNum = turnIndexById[ann.turn_id];
  const turnLabel = fileRef
    ? formatFileAnnotationLabel(fileRef, lang)
    : turnNum !== undefined
      ? lang === "zh"
        ? `第 ${turnNum} 轮`
        : `Turn #${turnNum}`
      : ann.turn_id;
  const header = `${itemNumber}. [${turnLabel}]`;
  const quoted = formatQuotedText(ann.quote);
  const body = ann.body.trim();
  return body.length > 0 ? `${header}\n${quoted}\n${body}` : `${header}\n${quoted}`;
}

function isHeaderLine(line: string): boolean {
  const trimmed = line.trim();
  if (trimmed.length === 0 || trimmed.includes("{{items}}")) {
    return false;
  }
  return trimmed.startsWith("#") || trimmed.endsWith(":") || trimmed.endsWith("：");
}

function applyNotePlaceholder(
  normalizedTemplate: string,
  trimmedNote: string,
  lang: "en" | "zh",
): string {
  if (!normalizedTemplate.includes("{{note}}")) {
    if (trimmedNote.length === 0) {
      return normalizedTemplate;
    }
    const prefix = lang === "zh" ? "补充说明：" : "Note: ";
    return `${normalizedTemplate.trimEnd()}\n\n${prefix}${trimmedNote}`;
  }

  const lines = normalizedTemplate.split("\n");

  if (trimmedNote.length === 0) {
    const kept: string[] = [];
    for (const line of lines) {
      if (!line.includes("{{note}}")) {
        kept.push(line);
        continue;
      }
      if (line.includes("{{items}}")) {
        kept.push(line.replace(/\{\{note\}\}/g, "").trimEnd());
        continue;
      }
      // Remove any trailing blank lines and an immediately preceding orphan note header.
      let probe = kept.length - 1;
      while (probe >= 0 && kept[probe].trim() === "") {
        probe -= 1;
      }
      if (probe >= 0 && isHeaderLine(kept[probe])) {
        kept.length = probe;
      }
    }
    return kept.join("\n");
  }

  const renderedLines = lines.map((line, index) => {
    if (!line.includes("{{note}}")) {
      return line;
    }
    const beforeNote = line.slice(0, line.indexOf("{{note}}"));
    const hasInlineLabel = beforeNote.replace(/\{\{items\}\}/g, "").trim().length > 0;

    let hasPrecedingHeader = false;
    if (!hasInlineLabel) {
      let probe = index - 1;
      while (probe >= 0 && lines[probe].trim() === "") {
        probe -= 1;
      }
      if (probe >= 0 && isHeaderLine(lines[probe])) {
        hasPrecedingHeader = true;
      }
    }

    const noteText =
      hasInlineLabel || hasPrecedingHeader
        ? trimmedNote
        : `${lang === "zh" ? "补充说明：" : "Note: "}${trimmedNote}`;

    return line.replace(/\{\{note\}\}/g, () => noteText);
  });

  return renderedLines.join("\n");
}

export function formatFeedbackPrompt(
  annotations: Annotation[],
  turnIndexById: Record<string, number>,
  extraNote: string,
  template: string,
  lang: "en" | "zh",
): string {
  const ordered = sortAnnotations(annotations, turnIndexById);
  const itemsBlock = ordered
    .map((ann, idx) => formatSingleAnnotation(ann, idx + 1, turnIndexById, lang))
    .join("\n\n");

  const defaultTemplate =
    lang === "zh" ? DEFAULT_FEEDBACK_TEMPLATE_ZH : DEFAULT_FEEDBACK_TEMPLATE_EN;
  const activeTemplate =
    template.trim().length > 0
      ? template.replace(/\r\n/g, "\n")
      : defaultTemplate;

  const trimmedNote = extraNote.trim();
  const withNote = applyNotePlaceholder(activeTemplate, trimmedNote, lang);

  let rendered: string;
  if (withNote.includes("{{items}}")) {
    rendered = withNote.replace(/\{\{items\}\}/g, () => itemsBlock);
  } else if (itemsBlock.length > 0) {
    rendered = `${itemsBlock}\n\n${withNote}`;
  } else {
    rendered = withNote;
  }

  return rendered.replace(/\n{3,}/g, "\n\n").trim();
}
