import { useCallback, useEffect, useState } from "react";
import { useI18n } from "../i18n";
import { terminalDisplayName } from "../lib/formatters";
import { tauriApi } from "../lib/tauriApi";
import type { WorktreeView } from "../types/domain";

export interface WorktreeManagerProps {
  defaultTerminal?: string;
  onClose: () => void;
  onToast?: (text: string, tone?: "info" | "error") => void;
  onRemoved?: () => Promise<void> | void;
}

export function WorktreeManager({
  defaultTerminal,
  onClose,
  onToast,
  onRemoved,
}: WorktreeManagerProps) {
  const { t } = useI18n();
  const terminalName = terminalDisplayName(defaultTerminal);
  const [worktrees, setWorktrees] = useState<WorktreeView[]>([]);
  const [loading, setLoading] = useState(true);
  const [busyPath, setBusyPath] = useState<string | null>(null);
  const [confirmForcePath, setConfirmForcePath] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const loadWorktrees = useCallback(async () => {
    setLoading(true);
    setErrorMsg(null);
    try {
      const list = await tauriApi.listWorktrees();
      setWorktrees(list);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadWorktrees();
  }, [loadWorktrees]);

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

  const handleReveal = async (wtPath: string, openInGhostty: boolean) => {
    setErrorMsg(null);
    try {
      await tauriApi.revealWorktree(wtPath, openInGhostty);
    } catch (err) {
      setErrorMsg(String(err));
      onToast?.(t("toast.error", { error: String(err) }), "error");
    }
  };

  const handleRemove = async (wt: WorktreeView, force: boolean) => {
    if (wt.status.is_dirty && !force) {
      setConfirmForcePath(wt.record.path);
      return;
    }

    setBusyPath(wt.record.path);
    setErrorMsg(null);
    try {
      await tauriApi.removeWorktree(wt.record.repo_root, wt.record.path, force);
      setConfirmForcePath(null);
      await loadWorktrees();
      await onRemoved?.();
      onToast?.(t("toast.worktreeRemoved"));
    } catch (err) {
      setErrorMsg(String(err));
      if (!force) {
        setConfirmForcePath(wt.record.path);
      }
    } finally {
      setBusyPath(null);
    }
  };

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
        aria-label={t("worktrees.title")}
        className="nf-shell flex max-h-[82vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border nf-border shadow-2xl"
      >
        {/* Header */}
        <div className="flex shrink-0 items-center justify-between border-b nf-border px-4 py-3">
          <h2 className="text-sm font-semibold text-neutral-900 dark:text-neutral-100">
            {t("worktrees.title")}
          </h2>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("common.close")}
            className="rounded-md px-2 py-1 text-xs text-neutral-500 transition-colors hover:bg-black/[0.06] hover:text-neutral-900 dark:text-neutral-400 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
          >
            ✕
          </button>
        </div>

        {/* Body */}
        <div className="nf-scroll min-h-0 flex-1 space-y-2.5 overflow-y-auto px-4 py-3.5 text-xs">
          {errorMsg && (
            <div
              role="alert"
              className="rounded-lg border border-red-400/50 bg-red-500/10 px-3 py-2 text-[11px] text-red-700 dark:text-red-300"
            >
              {errorMsg}
            </div>
          )}

          {loading ? (
            <div className="py-8 text-center text-neutral-500">
              {t("worktrees.loading")}
            </div>
          ) : worktrees.length === 0 ? (
            <div className="rounded-xl border border-dashed nf-border py-8 text-center text-neutral-500">
              {t("worktrees.empty")}
            </div>
          ) : (
            worktrees.map((wt) => {
              const { record, status } = wt;
              const isBusy = busyPath === record.path;
              const awaitingForce = confirmForcePath === record.path;

              return (
                <div
                  key={record.path}
                  className="rounded-xl border nf-border bg-white/70 p-3 dark:bg-neutral-900/50"
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-[12.5px] font-semibold text-neutral-900 dark:text-neutral-100">
                      {record.label || record.branch_name}
                    </span>

                    {!status.exists ? (
                      <span className="rounded-full bg-red-500/15 px-2 py-0.5 text-[10.5px] font-medium text-red-700 dark:text-red-300">
                        {t("worktrees.missing")}
                      </span>
                    ) : status.is_dirty ? (
                      <span className="rounded-full bg-amber-500/15 px-2 py-0.5 text-[10.5px] font-medium text-amber-800 dark:text-amber-300">
                        {t("worktrees.dirty", { count: status.changed_files })}
                      </span>
                    ) : (
                      <span className="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10.5px] font-medium text-emerald-700 dark:text-emerald-300">
                        {t("worktrees.clean")}
                      </span>
                    )}
                  </div>

                  <div className="mt-1.5 space-y-0.5 text-[11px] text-neutral-600 dark:text-neutral-400">
                    <div className="break-all font-mono">{record.path}</div>
                    <div className="flex flex-wrap gap-x-3 gap-y-0.5">
                      <span>{record.repo_root}</span>
                      <span>{t("worktrees.branchLabel", { branch: record.branch_name })}</span>
                      <span>{t("worktrees.baseRef", { ref: record.base_ref })}</span>
                    </div>
                  </div>

                  {awaitingForce ? (
                    <div className="mt-2.5 flex flex-wrap items-center gap-2 rounded-lg border border-amber-400/50 bg-amber-500/10 px-2.5 py-2 text-[11px] text-amber-900 dark:text-amber-200">
                      <span>
                        {status.changed_files > 0
                          ? t("worktrees.confirmForceRemove", {
                              count: status.changed_files,
                            })
                          : t("worktrees.confirmForceRemoveFailed")}
                      </span>
                      <div className="ml-auto flex items-center gap-1.5">
                        <button
                          type="button"
                          disabled={isBusy}
                          onClick={() => void handleRemove(wt, true)}
                          className="rounded-md bg-red-600 px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-red-700 disabled:opacity-45"
                        >
                          {t("worktrees.forceRemove")}
                        </button>
                        <button
                          type="button"
                          disabled={isBusy}
                          onClick={() => setConfirmForcePath(null)}
                          className="rounded-md px-2 py-1 text-[11px] font-medium text-neutral-700 hover:bg-black/[0.06] dark:text-neutral-200 dark:hover:bg-white/[0.08]"
                        >
                          {t("common.cancel")}
                        </button>
                      </div>
                    </div>
                  ) : (
                    <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
                      <button
                        type="button"
                        disabled={!status.exists || isBusy}
                        onClick={() => void handleReveal(record.path, false)}
                        className="rounded-md border nf-border bg-white/80 px-2.5 py-1 text-[11px] font-medium text-neutral-700 transition-colors hover:bg-white disabled:cursor-not-allowed disabled:opacity-45 dark:bg-neutral-800/70 dark:text-neutral-200 dark:hover:bg-neutral-800"
                      >
                        {t("worktrees.revealFinder")}
                      </button>
                      <button
                        type="button"
                        disabled={!status.exists || isBusy}
                        onClick={() => void handleReveal(record.path, true)}
                        className="rounded-md border nf-border bg-white/80 px-2.5 py-1 text-[11px] font-medium text-neutral-700 transition-colors hover:bg-white disabled:cursor-not-allowed disabled:opacity-45 dark:bg-neutral-800/70 dark:text-neutral-200 dark:hover:bg-neutral-800"
                      >
                        {t("worktrees.openGhostty", { terminal: terminalName })}
                      </button>
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => void handleRemove(wt, false)}
                        className="ml-auto rounded-md border border-red-400/40 px-2.5 py-1 text-[11px] font-medium text-red-600 transition-colors hover:bg-red-500/10 disabled:opacity-45 dark:text-red-400"
                      >
                        {t("worktrees.remove")}
                      </button>
                    </div>
                  )}
                </div>
              );
            })
          )}
        </div>

        {/* Footer */}
        <div className="flex shrink-0 items-center justify-end border-t nf-border px-4 py-3">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border nf-border px-3 py-1.5 text-xs font-medium text-neutral-700 transition-colors hover:bg-black/[0.04] dark:text-neutral-300 dark:hover:bg-white/[0.06]"
          >
            {t("worktrees.close")}
          </button>
        </div>
      </div>
    </div>
  );
}
