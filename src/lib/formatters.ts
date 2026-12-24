import type {
  Annotation,
  FrontmostApp,
  HarnessKind,
  OverlayContext,
  SessionSummary,
} from "../types/domain";

const SUBSCRIPT_DIGITS = ["₀", "₁", "₂", "₃", "₄", "₅", "₆", "₇", "₈", "₉"];

export function formatTokens(tokens: number | null): string {
  if (tokens === null || Number.isNaN(tokens)) {
    return "0";
  }
  if (tokens >= 10000) {
    return `${Math.round(tokens / 1000)}k`;
  }
  if (tokens >= 1000) {
    return `${(tokens / 1000).toFixed(1).replace(/\.0$/, "")}k`;
  }
  return String(tokens);
}

export function computeCachePercent(
  contextTokens: number | null,
  cacheReadTokens: number | null,
): number | null {
  if (
    contextTokens === null ||
    cacheReadTokens === null ||
    contextTokens <= 0
  ) {
    return null;
  }
  return Math.min(100, Math.max(0, Math.round((cacheReadTokens / contextTokens) * 100)));
}

export function toSubscriptNumber(value: number): string {
  return String(value)
    .split("")
    .map((ch) => {
      const digit = Number(ch);
      return Number.isInteger(digit) && digit >= 0 && digit <= 9
        ? SUBSCRIPT_DIGITS[digit]
        : ch;
    })
    .join("");
}

export function sortDraftAnnotations(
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

export function harnessShortLabel(harness: HarnessKind): string {
  switch (harness) {
    case "claude":
      return "Claude";
    case "codex":
      return "Codex";
    case "antigravity":
      return "AGY";
    case "cursor":
      return "Cursor";
  }
}

export function harnessDotClass(harness: HarnessKind): string {
  switch (harness) {
    case "claude":
      return "bg-amber-500";
    case "codex":
      return "bg-emerald-500";
    case "antigravity":
      return "bg-blue-500";
    case "cursor":
      return "bg-violet-500";
  }
}

export function normalizeDefaultTerminal(
  raw: string | null | undefined,
): "ghostty" | "iterm2" | "terminal" {
  const normalized = (raw ?? "").trim().toLowerCase();
  if (normalized === "iterm2" || normalized === "iterm") {
    return "iterm2";
  }
  if (
    normalized === "terminal" ||
    normalized === "terminal.app" ||
    normalized === "apple_terminal"
  ) {
    return "terminal";
  }
  return "ghostty";
}

export function terminalDisplayName(raw: string | null | undefined): string {
  switch (normalizeDefaultTerminal(raw)) {
    case "iterm2":
      return "iTerm2";
    case "terminal":
      return "Terminal";
    case "ghostty":
      return "Ghostty";
  }
}

export function isTerminalApp(app: FrontmostApp | null | undefined): boolean {
  if (!app) {
    return false;
  }
  const bid = app.bundle_id.toLowerCase();
  const name = app.name.toLowerCase();
  return (
    bid.includes("ghostty") ||
    name.includes("ghostty") ||
    bid === "com.googlecode.iterm2" ||
    bid.includes("iterm") ||
    name.includes("iterm") ||
    bid === "com.apple.terminal" ||
    name === "terminal" ||
    bid.includes("dev.warp") ||
    name === "warp" ||
    bid.includes("wezterm") ||
    name.includes("wezterm") ||
    bid.includes("kovidgoyal.kitty") ||
    name === "kitty" ||
    bid.includes("alacritty") ||
    name.includes("alacritty") ||
    bid.includes("microsoft.vscode") ||
    name.includes("visual studio code") ||
    name === "code"
  );
}

export function isCodexDesktopApp(app: FrontmostApp | null | undefined): boolean {
  if (!app) {
    return false;
  }
  const bid = app.bundle_id.toLowerCase();
  const name = app.name.toLowerCase();
  return (
    bid === "com.openai.codex" ||
    bid.includes("openai.codex") ||
    name === "codex" ||
    name.includes("codex desktop")
  );
}

export function isClaudeDesktopApp(app: FrontmostApp | null | undefined): boolean {
  if (!app) {
    return false;
  }
  const bid = app.bundle_id.toLowerCase();
  const name = app.name.toLowerCase();
  return (
    bid === "com.anthropic.claudefordesktop" ||
    bid.includes("anthropic.claude") ||
    name === "claude" ||
    name.includes("claude desktop")
  );
}

export function isGuiChatHost(app: FrontmostApp | null | undefined): boolean {
  if (!app) {
    return false;
  }
  const bid = app.bundle_id.toLowerCase();
  const name = app.name.toLowerCase();
  return (
    bid.includes("antigravity") ||
    name.includes("antigravity") ||
    bid === "com.todesktop.230313mzl4w4u92" ||
    bid.includes("cursor") ||
    name.includes("cursor") ||
    name.includes("grok build") ||
    isCodexDesktopApp(app) ||
    isClaudeDesktopApp(app)
  );
}

export function appMatchesHarness(
  app: FrontmostApp | null | undefined,
  harness: HarnessKind,
): boolean {
  if (!app) {
    return false;
  }
  const bid = app.bundle_id.toLowerCase();
  const name = app.name.toLowerCase();
  switch (harness) {
    case "antigravity":
      return bid.includes("antigravity") || name.includes("antigravity") || isTerminalApp(app);
    case "cursor":
      return (
        bid === "com.todesktop.230313mzl4w4u92" ||
        bid.includes("cursor") ||
        name.includes("cursor") ||
        name.includes("grok build")
      );
    case "claude":
      return isTerminalApp(app) || isClaudeDesktopApp(app);
    case "codex":
      return isTerminalApp(app) || isCodexDesktopApp(app);
  }
}

export function defaultHostAppName(
  harness: HarnessKind,
  defaultTerminal?: string | null,
): string {
  switch (harness) {
    case "antigravity":
      return "Antigravity";
    case "cursor":
      return "Cursor";
    case "claude":
    case "codex":
      return terminalDisplayName(defaultTerminal);
  }
}

export function resolveDispatchTarget(
  selectedSession: SessionSummary | null,
  overlayContext: OverlayContext | null,
  defaultTerminal?: string | null,
): { targetAppName: string | null; matchesSummonedHarness: boolean } {
  if (!selectedSession) {
    return {
      targetAppName: overlayContext?.summoned_app?.name ?? null,
      matchesSummonedHarness: Boolean(overlayContext?.summoned_app),
    };
  }
  if (appMatchesHarness(overlayContext?.summoned_app, selectedSession.harness)) {
    return {
      targetAppName:
        overlayContext?.summoned_app?.name ??
        defaultHostAppName(selectedSession.harness, defaultTerminal),
      matchesSummonedHarness: true,
    };
  }
  return {
    targetAppName: defaultHostAppName(selectedSession.harness, defaultTerminal),
    matchesSummonedHarness: false,
  };
}

export function summarizeTurnPrompt(userText: string, maxLen = 54): string {
  const firstLine =
    userText
      .replace(/\r\n/g, "\n")
      .split("\n")
      .map((line) => line.trim())
      .find((line) => line.length > 0) ?? "";
  if (firstLine.length <= maxLen) {
    return firstLine;
  }
  return `${firstLine.slice(0, maxLen - 1).trimEnd()}…`;
}

export function stableTextHash(text: string): string {
  let hash = 5381;
  for (let i = 0; i < text.length; i += 1) {
    hash = ((hash << 5) + hash + text.charCodeAt(i)) | 0;
  }
  return `${text.length}-${(hash >>> 0).toString(36)}`;
}

export const FILE_TURN_ID_PREFIX = "file:";

export interface ParsedFileTurnId {
  path: string;
  fileName: string;
  lineStart?: number;
  lineEnd?: number;
}

export function makeFileTurnId(
  path: string,
  lineStart?: number | null,
  lineEnd?: number | null,
): string {
  const clean = path.trim();
  if (lineStart && lineStart > 0) {
    if (lineEnd && lineEnd > lineStart) {
      return `${FILE_TURN_ID_PREFIX}${clean}#L${lineStart}-L${lineEnd}`;
    }
    return `${FILE_TURN_ID_PREFIX}${clean}#L${lineStart}`;
  }
  return `${FILE_TURN_ID_PREFIX}${clean}`;
}

export function parseFileTurnId(turnId: string): ParsedFileTurnId | null {
  if (!turnId.startsWith(FILE_TURN_ID_PREFIX)) {
    return null;
  }
  const body = turnId.slice(FILE_TURN_ID_PREFIX.length);
  const hashIdx = body.lastIndexOf("#L");
  let path = body;
  let lineStart: number | undefined;
  let lineEnd: number | undefined;
  if (hashIdx > 0) {
    const frag = body.slice(hashIdx + 2);
    const match = /^(\d+)(?:-L?(\d+))?$/i.exec(frag);
    if (match) {
      path = body.slice(0, hashIdx);
      lineStart = Number(match[1]);
      if (match[2]) {
        lineEnd = Number(match[2]);
      }
    }
  }
  const normalized = path.replace(/\\/g, "/");
  const fileName = normalized.split("/").pop() || normalized;
  return { path, fileName, lineStart, lineEnd };
}

export function formatFileAnnotationLabel(
  parsed: ParsedFileTurnId,
  lang: "en" | "zh",
): string {
  if (parsed.lineStart) {
    const range =
      parsed.lineEnd && parsed.lineEnd > parsed.lineStart
        ? `${parsed.lineStart}-${parsed.lineEnd}`
        : `${parsed.lineStart}`;
    return lang === "zh"
      ? `${parsed.fileName} 第 ${range} 行`
      : `${parsed.fileName}:L${range}`;
  }
  return parsed.fileName;
}

export type ParsedMarkdownLink =
  | { kind: "external"; url: string }
  | { kind: "file"; path: string; lineStart?: number; lineEnd?: number }
  | { kind: "hash"; hash: string };

export function parseMarkdownLink(rawHref: string | undefined): ParsedMarkdownLink | null {
  if (!rawHref) {
    return null;
  }
  const href = rawHref.trim();
  if (!href) {
    return null;
  }
  if (/^https?:\/\//i.test(href)) {
    return { kind: "external", url: href };
  }
  if (href.startsWith("#")) {
    return { kind: "hash", hash: href };
  }
  if (/^(mailto:|tel:|javascript:|data:)/i.test(href)) {
    return null;
  }

  let body = href;
  if (/^file:\/\//i.test(body)) {
    body = body.replace(/^file:\/\//i, "");
  }
  let lineStart: number | undefined;
  let lineEnd: number | undefined;
  const hashIdx = body.lastIndexOf("#");
  if (hashIdx > 0) {
    const frag = body.slice(hashIdx + 1);
    const match = /^L?(\d+)(?:-L?(\d+))?$/i.exec(frag);
    if (match) {
      lineStart = Number(match[1]);
      if (match[2]) {
        lineEnd = Number(match[2]);
      }
    }
    body = body.slice(0, hashIdx);
  } else {
    // Handle `path/to/file.ts:42` or `path/to/file.ts:42-50`
    const colonMatch = /:(\d+)(?:-(\d+))?$/.exec(body);
    if (colonMatch) {
      lineStart = Number(colonMatch[1]);
      if (colonMatch[2]) {
        lineEnd = Number(colonMatch[2]);
      }
      body = body.slice(0, colonMatch.index);
    }
  }

  try {
    body = decodeURIComponent(body);
  } catch {
    // Keep raw path if percent-encoding is malformed.
  }

  if (!body) {
    return null;
  }
  return { kind: "file", path: body, lineStart, lineEnd };
}
