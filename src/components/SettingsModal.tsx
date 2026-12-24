import { useEffect, useState, type FormEvent } from "react";
import { normalizeLang, useI18n } from "../i18n";
import {
  CODE_THEMES,
  DEFAULT_APPEARANCE_SETTINGS,
  normalizeAppThemeMode,
  normalizeCodeTheme,
  normalizeOverlayOpacity,
  type AppearanceSettings,
  type CodeThemeId,
} from "../lib/codeThemes";
import {
  DEFAULT_FEEDBACK_TEMPLATE_EN,
  DEFAULT_FEEDBACK_TEMPLATE_ZH,
} from "../lib/feedbackFormatter";
import { normalizeDefaultTerminal } from "../lib/formatters";
import { tauriApi } from "../lib/tauriApi";
import type {
  AppUpdateStatus,
  DefaultTerminal,
  UpdateCheckResult,
  UserPreferences,
} from "../types/domain";

export interface SettingsModalProps {
  preferences: UserPreferences;
  appearance?: AppearanceSettings;
  onAppearanceChange?: (next: AppearanceSettings) => void;
  codeTheme?: CodeThemeId;
  onCodeThemeChange?: (theme: CodeThemeId) => void;
  closePopoverOnOutsideClick?: boolean;
  onClosePopoverOnOutsideClickChange?: (next: boolean) => void;
  appVersion?: string;
  updateStatus?: AppUpdateStatus;
  updateInfo?: UpdateCheckResult | null;
  onCheckForUpdate?: () => void;
  onSaved: (next: UserPreferences) => void;
  onClose: () => void;
}

export function SettingsModal({
  preferences,
  appearance = DEFAULT_APPEARANCE_SETTINGS,
  onAppearanceChange,
  codeTheme = "github",
  onCodeThemeChange,
  closePopoverOnOutsideClick = false,
  onClosePopoverOnOutsideClickChange,
  appVersion = "0.3.2",
  updateStatus = "idle",
  updateInfo = null,
  onCheckForUpdate,
  onSaved,
  onClose,
}: SettingsModalProps) {
  const { t } = useI18n();
  const [hotkey, setHotkey] = useState(preferences.hotkey);
  const [language, setLanguage] = useState<"en" | "zh">(
    normalizeLang(preferences.language),
  );
  const [autoEnter, setAutoEnter] = useState(Boolean(preferences.auto_enter));
  const [hideDockIcon, setHideDockIcon] = useState(
    Boolean(preferences.hide_dock_icon),
  );
  const [autoExpandOnScroll, setAutoExpandOnScroll] = useState(
    Boolean(preferences.auto_expand_on_scroll),
  );
  const [hideOnBlur, setHideOnBlur] = useState(
    preferences.hide_on_blur !== false,
  );
  const [windowDraggable, setWindowDraggable] = useState(
    preferences.window_draggable !== false,
  );
  const [defaultTerminal, setDefaultTerminal] = useState<DefaultTerminal>(() =>
    normalizeDefaultTerminal(preferences.default_terminal),
  );
  const [templateEn, setTemplateEn] = useState(preferences.feedback_template_en);
  const [templateZh, setTemplateZh] = useState(preferences.feedback_template_zh);
  const [isSaving, setIsSaving] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  useEffect(() => {
    setHotkey(preferences.hotkey);
    setLanguage(normalizeLang(preferences.language));
    setAutoEnter(Boolean(preferences.auto_enter));
    setHideDockIcon(Boolean(preferences.hide_dock_icon));
    setAutoExpandOnScroll(Boolean(preferences.auto_expand_on_scroll));
    setHideOnBlur(preferences.hide_on_blur !== false);
    setWindowDraggable(preferences.window_draggable !== false);
    setDefaultTerminal(normalizeDefaultTerminal(preferences.default_terminal));
    setTemplateEn(preferences.feedback_template_en);
    setTemplateZh(preferences.feedback_template_zh);
    setErrorMsg(null);
  }, [preferences]);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) {
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        if (!isSaving) {
          onClose();
        }
      }
    };
    window.addEventListener("keydown", handleKeyDown, true);
    return () => window.removeEventListener("keydown", handleKeyDown, true);
  }, [isSaving, onClose]);

  const handleResetTemplates = () => {
    setTemplateEn(DEFAULT_FEEDBACK_TEMPLATE_EN);
    setTemplateZh(DEFAULT_FEEDBACK_TEMPLATE_ZH);
  };

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    const trimmedHotkey = hotkey.trim();
    if (trimmedHotkey.length === 0) {
      setErrorMsg(t("settings.hotkeyRequired"));
      return;
    }

    setErrorMsg(null);
    setIsSaving(true);
    const nextPrefs: UserPreferences = {
      ...preferences,
      hotkey: trimmedHotkey,
      language,
      auto_enter: autoEnter,
      hide_dock_icon: hideDockIcon,
      default_terminal: defaultTerminal,
      auto_expand_on_scroll: autoExpandOnScroll,
      hide_on_blur: hideOnBlur,
      window_draggable: windowDraggable,
      feedback_template_en: templateEn,
      feedback_template_zh: templateZh,
    };

    try {
      await tauriApi.savePreferences(nextPrefs);
      onSaved(nextPrefs);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setIsSaving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/35 p-4 backdrop-blur-[2px]"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !isSaving) {
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("settings.title")}
        className="nf-shell flex max-h-[86vh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border nf-border shadow-2xl"
      >
        {/* Header */}
        <div className="flex shrink-0 items-center justify-between border-b nf-border px-4 py-3">
          <h2 className="text-sm font-semibold text-neutral-900 dark:text-neutral-100">
            {t("settings.title")}
          </h2>
          <button
            type="button"
            onClick={onClose}
            disabled={isSaving}
            aria-label={t("common.close")}
            className="rounded-md px-2 py-1 text-xs text-neutral-500 transition-colors hover:bg-black/[0.06] hover:text-neutral-900 dark:text-neutral-400 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
          >
            ✕
          </button>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="flex min-h-0 flex-1 flex-col">
          <div className="nf-scroll min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-3.5 text-xs">
            {/* Hotkey & Language */}
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div>
                <label
                  htmlFor="nf-settings-hotkey"
                  className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                >
                  {t("settings.hotkey")}
                </label>
                <input
                  id="nf-settings-hotkey"
                  type="text"
                  value={hotkey}
                  onChange={(e) => setHotkey(e.target.value)}
                  className="w-full rounded-lg border nf-border bg-white/80 px-3 py-1.5 font-mono text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800/80"
                />
                <p className="mt-1 text-[10.5px] text-neutral-500">
                  {t("settings.hotkeyHint")}
                </p>
              </div>

              <div>
                <label
                  htmlFor="nf-settings-language"
                  className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                >
                  {t("settings.language")}
                </label>
                <select
                  id="nf-settings-language"
                  value={language}
                  onChange={(e) => setLanguage(normalizeLang(e.target.value))}
                  className="w-full rounded-lg border nf-border bg-white/80 px-3 py-1.5 text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800/80"
                >
                  <option value="en">{t("settings.languageEn")}</option>
                  <option value="zh">{t("settings.languageZh")}</option>
                </select>
              </div>
            </div>

            {/* Default Terminal */}
            <div>
              <label
                htmlFor="nf-settings-terminal"
                className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
              >
                {t("settings.defaultTerminal")}
              </label>
              <select
                id="nf-settings-terminal"
                value={defaultTerminal}
                onChange={(e) =>
                  setDefaultTerminal(normalizeDefaultTerminal(e.target.value))
                }
                className="w-full rounded-lg border nf-border bg-white/80 px-3 py-1.5 text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800/80"
              >
                <option value="ghostty">{t("settings.terminalGhostty")}</option>
                <option value="iterm2">{t("settings.terminalITerm2")}</option>
                <option value="terminal">{t("settings.terminalApple")}</option>
              </select>
              <p className="mt-1 text-[10.5px] text-neutral-500">
                {t("settings.defaultTerminalHint")}
              </p>
            </div>

            {/* Appearance & Code Highlight Themes */}
            {onAppearanceChange && (
              <div className="space-y-3 rounded-xl border nf-border bg-white/50 p-3 dark:bg-neutral-900/40">
                <div className="text-[11px] font-semibold text-neutral-700 dark:text-neutral-200">
                  {t("settings.appearanceSection")}
                </div>

                <label className="flex cursor-pointer items-center gap-2 select-none">
                  <input
                    type="checkbox"
                    data-testid="settings-follow-system-theme"
                    checked={appearance.followSystemTheme}
                    onChange={(e) =>
                      onAppearanceChange({
                        ...appearance,
                        followSystemTheme: e.target.checked,
                      })
                    }
                    className="rounded border-neutral-300 text-blue-600"
                  />
                  <span className="font-medium text-neutral-800 dark:text-neutral-100">
                    {t("settings.followSystemTheme")}
                  </span>
                </label>

                <div className={appearance.followSystemTheme ? "opacity-55" : ""}>
                  <label
                    htmlFor="nf-settings-theme-mode"
                    className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                  >
                    {t("settings.themeMode")}
                  </label>
                  <select
                    id="nf-settings-theme-mode"
                    data-testid="settings-theme-mode"
                    disabled={appearance.followSystemTheme}
                    value={appearance.manualThemeMode}
                    onChange={(e) =>
                      onAppearanceChange({
                        ...appearance,
                        manualThemeMode: normalizeAppThemeMode(e.target.value),
                      })
                    }
                    className="w-full rounded-lg border nf-border bg-white/80 px-3 py-1.5 text-xs outline-none focus:border-blue-500/60 disabled:cursor-not-allowed dark:bg-neutral-800/80"
                  >
                    <option value="light">{t("settings.themeLight")}</option>
                    <option value="dark">{t("settings.themeDark")}</option>
                    <option value="schedule">{t("settings.themeSchedule")}</option>
                  </select>
                </div>

                {/* Overlay opacity slider */}
                <div>
                  <div className="mb-1 flex items-center justify-between">
                    <label
                      htmlFor="nf-settings-overlay-opacity"
                      className="font-medium text-neutral-700 dark:text-neutral-300"
                    >
                      {t("settings.overlayOpacity")}
                    </label>
                    <span
                      data-testid="settings-overlay-opacity-value"
                      className="font-mono text-[11px] font-semibold text-neutral-600 dark:text-neutral-300"
                    >
                      {Math.round((appearance.overlayOpacity ?? 0.96) * 100)}%
                    </span>
                  </div>
                  <input
                    id="nf-settings-overlay-opacity"
                    data-testid="settings-overlay-opacity"
                    type="range"
                    min={55}
                    max={100}
                    step={1}
                    value={Math.round((appearance.overlayOpacity ?? 0.96) * 100)}
                    onChange={(e) =>
                      onAppearanceChange({
                        ...appearance,
                        overlayOpacity: normalizeOverlayOpacity(
                          Number(e.target.value) / 100,
                        ),
                      })
                    }
                    className="w-full accent-blue-600"
                  />
                  <p className="mt-0.5 text-[10.5px] text-neutral-500">
                    {t("settings.overlayOpacityHint")}
                  </p>
                </div>

                <div className="border-t nf-border pt-2.5 space-y-2.5">
                  <label className="flex cursor-pointer items-center gap-2 select-none">
                    <input
                      type="checkbox"
                      data-testid="settings-sync-code-theme"
                      checked={appearance.syncCodeThemeWithAppearance}
                      onChange={(e) =>
                        onAppearanceChange({
                          ...appearance,
                          syncCodeThemeWithAppearance: e.target.checked,
                        })
                      }
                      className="rounded border-neutral-300 text-blue-600"
                    />
                    <span className="font-medium text-neutral-800 dark:text-neutral-100">
                      {t("settings.syncCodeTheme")}
                    </span>
                  </label>

                  {appearance.syncCodeThemeWithAppearance ? (
                    <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                      <div>
                        <label
                          htmlFor="nf-settings-code-theme-light"
                          className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                        >
                          {t("settings.codeThemeLight")}
                        </label>
                        <select
                          id="nf-settings-code-theme-light"
                          data-testid="settings-code-theme-light"
                          value={appearance.codeThemeLight}
                          onChange={(e) =>
                            onAppearanceChange({
                              ...appearance,
                              codeThemeLight: normalizeCodeTheme(e.target.value),
                            })
                          }
                          className="w-full rounded-lg border nf-border bg-white/80 px-2.5 py-1.5 text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800/80"
                        >
                          {CODE_THEMES.map((theme) => (
                            <option key={theme.id} value={theme.id}>
                              {theme.label}
                            </option>
                          ))}
                        </select>
                      </div>

                      <div>
                        <label
                          htmlFor="nf-settings-code-theme-dark"
                          className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                        >
                          {t("settings.codeThemeDark")}
                        </label>
                        <select
                          id="nf-settings-code-theme-dark"
                          data-testid="settings-code-theme-dark"
                          value={appearance.codeThemeDark}
                          onChange={(e) =>
                            onAppearanceChange({
                              ...appearance,
                              codeThemeDark: normalizeCodeTheme(e.target.value),
                            })
                          }
                          className="w-full rounded-lg border nf-border bg-white/80 px-2.5 py-1.5 text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800/80"
                        >
                          {CODE_THEMES.map((theme) => (
                            <option key={theme.id} value={theme.id}>
                              {theme.label}
                            </option>
                          ))}
                        </select>
                      </div>
                    </div>
                  ) : (
                    <div>
                      <label
                        htmlFor="nf-settings-code-theme"
                        className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                      >
                        {t("settings.codeTheme")}
                      </label>
                      <select
                        id="nf-settings-code-theme"
                        data-testid="settings-code-theme-unified"
                        value={appearance.codeThemeUnified}
                        onChange={(e) => {
                          const nextTheme = normalizeCodeTheme(e.target.value);
                          onAppearanceChange({
                            ...appearance,
                            codeThemeUnified: nextTheme,
                          });
                          onCodeThemeChange?.(nextTheme);
                        }}
                        className="w-full rounded-lg border nf-border bg-white/80 px-2.5 py-1.5 text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800/80"
                      >
                        {CODE_THEMES.map((theme) => (
                          <option key={theme.id} value={theme.id}>
                            {theme.label}
                          </option>
                        ))}
                      </select>
                    </div>
                  )}
                  <p className="text-[10.5px] text-neutral-500">
                    {t("settings.codeThemeHint")}
                  </p>
                </div>
              </div>
            )}

            {!onAppearanceChange && onCodeThemeChange && (
              <div>
                <label
                  htmlFor="nf-settings-code-theme"
                  className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                >
                  {t("settings.codeTheme")}
                </label>
                <select
                  id="nf-settings-code-theme"
                  value={codeTheme}
                  onChange={(e) =>
                    onCodeThemeChange(normalizeCodeTheme(e.target.value))
                  }
                  className="w-full rounded-lg border nf-border bg-white/80 px-3 py-1.5 text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800/80"
                >
                  {CODE_THEMES.map((theme) => (
                    <option key={theme.id} value={theme.id}>
                      {theme.label}
                    </option>
                  ))}
                </select>
                <p className="mt-1 text-[10.5px] text-neutral-500">
                  {t("settings.codeThemeHint")}
                </p>
              </div>
            )}

            {/* Behavior toggles */}
            <div className="space-y-2 rounded-xl border nf-border bg-white/50 p-3 dark:bg-neutral-900/40">
              <label className="flex cursor-pointer items-center gap-2 select-none">
                <input
                  type="checkbox"
                  checked={autoEnter}
                  onChange={(e) => setAutoEnter(e.target.checked)}
                  className="rounded border-neutral-300 text-blue-600"
                />
                <span className="font-medium text-neutral-800 dark:text-neutral-100">
                  {t("settings.autoEnter")}
                </span>
              </label>

              <label className="flex cursor-pointer items-center gap-2 select-none">
                <input
                  type="checkbox"
                  checked={hideDockIcon}
                  onChange={(e) => setHideDockIcon(e.target.checked)}
                  className="rounded border-neutral-300 text-blue-600"
                />
                <span className="font-medium text-neutral-800 dark:text-neutral-100">
                  {t("settings.hideDockIcon")}
                </span>
              </label>

              <label className="flex cursor-pointer items-center gap-2 select-none">
                <input
                  type="checkbox"
                  checked={autoExpandOnScroll}
                  onChange={(e) => setAutoExpandOnScroll(e.target.checked)}
                  className="rounded border-neutral-300 text-blue-600"
                />
                <span className="font-medium text-neutral-800 dark:text-neutral-100">
                  {t("settings.autoExpandOnScroll")}
                </span>
              </label>

              <label className="flex cursor-pointer items-center gap-2 select-none">
                <input
                  type="checkbox"
                  checked={hideOnBlur}
                  onChange={(e) => setHideOnBlur(e.target.checked)}
                  className="rounded border-neutral-300 text-blue-600"
                />
                <span className="font-medium text-neutral-800 dark:text-neutral-100">
                  {t("settings.hideOnBlur")}
                </span>
              </label>

              {onClosePopoverOnOutsideClickChange && (
                <label className="flex cursor-pointer items-center gap-2 select-none">
                  <input
                    type="checkbox"
                    data-testid="settings-close-popover-outside"
                    checked={closePopoverOnOutsideClick}
                    onChange={(e) =>
                      onClosePopoverOnOutsideClickChange(e.target.checked)
                    }
                    className="rounded border-neutral-300 text-blue-600"
                  />
                  <span className="font-medium text-neutral-800 dark:text-neutral-100">
                    {t("settings.closePopoverOnOutsideClick")}
                  </span>
                </label>
              )}

              <label className="flex cursor-pointer items-center gap-2 select-none">
                <input
                  type="checkbox"
                  checked={windowDraggable}
                  onChange={(e) => setWindowDraggable(e.target.checked)}
                  className="rounded border-neutral-300 text-blue-600"
                />
                <span className="font-medium text-neutral-800 dark:text-neutral-100">
                  {t("settings.windowDraggable")}
                </span>
              </label>
            </div>

            {/* Templates */}
            <div className="space-y-2.5">
              <div className="flex items-center justify-between">
                <span className="text-[11px] text-neutral-500">
                  {t("settings.templateHint")}
                </span>
                <button
                  type="button"
                  onClick={handleResetTemplates}
                  className="rounded-md border nf-border px-2 py-0.5 text-[11px] font-medium text-neutral-600 transition-colors hover:bg-black/[0.04] hover:text-neutral-900 dark:text-neutral-300 dark:hover:bg-white/[0.06]"
                >
                  {t("settings.resetTemplates")}
                </button>
              </div>

              <div>
                <label
                  htmlFor="nf-settings-template-en"
                  className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                >
                  {t("settings.templateEn")}
                </label>
                <textarea
                  id="nf-settings-template-en"
                  rows={4}
                  value={templateEn}
                  onChange={(e) => setTemplateEn(e.target.value)}
                  className="w-full resize-y rounded-lg border nf-border bg-white/80 px-3 py-1.5 font-mono text-[11.5px] outline-none focus:border-blue-500/60 dark:bg-neutral-800/80"
                />
              </div>

              <div>
                <label
                  htmlFor="nf-settings-template-zh"
                  className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                >
                  {t("settings.templateZh")}
                </label>
                <textarea
                  id="nf-settings-template-zh"
                  rows={4}
                  value={templateZh}
                  onChange={(e) => setTemplateZh(e.target.value)}
                  className="w-full resize-y rounded-lg border nf-border bg-white/80 px-3 py-1.5 font-mono text-[11.5px] outline-none focus:border-blue-500/60 dark:bg-neutral-800/80"
                />
              </div>
            </div>

            {onCheckForUpdate && (
              <div className="flex items-center justify-between gap-3 rounded-xl border nf-border bg-white/50 p-3 dark:bg-neutral-900/40">
                <div className="min-w-0">
                  <div className="font-medium text-neutral-800 dark:text-neutral-100">
                    {t("settings.updatesSection")}
                  </div>
                  <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[11px] text-neutral-500">
                    <span>
                      {t("settings.currentVersion", {
                        version: updateInfo?.current_version || appVersion,
                      })}
                    </span>
                    {updateStatus === "up_to_date" && (
                      <span className="text-emerald-600 dark:text-emerald-400">
                        · {t("settings.upToDate")}
                      </span>
                    )}
                    {updateStatus === "ready" && updateInfo && (
                      <span className="font-medium text-blue-600 dark:text-blue-400">
                        · {t("settings.updateReady", { version: updateInfo.latest_version })}
                      </span>
                    )}
                    {updateStatus === "available" && updateInfo?.has_update && (
                      <span className="font-medium text-blue-600 dark:text-blue-400">
                        · {t("settings.updateAvailable", { version: updateInfo.latest_version })}
                      </span>
                    )}
                  </div>
                </div>
                <button
                  type="button"
                  data-testid="settings-check-updates"
                  disabled={updateStatus === "checking" || updateStatus === "downloading"}
                  onClick={onCheckForUpdate}
                  className="shrink-0 rounded-lg border nf-border bg-white px-2.5 py-1.5 text-[11px] font-medium text-neutral-700 transition-colors hover:bg-neutral-50 disabled:opacity-50 dark:bg-neutral-800 dark:text-neutral-200 dark:hover:bg-neutral-700"
                >
                  {updateStatus === "checking"
                    ? t("settings.checkingUpdates")
                    : t("settings.checkUpdates")}
                </button>
              </div>
            )}

            {errorMsg && (
              <div
                role="alert"
                className="rounded-lg border border-red-400/50 bg-red-500/10 px-3 py-2 text-[11px] text-red-700 dark:text-red-300"
              >
                {errorMsg}
              </div>
            )}
          </div>

          {/* Footer */}
          <div className="flex shrink-0 items-center justify-end gap-2 border-t nf-border px-4 py-3">
            <button
              type="button"
              onClick={onClose}
              disabled={isSaving}
              className="rounded-lg border nf-border px-3 py-1.5 text-xs font-medium text-neutral-700 transition-colors hover:bg-black/[0.04] disabled:opacity-50 dark:text-neutral-300 dark:hover:bg-white/[0.06]"
            >
              {t("settings.cancel")}
            </button>
            <button
              type="submit"
              disabled={isSaving}
              className="rounded-lg bg-blue-600 px-3.5 py-1.5 text-xs font-semibold text-white shadow-sm transition-colors hover:bg-blue-700 disabled:cursor-not-allowed disabled:opacity-45"
            >
              {isSaving ? t("settings.saving") : t("settings.save")}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
