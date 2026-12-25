import { useCallback, useEffect, useRef, useState } from "react";
import type { I18nKey } from "../i18n";
import { tauriApi } from "../lib/tauriApi";
import type { AppUpdateStatus, UpdateCheckResult } from "../types/domain";

interface UseAppUpdaterOptions {
  showToast: (text: string, tone?: "info" | "error") => void;
  t: (key: I18nKey, vars?: Record<string, string | number>) => string;
}

export function useAppUpdater({ showToast, t }: UseAppUpdaterOptions) {
  const [appVersion, setAppVersion] = useState<string>("0.3.4");
  const [updateStatus, setUpdateStatus] = useState<AppUpdateStatus>("idle");
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const manualCheckUpdateRef = useRef<() => void>(() => {});

  // Silent background update check (3s after mount + every 6 hours)
  useEffect(() => {
    let cancelled = false;
    const runSilentCheck = async () => {
      try {
        const res = await tauriApi.checkForUpdate();
        if (cancelled || !res || typeof res.has_update !== "boolean") {
          return;
        }
        setUpdateInfo(res);
        setAppVersion(res.current_version);
        if (res.has_update) {
          setUpdateStatus((prev) =>
            prev === "downloading" || prev === "ready" ? prev : "available",
          );
        } else {
          setUpdateStatus((prev) =>
            prev === "downloading" || prev === "ready" ? prev : "up_to_date",
          );
        }
      } catch {
        // Silent failure on background check (offline or test environment).
      }
    };
    const initialTimer = window.setTimeout(() => {
      void runSilentCheck();
    }, 3000);
    const intervalId = window.setInterval(() => {
      void runSilentCheck();
    }, 6 * 60 * 60 * 1000);
    return () => {
      cancelled = true;
      window.clearTimeout(initialTimer);
      window.clearInterval(intervalId);
    };
  }, []);

  const handleManualCheckForUpdate = useCallback(async () => {
    setUpdateStatus("checking");
    setUpdateError(null);
    try {
      const res = await tauriApi.checkForUpdate();
      if (!res || typeof res.has_update !== "boolean") {
        setUpdateStatus("idle");
        return;
      }
      setUpdateInfo(res);
      setAppVersion(res.current_version);
      if (res.has_update) {
        setUpdateStatus("available");
      } else {
        setUpdateStatus("up_to_date");
        showToast(t("toast.updateUpToDate", { version: res.current_version }));
      }
    } catch (err) {
      setUpdateStatus("idle");
      showToast(t("toast.updateCheckFailed", { error: String(err) }), "error");
    }
  }, [showToast, t]);

  const handleDownloadUpdate = useCallback(async () => {
    if (!updateInfo || !updateInfo.asset_name || !updateInfo.asset_url) {
      return;
    }
    setUpdateStatus("downloading");
    setUpdateError(null);
    try {
      await tauriApi.downloadUpdate(
        updateInfo.latest_version,
        updateInfo.asset_name,
        updateInfo.asset_url,
        updateInfo.checksums_url,
      );
      setUpdateStatus("ready");
      showToast(t("toast.updateReady", { version: updateInfo.latest_version }));
    } catch (err) {
      setUpdateError(String(err));
      setUpdateStatus("error");
    }
  }, [updateInfo, showToast, t]);

  const handleApplyUpdate = useCallback(async () => {
    try {
      await tauriApi.applyUpdateAndRestart();
    } catch (err) {
      setUpdateError(String(err));
      setUpdateStatus("error");
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [showToast, t]);

  const handleCopyUpdateCommand = useCallback(async () => {
    if (!updateInfo?.install_command) {
      return;
    }
    try {
      await tauriApi.copyToClipboard(updateInfo.install_command);
    } catch {
      try {
        await navigator.clipboard?.writeText(updateInfo.install_command);
      } catch {
        // Ignore clipboard permission errors in test environments.
      }
    }
    showToast(t("toast.updateCommandCopied"));
  }, [updateInfo, showToast, t]);

  const handleRunUpdateInTerminal = useCallback(async () => {
    try {
      await tauriApi.runUpdateInTerminal();
    } catch (err) {
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [showToast, t]);

  const handleOpenReleaseUrl = useCallback(async () => {
    if (!updateInfo?.release_url) {
      return;
    }
    try {
      await tauriApi.openReleaseUrl(updateInfo.release_url);
    } catch (err) {
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [updateInfo, showToast, t]);

  const handleOpenGitHubRepo = useCallback(async () => {
    try {
      await tauriApi.openReleaseUrl("https://github.com/wenzhang1/notefork");
    } catch (err) {
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [showToast, t]);

  manualCheckUpdateRef.current = () => {
    void handleManualCheckForUpdate();
  };

  return {
    appVersion,
    setAppVersion,
    updateStatus,
    updateInfo,
    updateError,
    manualCheckUpdateRef,
    handleManualCheckForUpdate,
    handleDownloadUpdate,
    handleApplyUpdate,
    handleCopyUpdateCommand,
    handleRunUpdateInTerminal,
    handleOpenReleaseUrl,
    handleOpenGitHubRepo,
  };
}
