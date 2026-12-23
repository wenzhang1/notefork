import { useEffect } from "react";
import noteforkIcon from "../assets/notefork-icon.png";
import { useI18n } from "../i18n";
import type { AppUpdateStatus, UpdateCheckResult } from "../types/domain";

export interface AboutModalProps {
  appVersion: string;
  updateStatus: AppUpdateStatus;
  updateInfo: UpdateCheckResult | null;
  onCheckForUpdate: () => void;
  onApplyUpdate: () => void;
  onOpenGitHub: () => void;
  onClose: () => void;
}

export function AboutModal({
  appVersion,
  updateStatus,
  updateInfo,
  onCheckForUpdate,
  onApplyUpdate,
  onOpenGitHub,
  onClose,
}: AboutModalProps) {
  const { t } = useI18n();

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) {
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown, true);
    return () => window.removeEventListener("keydown", handleKeyDown, true);
  }, [onClose]);

  const displayedVersion = updateInfo?.current_version || appVersion;

  return (
    <div
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/35 p-4 backdrop-blur-[2px]"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("about.title")}
        data-testid="about-modal"
        className="nf-shell w-full max-w-sm overflow-hidden rounded-2xl border nf-border shadow-2xl"
      >
        <div className="flex items-center justify-end px-3 pt-2.5">
          <button
            type="button"
            onClick={onClose}
            aria-label={t("common.close")}
            className="rounded-md px-2 py-1 text-xs text-neutral-500 transition-colors hover:bg-black/[0.06] hover:text-neutral-900 dark:text-neutral-400 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
          >
            ✕
          </button>
        </div>

        <div className="flex flex-col items-center px-6 pb-5 pt-1 text-center">
          <img
            src={noteforkIcon}
            alt="NoteFork"
            className="h-16 w-16 rounded-2xl shadow-md"
          />
          <h2 className="mt-3 text-base font-bold tracking-tight text-neutral-900 dark:text-neutral-50">
            {t("app.name")}
          </h2>
          <span className="mt-1 rounded-full bg-black/[0.06] px-2.5 py-0.5 font-mono text-[11px] font-medium text-neutral-600 dark:bg-white/[0.1] dark:text-neutral-300">
            v{displayedVersion}
          </span>

          <p className="mt-3 text-xs leading-relaxed text-neutral-600 dark:text-neutral-300">
            {t("about.description")}
          </p>

          <div className="mt-3 flex flex-wrap justify-center gap-1.5 text-[10.5px] font-medium text-neutral-500 dark:text-neutral-400">
            <span className="rounded-md bg-black/[0.045] px-2 py-0.5 dark:bg-white/[0.07]">
              Claude Code
            </span>
            <span className="rounded-md bg-black/[0.045] px-2 py-0.5 dark:bg-white/[0.07]">
              Codex
            </span>
            <span className="rounded-md bg-black/[0.045] px-2 py-0.5 dark:bg-white/[0.07]">
              Antigravity
            </span>
            <span className="rounded-md bg-black/[0.045] px-2 py-0.5 dark:bg-white/[0.07]">
              Cursor
            </span>
          </div>

          <div className="mt-4 flex w-full items-center justify-center gap-2">
            {updateStatus === "ready" ? (
              <button
                type="button"
                data-testid="about-restart-update-btn"
                onClick={onApplyUpdate}
                className="rounded-lg bg-blue-600 px-3 py-1.5 text-xs font-semibold text-white shadow-sm transition-colors hover:bg-blue-700"
              >
                {t("update.restartNow")}
              </button>
            ) : (
              <button
                type="button"
                data-testid="about-check-updates-btn"
                disabled={updateStatus === "checking" || updateStatus === "downloading"}
                onClick={onCheckForUpdate}
                className="rounded-lg border nf-border bg-white/80 px-3 py-1.5 text-xs font-medium text-neutral-700 transition-colors hover:bg-white disabled:opacity-50 dark:bg-neutral-800/80 dark:text-neutral-200 dark:hover:bg-neutral-800"
              >
                {updateStatus === "checking"
                  ? t("settings.checkingUpdates")
                  : t("settings.checkUpdates")}
              </button>
            )}
            <button
              type="button"
              data-testid="about-github-btn"
              onClick={onOpenGitHub}
              className="rounded-lg border nf-border bg-white/80 px-3 py-1.5 text-xs font-medium text-neutral-700 transition-colors hover:bg-white dark:bg-neutral-800/80 dark:text-neutral-200 dark:hover:bg-neutral-800"
            >
              {t("about.github")}
            </button>
          </div>

          <p className="mt-4 text-[10.5px] text-neutral-400">
            {t("about.footer")}
          </p>
        </div>
      </div>
    </div>
  );
}
