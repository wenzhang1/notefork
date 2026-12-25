import { useCallback, useEffect, useMemo, useState } from "react";
import {
  loadSavedAppearanceSettings,
  resolveActiveCodeTheme,
  resolveAppTheme,
  saveAppearanceSettings,
  type AppearanceSettings,
  type CodeThemeId,
} from "../lib/codeThemes";

export function useAppearance() {
  const [leftSidebarCollapsed, setLeftSidebarCollapsed] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem("notefork:leftSidebarCollapsed") === "1";
    } catch {
      return false;
    }
  });
  const [rightSidebarCollapsed, setRightSidebarCollapsed] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem("notefork:rightSidebarCollapsed") === "1";
    } catch {
      return false;
    }
  });

  const handleToggleLeftSidebar = useCallback(() => {
    setLeftSidebarCollapsed((prev) => {
      const next = !prev;
      try {
        window.localStorage.setItem("notefork:leftSidebarCollapsed", next ? "1" : "0");
      } catch {
        // Ignore storage errors in restricted environments.
      }
      return next;
    });
  }, []);

  const handleToggleRightSidebar = useCallback(() => {
    setRightSidebarCollapsed((prev) => {
      const next = !prev;
      try {
        window.localStorage.setItem("notefork:rightSidebarCollapsed", next ? "1" : "0");
      } catch {
        // Ignore storage errors in restricted environments.
      }
      return next;
    });
  }, []);

  const [appearance, setAppearance] = useState<AppearanceSettings>(() =>
    loadSavedAppearanceSettings(),
  );
  const [systemPrefersDark, setSystemPrefersDark] = useState<boolean>(() => {
    try {
      return Boolean(window.matchMedia?.("(prefers-color-scheme: dark)").matches);
    } catch {
      return false;
    }
  });
  const [scheduleClockTick, setScheduleClockTick] = useState<number>(0);

  useEffect(() => {
    if (typeof window.matchMedia !== "function") {
      return;
    }
    const mql = window.matchMedia("(prefers-color-scheme: dark)");
    setSystemPrefersDark(mql.matches);
    const onChange = (event: MediaQueryListEvent) => {
      setSystemPrefersDark(event.matches);
    };
    if (typeof mql.addEventListener === "function") {
      mql.addEventListener("change", onChange);
      return () => mql.removeEventListener("change", onChange);
    }
    return undefined;
  }, []);

  useEffect(() => {
    if (appearance.followSystemTheme || appearance.manualThemeMode !== "schedule") {
      return;
    }
    const timer = window.setInterval(() => {
      setScheduleClockTick((tick) => tick + 1);
    }, 60_000);
    return () => window.clearInterval(timer);
  }, [appearance.followSystemTheme, appearance.manualThemeMode]);

  const resolvedAppTheme = useMemo(() => {
    void scheduleClockTick;
    return resolveAppTheme(appearance, systemPrefersDark);
  }, [appearance, systemPrefersDark, scheduleClockTick]);

  const codeTheme = useMemo(
    () => resolveActiveCodeTheme(appearance, resolvedAppTheme),
    [appearance, resolvedAppTheme],
  );

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", resolvedAppTheme);
    document.documentElement.setAttribute("data-code-theme", codeTheme);
    document.documentElement.style.setProperty(
      "--nf-bg-alpha",
      String(appearance.overlayOpacity ?? 0.96),
    );
  }, [resolvedAppTheme, codeTheme, appearance.overlayOpacity]);

  const handleAppearanceChange = useCallback(
    (next: AppearanceSettings) => {
      setAppearance(next);
      const nextResolved = resolveAppTheme(next, systemPrefersDark);
      const nextCode = resolveActiveCodeTheme(next, nextResolved);
      saveAppearanceSettings(next, nextCode);
    },
    [systemPrefersDark],
  );

  const handleCodeThemeChange = useCallback(
    (nextTheme: CodeThemeId) => {
      setAppearance((prev) => {
        const next: AppearanceSettings = prev.syncCodeThemeWithAppearance
          ? resolvedAppTheme === "dark"
            ? { ...prev, codeThemeDark: nextTheme }
            : { ...prev, codeThemeLight: nextTheme }
          : { ...prev, codeThemeUnified: nextTheme };
        saveAppearanceSettings(next, nextTheme);
        return next;
      });
    },
    [resolvedAppTheme],
  );

  const [closePopoverOnOutsideClick, setClosePopoverOnOutsideClick] = useState<boolean>(
    () => {
      try {
        return (
          window.localStorage.getItem("notefork:closePopoverOnOutsideClick") === "1"
        );
      } catch {
        return false;
      }
    },
  );
  const handleClosePopoverOnOutsideClickChange = useCallback((next: boolean) => {
    setClosePopoverOnOutsideClick(next);
    try {
      window.localStorage.setItem(
        "notefork:closePopoverOnOutsideClick",
        next ? "1" : "0",
      );
    } catch {
      // Ignore storage errors.
    }
  }, []);

  return {
    leftSidebarCollapsed,
    rightSidebarCollapsed,
    handleToggleLeftSidebar,
    handleToggleRightSidebar,
    appearance,
    resolvedAppTheme,
    codeTheme,
    handleAppearanceChange,
    handleCodeThemeChange,
    closePopoverOnOutsideClick,
    handleClosePopoverOnOutsideClickChange,
  };
}
