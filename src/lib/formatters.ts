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
      return bid.includes("antigravity") || name.includes("antigravity");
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
