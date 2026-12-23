import { useEffect, useMemo, useState, type FormEvent } from "react";
import { useI18n } from "../i18n";
import {
  DEFAULT_FEEDBACK_TEMPLATE_EN,
  DEFAULT_FEEDBACK_TEMPLATE_ZH,
  formatFeedbackPrompt,
} from "../lib/feedbackFormatter";
import {
  isClaudeDesktopApp,
  isCodexDesktopApp,
  terminalDisplayName,
} from "../lib/formatters";
import { tauriApi } from "../lib/tauriApi";
import type {
  Annotation,
  BranchLaunchResult,
  BranchRequest,
  FrontmostApp,
  GitCommitInfo,
  SessionDetail,
  SessionSummary,
  Turn,
  WorktreeBase,
} from "../types/domain";

const HANDOFF_CHAR_BUDGET = 12_000;

export interface BranchModalProps {
  targetTurn: Turn;
  session: SessionSummary;
  sessionDetail: SessionDetail | null;
  draftAnnotations: Annotation[];
  feedbackTemplate?: string;
  defaultTerminal?: string;
  summonedApp?: FrontmostApp | null;
  onClose: () => void;
  onLaunched: (result: BranchLaunchResult) => Promise<void>;
}

export function BranchModal({
  targetTurn,
  session,
  sessionDetail,
  draftAnnotations,
  feedbackTemplate,
  defaultTerminal,
  summonedApp = null,
  onClose,
  onLaunched,
}: BranchModalProps) {
  const { lang, t } = useI18n();
  const isAntigravity = session.harness === "antigravity";
  const isCursor = session.harness === "cursor";
  const isCodex = session.harness === "codex";
  const isHandoffHarness = isAntigravity || isCursor;
  const terminalName = terminalDisplayName(defaultTerminal);
  const isMatchingDesktop =
    (isCodex && isCodexDesktopApp(summonedApp)) ||
    (session.harness === "claude" && isClaudeDesktopApp(summonedApp));

  const [label, setLabel] = useState("");
  const [notes, setNotes] = useState("");
  const [pruningOpen, setPruningOpen] = useState(true);
  const [excludedIds, setExcludedIds] = useState<Set<string>>(() => new Set());
  const [isolateWorktree, setIsolateWorktree] = useState(false);
  const [openInNewWindow, setOpenInNewWindow] = useState(false);
  const [worktreeBaseMode, setWorktreeBaseMode] = useState<"current" | "commit">("current");
  const [commits, setCommits] = useState<GitCommitInfo[]>([]);
  const [selectedCommitSha, setSelectedCommitSha] = useState("");
  const [isGitRepo, setIsGitRepo] = useState<boolean>(
    () => !isHandoffHarness && Boolean(sessionDetail?.is_git_repo),
  );
  const [includeDrafts, setIncludeDrafts] = useState(false);
  const [openingPrompt, setOpeningPrompt] = useState("");
  const [isLaunching, setIsLaunching] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const allTurns = sessionDetail?.turns ?? [targetTurn];
  const candidateTurns = useMemo(
    () =>
      allTurns
        .filter((turn) => turn.index <= targetTurn.index)
        .sort((a, b) => a.index - b.index),
    [allTurns, targetTurn.index],
  );

  const turnIndexById = useMemo(() => {
    const map: Record<string, number> = {};
    for (const turn of allTurns) {
      map[turn.id] = turn.index;
    }
    return map;
  }, [allTurns]);

  // Reset per-branch local exclusions when target turn or session changes
  useEffect(() => {
    setExcludedIds(new Set());
    setIsolateWorktree(false);
    setOpenInNewWindow(false);
    setWorktreeBaseMode("current");
    setErrorMsg(null);
  }, [session.id, targetTurn.id]);

  // Check git repo status & load commits via listGitCommits for Claude Code / Codex
  useEffect(() => {
    if (isHandoffHarness) {
      setIsGitRepo(false);
      setCommits([]);
      setSelectedCommitSha("");
      return;
    }

    let cancelled = false;
    setIsGitRepo(Boolean(sessionDetail?.is_git_repo));

    (async () => {
      try {
        const list = await tauriApi.listGitCommits(session.cwd);
        if (cancelled) {
          return;
        }
        setCommits(list);
        if (list.length > 0) {
          setIsGitRepo(true);
          setSelectedCommitSha((prev) =>
            prev && list.some((c) => c.sha === prev) ? prev : list[0].sha,
          );
        } else {
          setSelectedCommitSha("");
          setIsGitRepo(Boolean(sessionDetail?.is_git_repo));
        }
      } catch {
        if (!cancelled) {
          setCommits([]);
          setSelectedCommitSha("");
          setIsGitRepo(Boolean(sessionDetail?.is_git_repo));
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [isHandoffHarness, session.cwd, sessionDetail?.is_git_repo]);

  // Esc closes modal without hiding overlay
  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) {
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        if (!isLaunching) {
          onClose();
        }
      }
    };
    window.addEventListener("keydown", handleKeyDown, true);
    return () => window.removeEventListener("keydown", handleKeyDown, true);
  }, [isLaunching, onClose]);

  const toggleTurn = (turn: Turn) => {
    if (!isHandoffHarness && (turn.is_before_compaction || turn.id === targetTurn.id)) {
      return;
    }
    setExcludedIds((prev) => {
      const next = new Set(prev);
      if (next.has(turn.id)) {
        next.delete(turn.id);
      } else {
        next.add(turn.id);
      }
      return next;
    });
  };

  const hasMiddlePruned = useMemo(() => {
    if (isHandoffHarness) {
      return false;
    }
    return candidateTurns.some(
      (turn) =>
        !turn.is_before_compaction &&
        turn.id !== targetTurn.id &&
        excludedIds.has(turn.id),
    );
  }, [isHandoffHarness, candidateTurns, targetTurn.id, excludedIds]);

  const handoffCharCount = useMemo(() => {
    if (!isHandoffHarness) {
      return 0;
    }
    return candidateTurns
      .filter((turn) => !excludedIds.has(turn.id))
      .reduce(
        (sum, turn) => sum + turn.user_text.length + turn.assistant_markdown.length,
        0,
      );
  }, [isHandoffHarness, candidateTurns, excludedIds]);

  const worktreeDisabled = isHandoffHarness || !isGitRepo;
  const worktreeTooltip = isHandoffHarness
    ? t("branchModal.worktreeDisabledAntigravity")
    : !isGitRepo
      ? t("branchModal.worktreeNotGitRepo")
      : undefined;

  const canLaunch =
    !isLaunching &&
    !(
      !worktreeDisabled &&
      isolateWorktree &&
      worktreeBaseMode === "commit" &&
      !selectedCommitSha
    );

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (!canLaunch) {
      return;
    }

    setErrorMsg(null);
    setIsLaunching(true);

    const activeTemplate =
      feedbackTemplate && feedbackTemplate.trim().length > 0
        ? feedbackTemplate
        : lang === "zh"
          ? DEFAULT_FEEDBACK_TEMPLATE_ZH
          : DEFAULT_FEEDBACK_TEMPLATE_EN;

    const formattedDrafts =
      includeDrafts && draftAnnotations.length > 0
        ? formatFeedbackPrompt(
            draftAnnotations,
            turnIndexById,
            "",
            activeTemplate,
            lang,
          )
        : "";
    const combinedPrompt = [formattedDrafts, openingPrompt.trim()]
      .filter((part) => part.length > 0)
      .join("\n\n");

    const excludedTurnIds = isHandoffHarness
      ? []
      : candidateTurns
          .filter(
            (turn) =>
              !turn.is_before_compaction &&
              turn.id !== targetTurn.id &&
              excludedIds.has(turn.id),
          )
          .map((turn) => turn.id);

    const selectedTurnIds = isHandoffHarness
      ? candidateTurns
          .filter((turn) => !excludedIds.has(turn.id))
          .map((turn) => turn.id)
      : [];

    const worktreeBase: WorktreeBase | null =
      !worktreeDisabled && isolateWorktree
        ? worktreeBaseMode === "commit" && selectedCommitSha
          ? { kind: "commit", commit: selectedCommitSha }
          : { kind: "current_working_tree" }
        : null;

    const req: BranchRequest = {
      harness: session.harness,
      source_session_id: session.id,
      source_file_path: session.file_path,
      source_cwd: session.cwd,
      target_turn_id: targetTurn.id,
      target_turn_index: targetTurn.index,
      target_anchor_id: targetTurn.native_anchor_id,
      label: label.trim() || t("branchModal.defaultLabel", { index: targetTurn.index }),
      notes: notes.trim(),
      excluded_turn_ids: excludedTurnIds,
      selected_turn_ids: selectedTurnIds,
      isolate_worktree: !worktreeDisabled && isolateWorktree,
      worktree_base: worktreeBase,
      opening_prompt: combinedPrompt.length > 0 ? combinedPrompt : null,
      is_latest_turn: false,
      open_in_new_window: !isHandoffHarness
        ? (!worktreeDisabled && isolateWorktree) || openInNewWindow
        : false,
    };

    try {
      const result = await tauriApi.branchSession(req);
      await onLaunched(result);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setIsLaunching(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/35 p-4 backdrop-blur-[2px]"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !isLaunching) {
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("branchModal.title", { index: targetTurn.index })}
        className="nf-shell flex max-h-[86vh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border nf-border shadow-2xl"
      >
        {/* Header */}
        <div className="flex shrink-0 items-center justify-between border-b nf-border px-4 py-3">
          <h2 className="text-sm font-semibold text-neutral-900 dark:text-neutral-100">
            {t("branchModal.title", { index: targetTurn.index })}
          </h2>
          <button
            type="button"
            onClick={onClose}
            disabled={isLaunching}
            aria-label={t("common.close")}
            className="rounded-md px-2 py-1 text-xs text-neutral-500 transition-colors hover:bg-black/[0.06] hover:text-neutral-900 dark:text-neutral-400 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
          >
            ✕
          </button>
        </div>

        {/* Form body */}
        <form onSubmit={(e) => void handleSubmit(e)} className="flex min-h-0 flex-1 flex-col">
          <div className="nf-scroll min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-3.5 text-xs">
            {/* Label & Notes */}
            <div className="space-y-2.5">
              <div>
                <label
                  htmlFor="nf-branch-label"
                  className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                >
                  {t("branchModal.label")}
                </label>
                <input
                  id="nf-branch-label"
                  type="text"
                  autoFocus
                  value={label}
                  onChange={(e) => setLabel(e.target.value)}
                  placeholder={t("branchModal.labelPlaceholder", {
                    index: targetTurn.index,
                  })}
                  className="w-full rounded-lg border nf-border bg-white/80 px-3 py-1.5 text-xs outline-none placeholder:text-neutral-400 focus:border-blue-500/60 dark:bg-neutral-800/80"
                />
              </div>

              <div>
                <label
                  htmlFor="nf-branch-notes"
                  className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                >
                  {t("branchModal.notes")}
                </label>
                <textarea
                  id="nf-branch-notes"
                  rows={2}
                  value={notes}
                  onChange={(e) => setNotes(e.target.value)}
                  placeholder={t("branchModal.notesPlaceholder")}
                  className="w-full resize-none rounded-lg border nf-border bg-white/80 px-3 py-1.5 text-xs outline-none placeholder:text-neutral-400 focus:border-blue-500/60 dark:bg-neutral-800/80"
                />
              </div>
            </div>

            {/* Context Handoff info notice for Cursor & Antigravity */}
            {isHandoffHarness && (
              <div className="rounded-lg border border-blue-400/40 bg-blue-500/[0.08] px-3 py-2 text-[11.5px] leading-relaxed text-blue-900 dark:text-blue-200">
                {t("branchModal.handoffNotice", {
                  app: isCursor ? "Cursor" : "Antigravity",
                })}
              </div>
            )}

            {/* Context pruning (Claude/Codex) or Antigravity/Cursor handoff selector */}
            <section className="overflow-hidden rounded-xl border nf-border bg-white/50 dark:bg-neutral-900/40">
                <button
                  type="button"
                  aria-expanded={pruningOpen}
                  onClick={() => setPruningOpen((prev) => !prev)}
                  className="flex w-full items-center justify-between px-3 py-2 text-left text-[11.5px] font-semibold text-neutral-700 transition-colors hover:bg-black/[0.03] dark:text-neutral-200 dark:hover:bg-white/[0.04]"
                >
                  <span>
                    {isCursor
                      ? t("branchModal.handoffTurnsTitleCursor")
                      : isAntigravity
                        ? t("branchModal.handoffTurnsTitle")
                        : t("branchModal.pruningTitle", { index: targetTurn.index })}
                  </span>
                  <span className="text-[10px] text-neutral-400">
                    {pruningOpen ? "▾" : "▸"}
                  </span>
                </button>

                {pruningOpen && (
                  <div className="space-y-1.5 border-t nf-border px-3 py-2.5">
                    <div className="nf-scroll max-h-40 space-y-1 overflow-y-auto pr-1">
                      {candidateTurns.map((turn) => {
                        const isLockedPreCompaction =
                          !isHandoffHarness && turn.is_before_compaction === true;
                        const isTarget = turn.id === targetTurn.id;
                        const disabled =
                          !isHandoffHarness && (isLockedPreCompaction || isTarget);
                        const checked = disabled || !excludedIds.has(turn.id);
                        const preview =
                          turn.user_text.trim().length > 72
                            ? `${turn.user_text.trim().slice(0, 72)}…`
                            : turn.user_text.trim() || `Turn #${turn.index}`;
                        const tooltip = isLockedPreCompaction
                          ? t("branchModal.compactionLocked")
                          : undefined;

                        return (
                          <label
                            key={turn.id}
                            title={tooltip}
                            className={`flex items-start gap-2 rounded-md px-2 py-1.5 transition-colors ${
                              disabled
                                ? "cursor-not-allowed opacity-70"
                                : "cursor-pointer hover:bg-black/[0.04] dark:hover:bg-white/[0.05]"
                            }`}
                          >
                            <input
                              type="checkbox"
                              checked={checked}
                              disabled={disabled}
                              title={tooltip}
                              onChange={() => toggleTurn(turn)}
                              className="mt-0.5 rounded border-neutral-300 text-blue-600 disabled:cursor-not-allowed"
                            />
                            <span className="min-w-0 flex-1 leading-snug">
                              <span className="font-mono text-[11px] font-semibold text-neutral-500 dark:text-neutral-400">
                                #{turn.index}
                              </span>{" "}
                              <span className="text-neutral-800 dark:text-neutral-100">
                                {preview}
                              </span>
                            </span>
                            {isLockedPreCompaction && (
                              <span className="shrink-0 rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-medium text-amber-800 dark:text-amber-300">
                                {t("branchModal.lockedBadge")}
                              </span>
                            )}
                            {!isHandoffHarness && isTarget && !isLockedPreCompaction && (
                              <span className="shrink-0 rounded bg-blue-500/15 px-1.5 py-0.5 text-[10px] font-medium text-blue-700 dark:text-blue-300">
                                {t("branchModal.targetTurnBadge")}
                              </span>
                            )}
                          </label>
                        );
                      })}
                    </div>

                    {hasMiddlePruned && (
                      <div
                        role="alert"
                        className="mt-2 rounded-lg border border-amber-400/50 bg-amber-500/10 px-2.5 py-2 text-[11px] leading-relaxed text-amber-900 dark:text-amber-200"
                      >
                        {t("branchModal.cacheWarning")}
                      </div>
                    )}

                    {isHandoffHarness && handoffCharCount > HANDOFF_CHAR_BUDGET && (
                      <div
                        role="alert"
                        className="mt-2 rounded-lg border border-amber-400/50 bg-amber-500/10 px-2.5 py-2 text-[11px] leading-relaxed text-amber-900 dark:text-amber-200"
                      >
                        {t("branchModal.handoffBudgetWarning", {
                          chars: handoffCharCount,
                        })}
                      </div>
                    )}
                  </div>
                )}
              </section>

            {/* Tier 1 Code Isolation (default OFF) */}
            <section className="rounded-xl border nf-border bg-white/50 p-3 dark:bg-neutral-900/40">
              <label
                title={worktreeTooltip}
                className={`flex items-start gap-2 select-none ${
                  worktreeDisabled ? "cursor-not-allowed opacity-70" : "cursor-pointer"
                }`}
              >
                <input
                  type="checkbox"
                  checked={!worktreeDisabled && isolateWorktree}
                  disabled={worktreeDisabled}
                  title={worktreeTooltip}
                  onChange={(e) => setIsolateWorktree(e.target.checked)}
                  className="mt-0.5 rounded border-neutral-300 text-blue-600 disabled:cursor-not-allowed"
                />
                <span className="flex flex-col">
                  <span className="font-medium text-neutral-800 dark:text-neutral-100">
                    {t("branchModal.worktreeToggle")}
                  </span>
                  {worktreeTooltip && (
                    <span className="mt-0.5 text-[11px] text-neutral-500 dark:text-neutral-400">
                      {worktreeTooltip}
                    </span>
                  )}
                </span>
              </label>

              {!worktreeDisabled && isolateWorktree && (
                <div className="mt-2.5 space-y-2 border-t nf-border pl-5 pt-2.5">
                  <label className="flex cursor-pointer items-center gap-2">
                    <input
                      type="radio"
                      name="nf-worktree-base"
                      value="current"
                      checked={worktreeBaseMode === "current"}
                      onChange={() => setWorktreeBaseMode("current")}
                      className="text-blue-600"
                    />
                    <span className="text-neutral-700 dark:text-neutral-200">
                      {t("branchModal.worktreeBaseCurrent")}
                    </span>
                  </label>

                  <div className="space-y-1.5">
                    <label className="flex cursor-pointer items-center gap-2">
                      <input
                        type="radio"
                        name="nf-worktree-base"
                        value="commit"
                        checked={worktreeBaseMode === "commit"}
                        disabled={commits.length === 0}
                        onChange={() => setWorktreeBaseMode("commit")}
                        className="text-blue-600 disabled:cursor-not-allowed"
                      />
                      <span
                        className={
                          commits.length === 0
                            ? "text-neutral-400"
                            : "text-neutral-700 dark:text-neutral-200"
                        }
                      >
                        {t("branchModal.worktreeBaseCommit")}
                      </span>
                    </label>

                    {worktreeBaseMode === "commit" && (
                      <select
                        aria-label={t("branchModal.worktreeBaseCommit")}
                        value={selectedCommitSha}
                        onChange={(e) => setSelectedCommitSha(e.target.value)}
                        className="w-full rounded-lg border nf-border bg-white px-2.5 py-1.5 text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800"
                      >
                        {commits.length === 0 ? (
                          <option value="">{t("branchModal.noCommits")}</option>
                        ) : (
                          commits.map((commit) => (
                            <option key={commit.sha} value={commit.sha}>
                              {commit.short_sha} · {commit.subject}
                            </option>
                          ))
                        )}
                      </select>
                    )}
                  </div>
                </div>
              )}
            </section>

            {/* Claude Code & Codex launch mode: default pastes `/resume <id>` in current dialog; optional new window */}
            {!isHandoffHarness && (
              <section className="rounded-xl border nf-border bg-white/50 p-3 dark:bg-neutral-900/40">
                <label
                  className={`flex items-start gap-2 select-none ${
                    !worktreeDisabled && isolateWorktree
                      ? "cursor-not-allowed opacity-75"
                      : "cursor-pointer"
                  }`}
                >
                  <input
                    type="checkbox"
                    checked={(!worktreeDisabled && isolateWorktree) || openInNewWindow}
                    disabled={!worktreeDisabled && isolateWorktree}
                    onChange={(e) => setOpenInNewWindow(e.target.checked)}
                    className="mt-0.5 rounded border-neutral-300 text-blue-600 disabled:cursor-not-allowed"
                  />
                  <span className="flex flex-col">
                    <span className="font-medium text-neutral-800 dark:text-neutral-100">
                      {t("branchModal.openInNewWindowToggle", {
                        terminal: terminalName,
                      })}
                    </span>
                    <span className="mt-0.5 text-[11px] text-neutral-500 dark:text-neutral-400">
                      {!worktreeDisabled && isolateWorktree
                        ? t("branchModal.openInNewWindowRequiredByWorktree")
                        : isMatchingDesktop
                          ? t("branchModal.openInNewWindowDesktopHint", {
                              app: summonedApp?.name || (isCodex ? "Codex" : "Claude"),
                              terminal: terminalName,
                            })
                          : t("branchModal.openInNewWindowHint", {
                              harness: isCodex ? "Codex" : "Claude Code",
                            })}
                    </span>
                  </span>
                </label>
              </section>
            )}

            {/* Opening prompt + optional draft comment attachment */}
            <section className="space-y-2">
              {draftAnnotations.length > 0 && (
                <label className="flex cursor-pointer items-center gap-2 select-none">
                  <input
                    type="checkbox"
                    checked={includeDrafts}
                    onChange={(e) => setIncludeDrafts(e.target.checked)}
                    className="rounded border-neutral-300 text-blue-600"
                  />
                  <span className="font-medium text-neutral-700 dark:text-neutral-200">
                    {t("branchModal.attachDrafts", {
                      count: draftAnnotations.length,
                    })}
                  </span>
                </label>
              )}

              <div>
                <label
                  htmlFor="nf-branch-opening-prompt"
                  className="mb-1 block font-medium text-neutral-700 dark:text-neutral-300"
                >
                  {t("branchModal.openingPrompt")}
                </label>
                <textarea
                  id="nf-branch-opening-prompt"
                  rows={3}
                  value={openingPrompt}
                  onChange={(e) => setOpeningPrompt(e.target.value)}
                  placeholder={t("branchModal.openingPromptPlaceholder")}
                  className="w-full resize-none rounded-lg border nf-border bg-white/80 px-3 py-1.5 text-xs outline-none placeholder:text-neutral-400 focus:border-blue-500/60 dark:bg-neutral-800/80"
                />
              </div>
            </section>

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
              disabled={isLaunching}
              className="rounded-lg border nf-border px-3 py-1.5 text-xs font-medium text-neutral-700 transition-colors hover:bg-black/[0.04] disabled:opacity-50 dark:text-neutral-300 dark:hover:bg-white/[0.06]"
            >
              {t("branchModal.cancel")}
            </button>
            <button
              type="submit"
              disabled={!canLaunch}
              className="rounded-lg bg-blue-600 px-3.5 py-1.5 text-xs font-semibold text-white shadow-sm transition-colors hover:bg-blue-700 disabled:cursor-not-allowed disabled:opacity-45"
            >
              {isLaunching ? t("branchModal.launching") : t("branchModal.launch")}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
