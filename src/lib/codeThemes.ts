export type CodeThemeId =
  | "github"
  | "one-dark"
  | "tokyo-night"
  | "catppuccin-mocha"
  | "catppuccin-latte"
  | "dracula"
  | "solarized-light";

export interface CodeThemeOption {
  id: CodeThemeId;
  label: string;
  tone: "auto" | "dark" | "light";
}

export const CODE_THEMES: CodeThemeOption[] = [
  { id: "github", label: "GitHub (Auto)", tone: "auto" },
  { id: "one-dark", label: "One Dark Pro", tone: "dark" },
  { id: "tokyo-night", label: "Tokyo Night", tone: "dark" },
  { id: "catppuccin-mocha", label: "Catppuccin Mocha", tone: "dark" },
  { id: "catppuccin-latte", label: "Catppuccin Latte", tone: "light" },
  { id: "dracula", label: "Dracula", tone: "dark" },
  { id: "solarized-light", label: "Solarized Light", tone: "light" },
];

const CODE_THEME_STORAGE_KEY = "notefork:codeTheme";

export function normalizeCodeTheme(raw: string | null | undefined): CodeThemeId {
  const val = (raw ?? "").trim().toLowerCase();
  const found = CODE_THEMES.find((theme) => theme.id === val);
  return found ? found.id : "github";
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
