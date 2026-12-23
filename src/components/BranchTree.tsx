import { memo, useMemo, useState } from "react";
import { useI18n } from "../i18n";
import { harnessDotClass } from "../lib/formatters";
import type { BranchEdge, HarnessKind, SessionSummary } from "../types/domain";

export interface DeleteBranchOptions {
  deleteLocalFile: boolean;
  filePath?: string;
  harness?: HarnessKind;
}

export interface BranchTreeProps {
  sessions: SessionSummary[];
  branchEdges: BranchEdge[];
  selectedSession: SessionSummary | null;
  onSelectSession: (session: SessionSummary) => void;
  onReturnToBranch: (session: SessionSummary) => void;
  onCopySessionId?: (sessionId: string) => void;
  lockedSessionId?: string | null;
  onToggleLockSession?: (sessionId: string, label: string) => void;
  onDeleteBranch?: (
    childSessionId: string,
    label: string,
    options?: DeleteBranchOptions,
  ) => void;
  returningSessionId?: string | null;
  deletingBranchId?: string | null;
}

interface TreeNode {
  id: string;
  session: SessionSummary | null;
  edge: BranchEdge | null;
  children: TreeNode[];
}

export const BranchTree = memo(function BranchTree({
  sessions,
  branchEdges,
  selectedSession,
  onSelectSession,
  onReturnToBranch,
  onCopySessionId,
  lockedSessionId = null,
  onToggleLockSession,
  onDeleteBranch,
  returningSessionId = null,
  deletingBranchId = null,
}: BranchTreeProps) {
  const { t } = useI18n();
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [deleteLocalFile, setDeleteLocalFile] = useState(false);

  const rootNode = useMemo<TreeNode | null>(() => {
    if (!selectedSession) {
      return null;
    }

    const sessionMap = new Map<string, SessionSummary>();
    for (const s of sessions) {
      sessionMap.set(s.id, s);
    }
    sessionMap.set(selectedSession.id, selectedSession);

    const edgeByChild = new Map<string, BranchEdge>();
    const childrenByParent = new Map<string, BranchEdge[]>();

    for (const edge of branchEdges) {
      edgeByChild.set(edge.child_session_id, edge);
      const list = childrenByParent.get(edge.parent_session_id) ?? [];
      list.push(edge);
      childrenByParent.set(edge.parent_session_id, list);
    }

    // Also include branch_parent_id links from summaries not explicitly listed in branchEdges.
    for (const s of sessionMap.values()) {
      if (s.branch_parent_id && !edgeByChild.has(s.id)) {
        const syntheticEdge: BranchEdge = {
          child_session_id: s.id,
          parent_session_id: s.branch_parent_id,
          parent_turn_id: "",
          parent_turn_index: 0,
          harness: s.harness,
          branch_kind:
            s.harness === "antigravity" || s.harness === "cursor"
              ? "context_handoff"
              : "native_fork",
          label: s.branch_label ?? s.title,
          notes: "",
          worktree_path: s.worktree_path,
          git_base_ref: null,
          created_at: s.updated_at,
        };
        edgeByChild.set(s.id, syntheticEdge);
        const list = childrenByParent.get(s.branch_parent_id) ?? [];
        list.push(syntheticEdge);
        childrenByParent.set(s.branch_parent_id, list);
      }
    }

    // Walk up to root of active session's branch family (cycle-safe).
    let rootId = selectedSession.id;
    const upwardVisited = new Set<string>([rootId]);
    while (true) {
      const parentEdge = edgeByChild.get(rootId);
      const nextParent =
        parentEdge?.parent_session_id ?? sessionMap.get(rootId)?.branch_parent_id ?? null;
      if (!nextParent || upwardVisited.has(nextParent)) {
        break;
      }
      upwardVisited.add(nextParent);
      rootId = nextParent;
    }

    const buildTree = (id: string, visited: Set<string>): TreeNode => {
      visited.add(id);
      const childEdges = (childrenByParent.get(id) ?? []).filter(
        (edge) => !visited.has(edge.child_session_id),
      );
      childEdges.sort((a, b) => a.created_at.localeCompare(b.created_at));
      return {
        id,
        session: sessionMap.get(id) ?? null,
        edge: edgeByChild.get(id) ?? null,
        children: childEdges.map((edge) => buildTree(edge.child_session_id, new Set(visited))),
      };
    };

    return buildTree(rootId, new Set<string>());
  }, [sessions, branchEdges, selectedSession]);

  const renderNode = (
    node: TreeNode,
    depth: number,
    isLast: boolean,
    isRoot: boolean,
  ) => {
    const isCurrent = selectedSession?.id === node.id;
    const isLocked = Boolean(lockedSessionId && lockedSessionId === node.id);
    const label =
      node.edge?.label ||
      node.session?.branch_label ||
      (isRoot ? t("branchTree.rootLabel") : node.session?.title || node.id);
    const hasWorktree = Boolean(node.session?.worktree_path || node.edge?.worktree_path);
    const harness = node.session?.harness ?? node.edge?.harness ?? "claude";
    const connector = isRoot ? "" : isLast ? "└─" : "├─";
    const canDelete = !isRoot && Boolean(onDeleteBranch);
    const isConfirmingDelete = confirmDeleteId === node.id;
    const isDeleting = deletingBranchId === node.id;

    return (
      <div key={node.id}>
        <div
          style={{ paddingLeft: `${Math.max(0, depth - 1) * 12}px` }}
          className="group/branch flex items-start gap-0.5"
        >
          {connector && (
            <span className="mt-1.5 w-5 shrink-0 select-none font-mono text-[10px] text-neutral-400">
              {connector}
            </span>
          )}
          <button
            type="button"
            disabled={!node.session}
            onClick={() => node.session && onSelectSession(node.session)}
            title={node.session?.title ?? label}
            className={`group flex min-w-0 flex-1 flex-col rounded-md px-2 py-1.5 text-left text-xs transition-colors ${
              isCurrent
                ? "bg-blue-500/12 text-neutral-900 dark:bg-blue-400/15 dark:text-neutral-50"
                : node.session
                  ? "text-neutral-700 hover:bg-black/[0.045] dark:text-neutral-300 dark:hover:bg-white/[0.055]"
                  : "cursor-default text-neutral-400"
            }`}
          >
            <div className="flex w-full items-center gap-1.5">
              <span
                className={`h-2 w-2 shrink-0 rounded-full ${
                  isCurrent ? harnessDotClass(harness) : "border border-neutral-400/80"
                }`}
              />
              <span className={`truncate ${isCurrent ? "font-semibold" : "font-medium"}`}>
                {label}
              </span>
              {isCurrent && (
                <span className="shrink-0 rounded bg-blue-500/15 px-1 py-0.5 text-[9.5px] font-medium text-blue-700 dark:text-blue-300">
                  {t("branchTree.currentBadge")}
                </span>
              )}
              {isLocked && (
                <span className="shrink-0 rounded bg-amber-500/20 px-1 py-0.5 text-[9.5px] font-medium text-amber-800 dark:text-amber-300">
                  {t("branchTree.lockedBadge")}
                </span>
              )}
              {hasWorktree && (
                <span className="shrink-0 rounded bg-emerald-500/15 px-1 py-0.5 text-[9.5px] font-semibold text-emerald-700 dark:text-emerald-300">
                  {t("branchTree.worktreeBadge")}
                </span>
              )}
            </div>
            {node.edge?.notes && (
              <span className="mt-0.5 truncate pl-3.5 text-[10.5px] text-neutral-500 dark:text-neutral-400">
                {node.edge.notes}
              </span>
            )}
          </button>
          {onToggleLockSession && (
            <button
              type="button"
              data-testid={`lock-branch-${node.id}`}
              aria-pressed={isLocked}
              aria-label={
                isLocked
                  ? t("branchTree.unlockBranch")
                  : t("branchTree.lockBranch")
              }
              title={
                isLocked
                  ? t("branchTree.unlockBranch")
                  : t("branchTree.lockBranch")
              }
              onClick={(e) => {
                e.stopPropagation();
                onToggleLockSession(node.id, node.session?.title || label);
              }}
              className={`mt-1 shrink-0 rounded px-1 py-0.5 text-[9.5px] leading-none transition-opacity ${
                isLocked
                  ? "bg-amber-500/15 text-amber-700 opacity-100 dark:text-amber-300"
                  : "text-neutral-400 opacity-0 hover:bg-black/[0.06] hover:text-neutral-700 focus:opacity-100 group-hover/branch:opacity-100 dark:hover:bg-white/[0.08] dark:hover:text-neutral-200"
              }`}
            >
              {isLocked ? "🔒" : "🔓"}
            </button>
          )}
          {onCopySessionId && (
            <button
              type="button"
              data-testid={`copy-branch-id-${node.id}`}
              aria-label={t("branchTree.copySessionId")}
              title={`${t("branchTree.copySessionId")}: ${node.id}`}
              onClick={(e) => {
                e.stopPropagation();
                onCopySessionId(node.id);
              }}
              className="mt-1 shrink-0 rounded px-1 py-0.5 font-mono text-[9.5px] leading-none text-neutral-400 opacity-0 transition-opacity hover:bg-black/[0.06] hover:text-neutral-700 focus:opacity-100 group-hover/branch:opacity-100 dark:hover:bg-white/[0.08] dark:hover:text-neutral-200"
            >
              ID
            </button>
          )}
          {canDelete && (
            <button
              type="button"
              disabled={isDeleting}
              data-testid={`delete-branch-${node.id}`}
              aria-label={t("branchTree.deleteBranch")}
              title={t("branchTree.deleteBranch")}
              onClick={(e) => {
                e.stopPropagation();
                setDeleteLocalFile(false);
                setConfirmDeleteId((prev) => (prev === node.id ? null : node.id));
              }}
              className="mt-1 shrink-0 rounded px-1 py-0.5 text-[11px] leading-none text-neutral-400 opacity-0 transition-opacity hover:bg-red-500/12 hover:text-red-600 focus:opacity-100 group-hover/branch:opacity-100 disabled:opacity-40 dark:hover:text-red-400"
            >
              ×
            </button>
          )}
        </div>
        {isConfirmingDelete && canDelete && (
          <div
            style={{ paddingLeft: `${Math.max(0, depth) * 12 + 8}px` }}
            className="mt-1 mb-1 flex flex-col gap-1.5 rounded-md border border-red-400/40 bg-red-500/[0.07] px-2 py-1.5 text-[10.5px]"
          >
            <span className="font-medium text-red-700 dark:text-red-300">
              {t("branchTree.confirmDelete")}
            </span>
            {harness === "codex" || harness === "claude" ? (
              <label className="flex cursor-pointer items-start gap-1.5 text-[10px] leading-snug text-neutral-700 dark:text-neutral-300">
                <input
                  type="checkbox"
                  checked={deleteLocalFile}
                  onChange={(e) => setDeleteLocalFile(e.target.checked)}
                  className="mt-0.5 h-3 w-3 shrink-0 rounded border-neutral-400 accent-red-600"
                />
                <span>
                  {t("branchTree.deleteLocalFile", {
                    harness: harness === "codex" ? "Codex" : "Claude Code",
                  })}
                </span>
              </label>
            ) : (
              <span className="text-[10px] leading-snug text-neutral-500 dark:text-neutral-400">
                {t("branchTree.cannotDeleteExternalSession", {
                  app: harness === "cursor" ? "Cursor" : "Antigravity",
                })}
              </span>
            )}
            <div className="flex items-center justify-end gap-1">
              <button
                type="button"
                disabled={isDeleting}
                onClick={() => {
                  const shouldDeleteFile =
                    deleteLocalFile && (harness === "codex" || harness === "claude");
                  setConfirmDeleteId(null);
                  setDeleteLocalFile(false);
                  onDeleteBranch?.(node.id, label, {
                    deleteLocalFile: shouldDeleteFile,
                    filePath: node.session?.file_path,
                    harness,
                  });
                }}
                className="rounded bg-red-600 px-1.5 py-0.5 text-[10px] font-semibold text-white hover:bg-red-700 disabled:opacity-50"
              >
                {t("branchTree.confirmDeleteAction")}
              </button>
              <button
                type="button"
                disabled={isDeleting}
                onClick={() => {
                  setConfirmDeleteId(null);
                  setDeleteLocalFile(false);
                }}
                className="rounded px-1.5 py-0.5 text-[10px] font-medium text-neutral-600 hover:bg-black/[0.06] dark:text-neutral-300 dark:hover:bg-white/[0.08]"
              >
                {t("common.cancel")}
              </button>
            </div>
          </div>
        )}
        {node.children.length > 0 && (
          <div className="mt-0.5 space-y-0.5">
            {node.children.map((child, idx) =>
              renderNode(child, depth + 1, idx === node.children.length - 1, false),
            )}
          </div>
        )}
      </div>
    );
  };

  return (
    <section className="flex flex-col border-b nf-border px-2.5 py-2.5">
      <div className="mb-1.5 flex items-center justify-between px-1">
        <h2 className="text-[11px] font-semibold uppercase tracking-wide text-neutral-500 dark:text-neutral-400">
          {t("branchTree.title")}
        </h2>
      </div>

      {!rootNode ? (
        <p className="px-1 py-2 text-xs text-neutral-500">{t("branchTree.empty")}</p>
      ) : (
        <div className="nf-scroll max-h-48 space-y-0.5 overflow-y-auto pr-0.5">
          {renderNode(rootNode, 0, true, true)}
        </div>
      )}

      {selectedSession && (
        <button
          type="button"
          disabled={returningSessionId === selectedSession.id}
          onClick={() => onReturnToBranch(selectedSession)}
          className="mt-2.5 flex w-full items-center justify-center gap-1.5 rounded-md border nf-border bg-white/80 px-2.5 py-1.5 text-xs font-medium text-neutral-800 transition-colors hover:bg-white disabled:opacity-50 dark:bg-neutral-800/70 dark:text-neutral-100 dark:hover:bg-neutral-800"
        >
          <span aria-hidden="true">↗</span>
          <span>{t("branchTree.returnToBranch")}</span>
        </button>
      )}
    </section>
  );
});
