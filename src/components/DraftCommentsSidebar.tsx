import { memo, useEffect, useRef, useState } from "react";
import { useI18n } from "../i18n";
import {
  formatFileAnnotationLabel,
  parseFileTurnId,
  resolveDispatchTarget,
} from "../lib/formatters";
import type {
  Annotation,
  Bookmark,
  OverlayContext,
  SessionSummary,
} from "../types/domain";

export type SidebarScope = "turn" | "all" | "bookmarks";

export interface DraftCommentsSidebarProps {
  annotations: Annotation[];
  sentAnnotations?: Annotation[];
  bookmarks?: Bookmark[];
  sentCount: number;
  commentScope?: SidebarScope;
  onCommentScopeChange?: (scope: SidebarScope) => void;
  uncheckedDraftIds?: ReadonlySet<string>;
  onToggleDraftSelected?: (annotationId: string) => void;
  onToggleAllDraftsSelected?: (annotationIds: string[], selected: boolean) => void;
  activeTurnIndex?: number | null;
  activeFileName?: string | null;
  totalDraftCount?: number;
  totalSentCount?: number;
  turnIndexById: Record<string, number>;
  activeAnnotationId: string | null;
  activeBookmarkId?: string | null;
  clearNoteNonce?: number;
  autoEnter: boolean;
  onAutoEnterChange: (next: boolean) => void;
  overlayContext: OverlayContext | null;
  selectedSession: SessionSummary | null;
  defaultTerminal?: string;
  mismatchPending: boolean;
  accessibilityMissing: boolean;
  isSending: boolean;
  onLocate: (annotation: Annotation) => void;
  onLocateBookmark?: (bookmark: Bookmark) => void;
  onUpdateAnnotation: (annotation: Annotation, newBody: string) => void;
  onUpdateBookmark?: (bookmark: Bookmark, newNote: string) => void;
  onDeleteAnnotation: (annotationId: string) => void;
  onDeleteBookmark?: (bookmarkId: string) => void;
  onRequeueAnnotation?: (annotation: Annotation) => void;
  onSend: (extraNote: string) => void;
  onCopyOnly: (extraNote: string) => void;
  onPasteAnyway: (extraNote: string) => void;
  onCancelMismatch: () => void;
  onOpenAccessibilitySettings: () => void;
  onDismissAccessibility: () => void;
}

export const DraftCommentsSidebar = memo(function DraftCommentsSidebar({
  annotations,
  sentAnnotations = [],
  bookmarks = [],
  sentCount,
  commentScope = "all",
  onCommentScopeChange,
  uncheckedDraftIds,
  onToggleDraftSelected,
  onToggleAllDraftsSelected,
  activeTurnIndex = null,
  activeFileName = null,
  totalDraftCount,
  totalSentCount,
  turnIndexById,
  activeAnnotationId,
  activeBookmarkId = null,
  clearNoteNonce = 0,
  autoEnter,
  onAutoEnterChange,
  overlayContext,
  selectedSession,
  defaultTerminal,
  mismatchPending,
  accessibilityMissing,
  isSending,
  onLocate,
  onLocateBookmark,
  onUpdateAnnotation,
  onUpdateBookmark,
  onDeleteAnnotation,
  onDeleteBookmark,
  onRequeueAnnotation,
  onSend,
  onCopyOnly,
  onPasteAnyway,
  onCancelMismatch,
  onOpenAccessibilitySettings,
  onDismissAccessibility,
}: DraftCommentsSidebarProps) {
  const { lang, t } = useI18n();
  const [extraNote, setExtraNote] = useState("");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingBody, setEditingBody] = useState("");
  const [editingBookmarkId, setEditingBookmarkId] = useState<string | null>(null);
  const [editingBookmarkNote, setEditingBookmarkNote] = useState("");
  const [sentSectionOverride, setSentSectionOverride] = useState<boolean | null>(null);
  const cardRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const selectAllRef = useRef<HTMLInputElement | null>(null);

  // Clear local note whenever switching sessions or after a successful send.
  const selectedSessionId = selectedSession?.id ?? null;
  useEffect(() => {
    setExtraNote("");
  }, [selectedSessionId, clearNoteNonce]);

  useEffect(() => {
    setSentSectionOverride(null);
  }, [selectedSessionId]);

  const effectiveTotalDrafts = totalDraftCount ?? annotations.length;
  const effectiveTotalSent = totalSentCount ?? Math.max(sentCount, sentAnnotations.length);
  const effectiveAllCount = effectiveTotalDrafts + effectiveTotalSent;
  const otherTurnsDraftCount = Math.max(0, effectiveTotalDrafts - annotations.length);
  const isSentExpanded =
    sentSectionOverride ?? (annotations.length === 0 && sentAnnotations.length > 0);
  const isBookmarksView = commentScope === "bookmarks";
  const selectedDraftCount = annotations.reduce(
    (acc, ann) => acc + (uncheckedDraftIds?.has(ann.id) ? 0 : 1),
    0,
  );
  const allDraftsSelected =
    annotations.length > 0 && selectedDraftCount === annotations.length;
  const someDraftsSelected =
    selectedDraftCount > 0 && selectedDraftCount < annotations.length;

  useEffect(() => {
    if (selectAllRef.current) {
      selectAllRef.current.indeterminate = someDraftsSelected;
    }
  }, [someDraftsSelected]);

  useEffect(() => {
    if (!activeAnnotationId) {
      return;
    }
    if (sentAnnotations.some((ann) => ann.id === activeAnnotationId)) {
      setSentSectionOverride(true);
    }
    const card = cardRefs.current[activeAnnotationId];
    card?.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
  }, [activeAnnotationId, sentAnnotations]);

  useEffect(() => {
    if (!activeBookmarkId) {
      return;
    }
    const card = cardRefs.current[`bm-${activeBookmarkId}`];
    card?.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
  }, [activeBookmarkId, isBookmarksView]);

  const { targetAppName } = resolveDispatchTarget(
    selectedSession,
    overlayContext,
    defaultTerminal,
  );
  const canSend =
    !isBookmarksView &&
    Boolean(selectedSession) &&
    !isSending &&
    (selectedDraftCount > 0 || extraNote.trim().length > 0);

  const formatTargetTag = (turnId: string): string => {
    const fileRef = parseFileTurnId(turnId);
    if (fileRef) {
      return formatFileAnnotationLabel(fileRef, lang);
    }
    const turnNum = turnIndexById[turnId];
    return turnNum !== undefined ? t("draft.turnTag", { index: turnNum }) : turnId;
  };

  const commitEdit = (ann: Annotation) => {
    const trimmed = editingBody.trim();
    if (trimmed.length === 0) {
      return;
    }
    onUpdateAnnotation(ann, trimmed);
    setEditingId(null);
    setEditingBody("");
  };

  return (
    <aside
      aria-label={t("draft.title", { count: annotations.length })}
      className="nf-sidebar flex w-[300px] shrink-0 flex-col border-l nf-border"
      onKeyDown={(e) => {
        if (
          e.key === "Enter" &&
          (e.metaKey || e.ctrlKey) &&
          editingId === null &&
          canSend
        ) {
          e.preventDefault();
          onSend(extraNote);
        }
      }}
    >
      {/* Header */}
      <div className="flex h-10 shrink-0 items-center justify-between gap-1.5 border-b nf-border px-3">
        <h2 className="truncate text-[11.5px] font-semibold uppercase tracking-wide text-neutral-500 dark:text-neutral-400">
          {isBookmarksView
            ? t("draft.bookmarksTitle", { count: bookmarks.length })
            : t("draft.title", { count: annotations.length })}
        </h2>
        <div className="flex shrink-0 items-center gap-1">
          {bookmarks.length > 0 && (
            <button
              type="button"
              data-testid="bookmarks-header-badge"
              onClick={() => onCommentScopeChange?.("bookmarks")}
              aria-pressed={isBookmarksView}
              className={`rounded-full px-2 py-0.5 text-[10px] font-medium transition-colors ${
                isBookmarksView
                  ? "bg-blue-600 text-white shadow-sm"
                  : "bg-blue-500/12 text-blue-700 hover:bg-blue-500/20 dark:text-blue-300"
              }`}
            >
              {t("draft.bookmarksBadge", { count: bookmarks.length })}
            </button>
          )}
          {effectiveTotalSent > 0 && (
            <button
              type="button"
              onClick={() => {
                if (commentScope !== "all" && onCommentScopeChange) {
                  onCommentScopeChange("all");
                  setSentSectionOverride(true);
                } else {
                  setSentSectionOverride(!isSentExpanded);
                }
              }}
              aria-expanded={commentScope === "all" && isSentExpanded}
              className="rounded-full bg-emerald-500/12 px-2 py-0.5 text-[10px] font-medium text-emerald-700 transition-colors hover:bg-emerald-500/20 dark:text-emerald-300"
            >
              {t("draft.sentCount", { count: effectiveTotalSent })}
            </button>
          )}
        </div>
      </div>

      {/* Turn vs All Turns vs Bookmarks scope switcher */}
      {selectedSession && onCommentScopeChange && (
        <div className="shrink-0 border-b nf-border px-2.5 py-1.5">
          <div
            role="tablist"
            aria-label="Comment scope"
            className="grid grid-cols-3 gap-0.5 rounded-lg bg-black/[0.045] p-0.5 dark:bg-white/[0.06]"
          >
            <button
              type="button"
              role="tab"
              aria-selected={commentScope === "turn"}
              onClick={() => onCommentScopeChange("turn")}
              className={`truncate rounded-md px-1.5 py-1 text-center text-[10.5px] font-medium transition-colors ${
                commentScope === "turn"
                  ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700/90 dark:text-neutral-50"
                  : "text-neutral-600 hover:text-neutral-900 dark:text-neutral-400 dark:hover:text-neutral-100"
              }`}
            >
              {activeFileName
                ? activeFileName
                : activeTurnIndex !== null
                  ? t("draft.scopeTurn", { index: activeTurnIndex })
                  : t("draft.scopeTurnEmpty")}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={commentScope === "all"}
              onClick={() => onCommentScopeChange("all")}
              className={`flex items-center justify-center gap-1 truncate rounded-md px-1.5 py-1 text-center text-[10.5px] font-medium transition-colors ${
                commentScope === "all"
                  ? "bg-white text-neutral-900 shadow-sm dark:bg-neutral-700/90 dark:text-neutral-50"
                  : "text-neutral-600 hover:text-neutral-900 dark:text-neutral-400 dark:hover:text-neutral-100"
              }`}
            >
              <span className="truncate">{t("draft.scopeAll", { count: effectiveAllCount })}</span>
              {commentScope === "turn" && otherTurnsDraftCount > 0 && (
                <span
                  aria-hidden="true"
                  className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-500"
                />
              )}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={isBookmarksView}
              onClick={() => onCommentScopeChange("bookmarks")}
              className={`truncate rounded-md px-1.5 py-1 text-center text-[10.5px] font-medium transition-colors ${
                isBookmarksView
                  ? "bg-white text-blue-700 shadow-sm dark:bg-neutral-700/90 dark:text-blue-300"
                  : "text-neutral-600 hover:text-neutral-900 dark:text-neutral-400 dark:hover:text-neutral-100"
              }`}
            >
              {t("draft.scopeBookmarks", { count: bookmarks.length })}
            </button>
          </div>
          {commentScope === "turn" && otherTurnsDraftCount > 0 && (
            <button
              type="button"
              onClick={() => onCommentScopeChange("all")}
              className="mt-1.5 flex w-full items-center justify-between rounded-md bg-amber-500/10 px-2 py-1 text-[10.5px] font-medium text-amber-800 transition-colors hover:bg-amber-500/15 dark:text-amber-300"
            >
              <span>
                {t("draft.otherTurnsDraftsHint", { count: otherTurnsDraftCount })}
              </span>
              <span aria-hidden="true">→</span>
            </button>
          )}
        </div>
      )}

      {/* Accessibility missing banner (preserves drafts) */}
      {accessibilityMissing && (
        <div
          role="alert"
          className="m-2.5 mb-0 rounded-lg border border-amber-400/50 bg-amber-500/10 p-2.5 text-xs"
        >
          <div className="font-semibold text-amber-900 dark:text-amber-200">
            {t("accessibility.title")}
          </div>
          <p className="mt-1 text-[11px] leading-relaxed text-amber-800/90 dark:text-amber-200/85">
            {t("accessibility.message")}
          </p>
          <div className="mt-2 flex items-center gap-2">
            <button
              type="button"
              onClick={onOpenAccessibilitySettings}
              className="rounded-md bg-amber-600 px-2.5 py-1 text-[11px] font-semibold text-white transition-colors hover:bg-amber-700"
            >
              {t("accessibility.openSettings")}
            </button>
            <button
              type="button"
              onClick={onDismissAccessibility}
              className="rounded-md px-2 py-1 text-[11px] font-medium text-amber-800 hover:bg-amber-500/15 dark:text-amber-200"
            >
              {t("accessibility.dismiss")}
            </button>
          </div>
        </div>
      )}

      {/* Main scrollable list (Drafts/Sent OR Bookmarks) */}
      <div className="nf-scroll min-h-0 flex-1 space-y-2.5 overflow-y-auto p-2.5">
        {isBookmarksView ? (
          bookmarks.length === 0 ? (
            <div className="rounded-lg border border-dashed nf-border px-3 py-5 text-center text-xs leading-relaxed text-neutral-500">
              {t("draft.bookmarksEmpty")}
            </div>
          ) : (
            <div className="space-y-2">
              {bookmarks.map((bm) => {
                const isActive = activeBookmarkId === bm.id;
                const isEditingBm = editingBookmarkId === bm.id;
                return (
                  <div
                    key={bm.id}
                    ref={(el) => {
                      cardRefs.current[`bm-${bm.id}`] = el;
                    }}
                    onClick={() => !isEditingBm && onLocateBookmark?.(bm)}
                    className={`cursor-pointer rounded-xl border p-2.5 text-xs transition-all ${
                      isActive
                        ? "border-blue-400 bg-blue-500/[0.09] shadow-sm dark:border-blue-400/70"
                        : "nf-border bg-white/65 hover:border-blue-400/50 dark:bg-neutral-900/50 dark:hover:border-blue-500/40"
                    }`}
                  >
                    <div className="mb-1.5 flex items-center gap-1.5">
                      <span className="inline-flex h-4 min-w-[18px] items-center justify-center rounded-full bg-blue-500/20 px-1 text-[10px] font-semibold text-blue-700 dark:text-blue-300">
                        ★
                      </span>
                      <span className="truncate text-[11px] font-medium text-neutral-500 dark:text-neutral-400">
                        {formatTargetTag(bm.turn_id)}
                      </span>
                    </div>

                    <blockquote className="mb-1.5 line-clamp-2 border-l-2 border-blue-400/80 pl-2 text-[11px] italic text-neutral-600 dark:text-neutral-300">
                      “{bm.quote}”
                    </blockquote>

                    {isEditingBm ? (
                      <div
                        className="space-y-1.5"
                        onClick={(e) => e.stopPropagation()}
                      >
                        <input
                          type="text"
                          autoFocus
                          value={editingBookmarkNote}
                          onChange={(e) => setEditingBookmarkNote(e.target.value)}
                          placeholder={t("draft.bookmarkNotePlaceholder")}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") {
                              e.preventDefault();
                              onUpdateBookmark?.(bm, editingBookmarkNote.trim());
                              setEditingBookmarkId(null);
                            } else if (e.key === "Escape") {
                              e.preventDefault();
                              e.stopPropagation();
                              setEditingBookmarkId(null);
                            }
                          }}
                          className="w-full rounded-md border nf-border bg-white px-2 py-1 text-xs text-neutral-900 outline-none focus:border-blue-500/60 dark:bg-neutral-800 dark:text-neutral-100"
                        />
                        <div className="flex justify-end gap-1.5">
                          <button
                            type="button"
                            onClick={() => setEditingBookmarkId(null)}
                            className="rounded px-2 py-0.5 text-[11px] text-neutral-500 hover:bg-black/[0.05] dark:hover:bg-white/[0.08]"
                          >
                            {t("common.cancel")}
                          </button>
                          <button
                            type="button"
                            onClick={() => {
                              onUpdateBookmark?.(bm, editingBookmarkNote.trim());
                              setEditingBookmarkId(null);
                            }}
                            className="rounded bg-blue-600 px-2 py-0.5 text-[11px] font-medium text-white hover:bg-blue-700"
                          >
                            {t("common.save")}
                          </button>
                        </div>
                      </div>
                    ) : (
                      bm.note && (
                        <p className="whitespace-pre-wrap text-[12px] leading-relaxed text-neutral-700 dark:text-neutral-200">
                          {bm.note}
                        </p>
                      )
                    )}

                    {!isEditingBm && (
                      <div
                        className="mt-2 flex items-center gap-1 border-t nf-border pt-1.5"
                        onClick={(e) => e.stopPropagation()}
                      >
                        <button
                          type="button"
                          onClick={() => onLocateBookmark?.(bm)}
                          className="rounded px-1.5 py-0.5 text-[10.5px] font-medium text-neutral-500 hover:bg-black/[0.05] hover:text-neutral-800 dark:text-neutral-400 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
                        >
                          {t("draft.locate")}
                        </button>
                        {onUpdateBookmark && (
                          <button
                            type="button"
                            onClick={() => {
                              setEditingBookmarkId(bm.id);
                              setEditingBookmarkNote(bm.note);
                            }}
                            className="rounded px-1.5 py-0.5 text-[10.5px] font-medium text-neutral-500 hover:bg-black/[0.05] hover:text-neutral-800 dark:text-neutral-400 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
                          >
                            {t("draft.edit")}
                          </button>
                        )}
                        {onDeleteBookmark && (
                          <button
                            type="button"
                            onClick={() => onDeleteBookmark(bm.id)}
                            className="ml-auto rounded px-1.5 py-0.5 text-[10.5px] font-medium text-neutral-400 hover:bg-red-500/10 hover:text-red-600 dark:hover:text-red-400"
                          >
                            {t("draft.delete")}
                          </button>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )
        ) : (
          <>
            {annotations.length > 0 && onToggleAllDraftsSelected && (
              <div className="flex items-center justify-between px-1 text-[11px] text-neutral-500 dark:text-neutral-400">
                <label className="flex cursor-pointer items-center gap-1.5 select-none">
                  <input
                    ref={selectAllRef}
                    type="checkbox"
                    data-testid="draft-select-all"
                    checked={allDraftsSelected}
                    onChange={(e) =>
                      onToggleAllDraftsSelected(
                        annotations.map((ann) => ann.id),
                        e.target.checked,
                      )
                    }
                    className="h-3.5 w-3.5 rounded border-neutral-300 text-blue-600"
                  />
                  <span>{t("draft.selectAll")}</span>
                </label>
                <span>
                  {t("draft.selectedCount", {
                    selected: selectedDraftCount,
                    total: annotations.length,
                  })}
                </span>
              </div>
            )}

            {annotations.length === 0 ? (
              <div className="rounded-lg border border-dashed nf-border px-3 py-5 text-center text-xs leading-relaxed text-neutral-500">
                {commentScope === "turn" && activeFileName
                  ? t("draft.emptyThisFile", { file: activeFileName })
                  : commentScope === "turn" && activeTurnIndex !== null
                    ? t("draft.emptyThisTurn", { index: activeTurnIndex })
                    : t("draft.empty")}
              </div>
            ) : (
              annotations.map((ann, idx) => {
                const isActive = activeAnnotationId === ann.id;
                const isEditing = editingId === ann.id;
                const isSelected = !uncheckedDraftIds?.has(ann.id);
                const indexNum = idx + 1;

                return (
                  <div
                    key={ann.id}
                    ref={(el) => {
                      cardRefs.current[ann.id] = el;
                    }}
                    onClick={() => {
                      if (!isEditing) {
                        onLocate(ann);
                      }
                    }}
                    className={`cursor-pointer rounded-xl border p-2.5 text-xs transition-all ${
                      isActive
                        ? "nf-card-pulse border-amber-400 bg-amber-500/[0.08] shadow-sm dark:border-amber-400/70"
                        : "nf-border bg-white/80 hover:border-neutral-300 dark:bg-neutral-900/60 dark:hover:border-neutral-700"
                    } ${!isSelected ? "opacity-55" : ""}`}
                  >
                    <div className="mb-1.5 flex items-center gap-1.5">
                      {onToggleDraftSelected && (
                        <input
                          type="checkbox"
                          data-testid={`draft-checkbox-${ann.id}`}
                          aria-label={t("draft.selectDraft", { index: indexNum })}
                          checked={isSelected}
                          onClick={(e) => e.stopPropagation()}
                          onChange={() => onToggleDraftSelected(ann.id)}
                          className="h-3.5 w-3.5 shrink-0 cursor-pointer rounded border-neutral-300 text-blue-600"
                        />
                      )}
                      <span className="inline-flex h-4 min-w-[18px] items-center justify-center rounded-full bg-amber-500/20 px-1 text-[10px] font-semibold text-amber-800 dark:text-amber-300">
                        {indexNum}
                      </span>
                      <span className="truncate text-[11px] font-medium text-neutral-500 dark:text-neutral-400">
                        {formatTargetTag(ann.turn_id)}
                      </span>
                    </div>

                    <blockquote className="mb-1.5 line-clamp-2 border-l-2 border-amber-400/70 pl-2 text-[11px] italic text-neutral-500 dark:text-neutral-400">
                      “{ann.quote}”
                    </blockquote>

                    {isEditing ? (
                      <div
                        className="space-y-1.5"
                        onClick={(e) => e.stopPropagation()}
                        onKeyDown={(e) => {
                          if (e.nativeEvent.isComposing || e.keyCode === 229) {
                            return;
                          }
                          if (e.key === "Escape") {
                            e.preventDefault();
                            e.stopPropagation();
                            setEditingId(null);
                          } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                            e.preventDefault();
                            e.stopPropagation();
                            commitEdit(ann);
                          }
                        }}
                      >
                        <textarea
                          autoFocus
                          rows={3}
                          value={editingBody}
                          onChange={(e) => setEditingBody(e.target.value)}
                          className="w-full resize-none rounded-md border nf-border bg-white px-2 py-1.5 text-xs outline-none focus:border-blue-500/60 dark:bg-neutral-800"
                        />
                        <div className="flex justify-end gap-1.5">
                          <button
                            type="button"
                            onClick={() => setEditingId(null)}
                            className="rounded px-2 py-0.5 text-[11px] text-neutral-500 hover:bg-black/[0.05] dark:hover:bg-white/[0.08]"
                          >
                            {t("common.cancel")}
                          </button>
                          <button
                            type="button"
                            disabled={editingBody.trim().length === 0}
                            onClick={() => commitEdit(ann)}
                            className="rounded bg-amber-500 px-2 py-0.5 text-[11px] font-semibold text-white hover:bg-amber-600 disabled:opacity-45"
                          >
                            {t("common.save")}
                          </button>
                        </div>
                      </div>
                    ) : (
                      <p className="whitespace-pre-wrap text-[12px] leading-relaxed text-neutral-800 dark:text-neutral-100">
                        {ann.body}
                      </p>
                    )}

                    {!isEditing && (
                      <div
                        className="mt-2 flex items-center gap-1 border-t nf-border pt-1.5"
                        onClick={(e) => e.stopPropagation()}
                      >
                        <button
                          type="button"
                          onClick={() => onLocate(ann)}
                          className="rounded px-1.5 py-0.5 text-[10.5px] font-medium text-neutral-500 hover:bg-black/[0.05] hover:text-neutral-800 dark:text-neutral-400 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
                        >
                          {t("draft.locate")}
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            setEditingId(ann.id);
                            setEditingBody(ann.body);
                          }}
                          className="rounded px-1.5 py-0.5 text-[10.5px] font-medium text-neutral-500 hover:bg-black/[0.05] hover:text-neutral-800 dark:text-neutral-400 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
                        >
                          {t("draft.edit")}
                        </button>
                        <button
                          type="button"
                          onClick={() => onDeleteAnnotation(ann.id)}
                          className="ml-auto rounded px-1.5 py-0.5 text-[10.5px] font-medium text-neutral-400 hover:bg-red-500/10 hover:text-red-600 dark:hover:text-red-400"
                        >
                          {t("draft.delete")}
                        </button>
                      </div>
                    )}
                  </div>
                );
              })
            )}

            {/* Sent comments history (persisted across sends) */}
            {sentAnnotations.length > 0 && (
              <div className="pt-1">
                <button
                  type="button"
                  onClick={() => setSentSectionOverride(!isSentExpanded)}
                  aria-expanded={isSentExpanded}
                  className="mb-2 flex w-full items-center justify-between rounded-md px-1.5 py-1 text-left text-[11px] font-semibold uppercase tracking-wide text-emerald-700/90 transition-colors hover:bg-emerald-500/10 dark:text-emerald-300/90"
                >
                  <span>{t("draft.sentTitle", { count: sentAnnotations.length })}</span>
                  <span aria-hidden="true" className="text-[10px]">
                    {isSentExpanded ? "▾" : "▸"}
                  </span>
                </button>
                {isSentExpanded && (
                  <div className="space-y-2">
                    {sentAnnotations.map((ann) => {
                      const isActive = activeAnnotationId === ann.id;

                      return (
                        <div
                          key={ann.id}
                          ref={(el) => {
                            cardRefs.current[ann.id] = el;
                          }}
                          onClick={() => onLocate(ann)}
                          className={`cursor-pointer rounded-xl border p-2.5 text-xs transition-all ${
                            isActive
                              ? "border-emerald-400 bg-emerald-500/[0.08] shadow-sm dark:border-emerald-400/70"
                              : "nf-border bg-white/55 opacity-90 hover:border-emerald-400/50 hover:opacity-100 dark:bg-neutral-900/40 dark:hover:border-emerald-500/40"
                          }`}
                        >
                          <div className="mb-1.5 flex items-center gap-1.5">
                            <span className="inline-flex h-4 min-w-[18px] items-center justify-center rounded-full bg-emerald-500/20 px-1 text-[10px] font-semibold text-emerald-800 dark:text-emerald-300">
                              ✓
                            </span>
                            <span className="truncate text-[11px] font-medium text-neutral-500 dark:text-neutral-400">
                              {formatTargetTag(ann.turn_id)}
                            </span>
                            <span className="ml-auto rounded-full bg-emerald-500/12 px-1.5 py-0.5 text-[9.5px] font-medium text-emerald-700 dark:text-emerald-300">
                              {t("draft.sentBadge")}
                            </span>
                          </div>

                          <blockquote className="mb-1.5 line-clamp-2 border-l-2 border-emerald-400/70 pl-2 text-[11px] italic text-neutral-500 dark:text-neutral-400">
                            “{ann.quote}”
                          </blockquote>

                          <p className="whitespace-pre-wrap text-[12px] leading-relaxed text-neutral-700 dark:text-neutral-200">
                            {ann.body}
                          </p>

                          <div
                            className="mt-2 flex items-center gap-1 border-t nf-border pt-1.5"
                            onClick={(e) => e.stopPropagation()}
                          >
                            <button
                              type="button"
                              onClick={() => onLocate(ann)}
                              className="rounded px-1.5 py-0.5 text-[10.5px] font-medium text-neutral-500 hover:bg-black/[0.05] hover:text-neutral-800 dark:text-neutral-400 dark:hover:bg-white/[0.08] dark:hover:text-neutral-100"
                            >
                              {t("draft.locate")}
                            </button>
                            {onRequeueAnnotation && (
                              <button
                                type="button"
                                onClick={() => onRequeueAnnotation(ann)}
                                className="rounded px-1.5 py-0.5 text-[10.5px] font-medium text-amber-700 hover:bg-amber-500/12 hover:text-amber-800 dark:text-amber-300 dark:hover:bg-amber-500/15"
                              >
                                {t("draft.moveToDraft")}
                              </button>
                            )}
                            <button
                              type="button"
                              onClick={() => onDeleteAnnotation(ann.id)}
                              className="ml-auto rounded px-1.5 py-0.5 text-[10.5px] font-medium text-neutral-400 hover:bg-red-500/10 hover:text-red-600 dark:hover:text-red-400"
                            >
                              {t("draft.delete")}
                            </button>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            )}
          </>
        )}
      </div>

      {/* Footer controls (hidden in Bookmarks tab) */}
      {!isBookmarksView && (
      <div className="shrink-0 space-y-2.5 border-t nf-border p-3">
        <div>
          <label
            htmlFor="nf-extra-note"
            className="mb-1 block text-[11px] font-medium text-neutral-600 dark:text-neutral-400"
          >
            {t("draft.extraNoteLabel")}
          </label>
          <textarea
            id="nf-extra-note"
            rows={2}
            value={extraNote}
            onChange={(e) => setExtraNote(e.target.value)}
            placeholder={t("draft.extraNotePlaceholder")}
            className="w-full resize-none rounded-lg border nf-border bg-white/80 px-2.5 py-1.5 text-xs outline-none placeholder:text-neutral-400 focus:border-blue-500/60 dark:bg-neutral-800/70"
          />
        </div>

        <label className="flex cursor-pointer items-start gap-2 select-none">
          <input
            type="checkbox"
            checked={autoEnter}
            onChange={(e) => onAutoEnterChange(e.target.checked)}
            className="mt-0.5 rounded border-neutral-300 text-blue-600"
          />
          <span className="flex flex-col">
            <span className="text-[11.5px] font-medium text-neutral-700 dark:text-neutral-200">
              {t("draft.autoEnter")}
            </span>
            <span className="text-[10.5px] text-neutral-500">
              {t("draft.autoEnterHint")}
            </span>
          </span>
        </label>

        {/* Window-mismatch guard */}
        {mismatchPending && (
          <div
            role="alertdialog"
            aria-label={t("mismatch.title")}
            className="rounded-lg border border-amber-400/60 bg-amber-500/12 p-2.5 text-xs"
          >
            <div className="font-semibold text-amber-900 dark:text-amber-200">
              {t("mismatch.title")}
            </div>
            <p className="mt-1 text-[11px] leading-relaxed text-amber-800/90 dark:text-amber-200/85">
              {t("mismatch.message", { app: targetAppName ?? "app" })}
            </p>
            <div className="mt-2 flex flex-wrap gap-1.5">
              <button
                type="button"
                onClick={() => onCopyOnly(extraNote)}
                className="rounded-md bg-white px-2 py-1 text-[11px] font-medium text-neutral-800 shadow-sm hover:bg-neutral-50 dark:bg-neutral-800 dark:text-neutral-100"
              >
                {t("mismatch.copyClipboard")}
              </button>
              <button
                type="button"
                onClick={() => onPasteAnyway(extraNote)}
                className="rounded-md bg-amber-600 px-2 py-1 text-[11px] font-semibold text-white hover:bg-amber-700"
              >
                {t("mismatch.pasteAnyway")}
              </button>
              <button
                type="button"
                onClick={onCancelMismatch}
                className="rounded-md px-2 py-1 text-[11px] font-medium text-amber-900/80 hover:bg-amber-500/15 dark:text-amber-200"
              >
                {t("mismatch.cancel")}
              </button>
            </div>
          </div>
        )}

        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={!canSend}
            onClick={() => onSend(extraNote)}
            className="flex-1 rounded-lg bg-blue-600 px-3 py-1.5 text-xs font-semibold text-white shadow-sm transition-colors hover:bg-blue-700 disabled:cursor-not-allowed disabled:opacity-45"
          >
            {targetAppName
              ? t("draft.sendTo", { app: targetAppName })
              : t("draft.send")}
          </button>
          <button
            type="button"
            disabled={!canSend}
            onClick={() => onCopyOnly(extraNote)}
            title={t("draft.copyOnly")}
            className="rounded-lg border nf-border bg-white/80 px-2.5 py-1.5 text-xs font-medium text-neutral-700 transition-colors hover:bg-white disabled:cursor-not-allowed disabled:opacity-45 dark:bg-neutral-800/70 dark:text-neutral-200 dark:hover:bg-neutral-800"
          >
            {t("draft.copyOnly")}
          </button>
        </div>
      </div>
      )}
    </aside>
  );
});
