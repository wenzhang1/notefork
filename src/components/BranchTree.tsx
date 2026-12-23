import { memo, useMemo } from "react";
import { useI18n } from "../i18n";
import { harnessDotClass } from "../lib/formatters";
import type { BranchEdge, SessionSummary } from "../types/domain";

export interface BranchTreeProps {
  sessions: SessionSummary[];
  branchEdges: BranchEdge[];
  selectedSession: SessionSummary | null;
  onSelectSession: (session: SessionSummary) => void;
  onReturnToBranch: (session: SessionSummary) => void;
  returningSessionId?: string | null;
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
  returningSessionId = null,
}: BranchTreeProps) {
  const { t } = useI18n();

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
    const label =
      node.edge?.label ||
      node.session?.branch_label ||
      (isRoot ? t("branchTree.rootLabel") : node.session?.title || node.id);
    const hasWorktree = Boolean(node.session?.worktree_path || node.edge?.worktree_path);
    const harness = node.session?.harness ?? node.edge?.harness ?? "claude";
    const connector = isRoot ? "" : isLast ? "└─" : "├─";

    return (
      <div key={node.id}>
        <div
          style={{ paddingLeft: `${Math.max(0, depth - 1) * 12}px` }}
          className="flex items-start"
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
        </div>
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
