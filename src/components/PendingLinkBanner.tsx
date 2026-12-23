import { useMemo, useState } from "react";
import { useI18n } from "../i18n";
import { tauriApi } from "../lib/tauriApi";
import type { BranchEdge, PendingLink, SessionSummary } from "../types/domain";

export interface PendingLinkBannerProps {
  pendingLinks: PendingLink[];
  sessions: SessionSummary[];
  branchEdges: BranchEdge[];
  candidateSessionId?: string | null;
  onLinked?: (edge: BranchEdge, pending: PendingLink) => Promise<void> | void;
  onDismissed?: (pending: PendingLink) => Promise<void> | void;
  onError?: (error: string) => void;
}

interface CandidateOption {
  id: string;
  label: string;
}

export function PendingLinkBanner({
  pendingLinks,
  sessions,
  branchEdges,
  candidateSessionId = null,
  onLinked,
  onDismissed,
  onError,
}: PendingLinkBannerProps) {
  const { t } = useI18n();
  const [selectedByPendingId, setSelectedByPendingId] = useState<Record<string, string>>({});
  const [busyId, setBusyId] = useState<string | null>(null);

  const linkedChildIds = useMemo(
    () => new Set(branchEdges.map((edge) => edge.child_session_id)),
    [branchEdges],
  );

  const resolveAppInfo = (pending: PendingLink) => {
    const parentHarness = sessions.find(
      (s) => s.id === pending.parent_session_id,
    )?.harness;
    const isCursor = parentHarness === "cursor";
    return {
      parentHarness,
      appName: isCursor ? "Cursor" : "Antigravity",
      isCursor,
    };
  };

  const buildCandidates = (pending: PendingLink): CandidateOption[] => {
    const { parentHarness } = resolveAppInfo(pending);
    const pendingMs = pending.created_at ? Date.parse(pending.created_at) : Number.NaN;

    const isFreshCandidate = (s: SessionSummary): boolean => {
      if (candidateSessionId && s.id === candidateSessionId) {
        return true;
      }
      if (!pending.created_at || !s.updated_at) {
        return true;
      }
      const sessionMs = Date.parse(s.updated_at);
      if (!Number.isNaN(pendingMs) && !Number.isNaN(sessionMs)) {
        return sessionMs >= pendingMs;
      }
      return s.updated_at >= pending.created_at;
    };

    const unmatched = sessions
      .filter(
        (s) =>
          (parentHarness
            ? s.harness === parentHarness
            : s.harness === "antigravity" || s.harness === "cursor") &&
          !linkedChildIds.has(s.id) &&
          s.id !== pending.parent_session_id &&
          isFreshCandidate(s),
      )
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at));

    const options: CandidateOption[] = [];
    const seen = new Set<string>();

    const candidateSession = candidateSessionId
      ? sessions.find((s) => s.id === candidateSessionId)
      : undefined;
    const candidateMatchesHarness =
      !parentHarness || !candidateSession || candidateSession.harness === parentHarness;

    if (
      candidateSessionId &&
      candidateMatchesHarness &&
      !linkedChildIds.has(candidateSessionId) &&
      candidateSessionId !== pending.parent_session_id
    ) {
      const matched = unmatched.find((s) => s.id === candidateSessionId);
      options.push({
        id: candidateSessionId,
        label: matched?.title || candidateSession?.title || candidateSessionId,
      });
      seen.add(candidateSessionId);
    }

    for (const session of unmatched) {
      if (seen.has(session.id)) {
        continue;
      }
      options.push({
        id: session.id,
        label: session.title || session.id,
      });
      seen.add(session.id);
    }

    return options;
  };

  if (pendingLinks.length === 0) {
    return null;
  }

  const handleConfirm = async (pending: PendingLink, activeCandidateId: string) => {
    setBusyId(pending.id);
    try {
      const edge = await tauriApi.confirmPendingLink(pending.id, activeCandidateId);
      await onLinked?.(edge, pending);
    } catch (err) {
      onError?.(String(err));
    } finally {
      setBusyId(null);
    }
  };

  const handleDismiss = async (pending: PendingLink) => {
    setBusyId(pending.id);
    try {
      await tauriApi.dismissPendingLink(pending.id);
      await onDismissed?.(pending);
    } catch (err) {
      onError?.(String(err));
    } finally {
      setBusyId(null);
    }
  };

  const firstInfo = resolveAppInfo(pendingLinks[0]);
  const firstCandidates = buildCandidates(pendingLinks[0]);
  const regionLabel =
    firstCandidates.length > 0
      ? t("pendingLink.title", { app: firstInfo.appName })
      : t("pendingLink.waitingTitle", { app: firstInfo.appName });

  return (
    <section
      role="region"
      aria-label={regionLabel}
      className="shrink-0 space-y-1.5 border-b border-blue-400/35 bg-blue-500/[0.08] px-3.5 py-2 text-xs"
    >
      {pendingLinks.map((pending) => {
        const { appName, isCursor } = resolveAppInfo(pending);
        const candidates = buildCandidates(pending);
        const preferred = selectedByPendingId[pending.id];
        const activeCandidateId =
          preferred && candidates.some((c) => c.id === preferred)
            ? preferred
            : candidates[0]?.id ?? "";
        const isBusy = busyId === pending.id;
        const titleText =
          candidates.length > 0
            ? t("pendingLink.title", { app: appName })
            : t("pendingLink.waitingTitle", { app: appName });

        return (
          <div key={pending.id} className="flex flex-wrap items-center gap-2">
            <span
              className={`h-2 w-2 shrink-0 rounded-full ${
                isCursor ? "bg-violet-500" : "bg-blue-500"
              }`}
            />
            <span className="font-semibold text-blue-950 dark:text-blue-100">
              {titleText}
            </span>
            <span className="text-blue-900/90 dark:text-blue-200/90">
              {t("pendingLink.message", { app: appName, label: pending.label })}
            </span>

            {candidates.length === 0 ? (
              <span className="text-[11px] italic text-blue-800/75 dark:text-blue-200/70">
                {t("pendingLink.noCandidate", { app: appName })}
              </span>
            ) : candidates.length === 1 ? (
              <span className="rounded-md bg-blue-500/15 px-1.5 py-0.5 text-[11px] font-medium text-blue-900 dark:text-blue-100">
                {candidates[0].label}
              </span>
            ) : (
              <select
                aria-label={t("pendingLink.selectCandidate")}
                value={activeCandidateId}
                onChange={(e) =>
                  setSelectedByPendingId((prev) => ({
                    ...prev,
                    [pending.id]: e.target.value,
                  }))
                }
                className="rounded-md border border-blue-400/40 bg-white/80 px-2 py-0.5 text-[11px] text-neutral-800 outline-none dark:bg-neutral-900 dark:text-neutral-100"
              >
                {candidates.map((cand) => (
                  <option key={cand.id} value={cand.id}>
                    {cand.label}
                  </option>
                ))}
              </select>
            )}

            <div className="ml-auto flex items-center gap-1.5">
              <button
                type="button"
                disabled={!activeCandidateId || isBusy}
                onClick={() => void handleConfirm(pending, activeCandidateId)}
                className="rounded-md bg-blue-600 px-2.5 py-1 text-[11px] font-semibold text-white transition-colors hover:bg-blue-700 disabled:cursor-not-allowed disabled:opacity-45"
              >
                {t("pendingLink.confirm")}
              </button>
              <button
                type="button"
                disabled={isBusy}
                onClick={() => void handleDismiss(pending)}
                className="rounded-md px-2 py-1 text-[11px] font-medium text-blue-900/80 transition-colors hover:bg-blue-500/15 disabled:opacity-45 dark:text-blue-200"
              >
                {t("pendingLink.dismiss")}
              </button>
            </div>
          </div>
        );
      })}
    </section>
  );
}
