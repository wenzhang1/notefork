export type CodeThemeId =
  | "github"
  | "github-light"
  | "github-dark"
  | "one-dark"
  | "tokyo-night"
  | "catppuccin-mocha"
  | "catppuccin-latte"
  | "dracula"
  | "solarized-light";

export type AppThemeMode = "light" | "dark" | "schedule";
export type ResolvedAppTheme = "light" | "dark";

export interface CodeThemeOption {
  id: CodeThemeId;
  label: string;
  tone: "auto" | "dark" | "light";
}

export interface AppearanceSettings {
  followSystemTheme: boolean;
  manualThemeMode: AppThemeMode;
  syncCodeThemeWithAppearance: boolean;
  codeThemeLight: CodeThemeId;
  codeThemeDark: CodeThemeId;
  codeThemeUnified: CodeThemeId;
  overlayOpacity: number;
}

export const CODE_THEMES: CodeThemeOption[] = [
  { id: "github", label: "GitHub (Auto)", tone: "auto" },
  { id: "github-light", label: "GitHub Light", tone: "light" },
  { id: "github-dark", label: "GitHub Dark", tone: "dark" },
  { id: "one-dark", label: "One Dark Pro", tone: "dark" },
  { id: "tokyo-night", label: "Tokyo Night", tone: "dark" },
  { id: "catppuccin-mocha", label: "Catppuccin Mocha", tone: "dark" },
  { id: "catppuccin-latte", label: "Catppuccin Latte", tone: "light" },
  { id: "dracula", label: "Dracula", tone: "dark" },
  { id: "solarized-light", label: "Solarized Light", tone: "light" },
];

const CODE_THEME_STORAGE_KEY = "notefork:codeTheme";
const APPEARANCE_STORAGE_KEY = "notefork:appearance";

export const DEFAULT_APPEARANCE_SETTINGS: AppearanceSettings = {
  followSystemTheme: true,
  manualThemeMode: "light",
  syncCodeThemeWithAppearance: true,
  codeThemeLight: "github-light",
  codeThemeDark: "one-dark",
  codeThemeUnified: "github",
  overlayOpacity: 0.96,
};

export function normalizeOverlayOpacity(raw: unknown): number {
  const num = typeof raw === "number" ? raw : Number(raw);
  if (!Number.isFinite(num)) {
    return DEFAULT_APPEARANCE_SETTINGS.overlayOpacity;
  }
  return Math.min(1, Math.max(0.55, Math.round(num * 100) / 100));
}

export function normalizeCodeTheme(raw: string | null | undefined): CodeThemeId {
  const val = (raw ?? "").trim().toLowerCase();
  const found = CODE_THEMES.find((theme) => theme.id === val);
  return found ? found.id : "github";
}

export function normalizeAppThemeMode(raw: string | null | undefined): AppThemeMode {
  const val = (raw ?? "").trim().toLowerCase();
  if (val === "dark" || val === "schedule" || val === "light") {
    return val;
  }
  return "light";
}

export function isNightScheduleHour(date: Date = new Date()): boolean {
  const hour = date.getHours();
  return hour >= 19 || hour < 7;
}

export function resolveAppTheme(
  settings: Pick<AppearanceSettings, "followSystemTheme" | "manualThemeMode">,
  systemPrefersDark: boolean,
  now: Date = new Date(),
): ResolvedAppTheme {
  if (settings.followSystemTheme) {
    return systemPrefersDark ? "dark" : "light";
  }
  if (settings.manualThemeMode === "schedule") {
    return isNightScheduleHour(now) ? "dark" : "light";
  }
  return settings.manualThemeMode;
}

export function resolveActiveCodeTheme(
  settings: Pick<
    AppearanceSettings,
    "syncCodeThemeWithAppearance" | "codeThemeLight" | "codeThemeDark" | "codeThemeUnified"
  >,
  resolvedAppTheme: ResolvedAppTheme,
): CodeThemeId {
  if (settings.syncCodeThemeWithAppearance) {
    return resolvedAppTheme === "dark"
      ? settings.codeThemeDark
      : settings.codeThemeLight;
  }
  return settings.codeThemeUnified;
}

export function loadSavedAppearanceSettings(): AppearanceSettings {
  try {
    const raw = window.localStorage.getItem(APPEARANCE_STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<AppearanceSettings>;
      return {
        followSystemTheme:
          typeof parsed.followSystemTheme === "boolean"
            ? parsed.followSystemTheme
            : DEFAULT_APPEARANCE_SETTINGS.followSystemTheme,
        manualThemeMode: normalizeAppThemeMode(parsed.manualThemeMode),
        syncCodeThemeWithAppearance:
          typeof parsed.syncCodeThemeWithAppearance === "boolean"
            ? parsed.syncCodeThemeWithAppearance
            : DEFAULT_APPEARANCE_SETTINGS.syncCodeThemeWithAppearance,
        codeThemeLight: parsed.codeThemeLight
          ? normalizeCodeTheme(parsed.codeThemeLight)
          : DEFAULT_APPEARANCE_SETTINGS.codeThemeLight,
        codeThemeDark: parsed.codeThemeDark
          ? normalizeCodeTheme(parsed.codeThemeDark)
          : DEFAULT_APPEARANCE_SETTINGS.codeThemeDark,
        codeThemeUnified: parsed.codeThemeUnified
          ? normalizeCodeTheme(parsed.codeThemeUnified)
          : DEFAULT_APPEARANCE_SETTINGS.codeThemeUnified,
        overlayOpacity:
          parsed.overlayOpacity !== undefined
            ? normalizeOverlayOpacity(parsed.overlayOpacity)
            : DEFAULT_APPEARANCE_SETTINGS.overlayOpacity,
      };
    }
    const legacyCodeTheme = window.localStorage.getItem(CODE_THEME_STORAGE_KEY);
    if (legacyCodeTheme) {
      const normalized = normalizeCodeTheme(legacyCodeTheme);
      return {
        ...DEFAULT_APPEARANCE_SETTINGS,
        codeThemeLight: normalized,
        codeThemeUnified: normalized,
      };
    }
  } catch {
    // Ignore storage errors in restricted environments.
  }
  return { ...DEFAULT_APPEARANCE_SETTINGS };
}

export function saveAppearanceSettings(
  settings: AppearanceSettings,
  activeCodeTheme?: CodeThemeId,
): void {
  try {
    window.localStorage.setItem(APPEARANCE_STORAGE_KEY, JSON.stringify(settings));
    if (activeCodeTheme) {
      window.localStorage.setItem(CODE_THEME_STORAGE_KEY, activeCodeTheme);
    }
  } catch {
    // Ignore storage errors in restricted environments.
  }
}

export function loadSavedCodeTheme(): CodeThemeId {
  try {
    return normalizeCodeTheme(window.localStorage.getItem(CODE_THEME_STORAGE_KEY));
  } catch {
    return "github";
  }
}

export function saveCodeTheme(theme: CodeThemeId): void {
  try {
    window.localStorage.setItem(CODE_THEME_STORAGE_KEY, theme);
  } catch {
    // Ignore storage errors in restricted environments.
  }
}
