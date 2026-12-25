import {
  useCallback,
  useMemo,
  useState,
  type Dispatch,
  type MutableRefObject,
  type SetStateAction,
} from "react";
import type { SidebarScope } from "../components/DraftCommentsSidebar";
import type { I18nKey } from "../i18n";
import type { TextAnchor } from "../lib/anchorEngine";
import { formatFeedbackPrompt } from "../lib/feedbackFormatter";
import {
  isGuiChatHost,
  parseFileTurnId,
  resolveDispatchTarget,
  sortDraftAnnotations,
} from "../lib/formatters";
import { tauriApi } from "../lib/tauriApi";
import type {
  Annotation,
  Bookmark,
  OpenLocalFileOptions,
  OverlayContext,
  SessionSummary,
  UserPreferences,
} from "../types/domain";

function createAnnotationId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `ann-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

interface UseSessionFeedbackOptions {
  lang: "en" | "zh";
  preferences: UserPreferences;
  overlayContext: OverlayContext | null;
  selectedSession: SessionSummary | null;
  selectedSessionRef: MutableRefObject<SessionSummary | null>;
  activeTurnId: string | null;
  setActiveTurnId: Dispatch<SetStateAction<string | null>>;
  activeFilePath: string | null;
  turnIndexById: Record<string, number>;
  focusTurnInWindow: (
    turnId: string,
    turnIndex: number,
    onAfterMount?: () => void,
  ) => Promise<void>;
  handleOpenLocalFile: (
    rawPath: string,
    lineStart?: number,
    lineEnd?: number,
    forceReload?: boolean,
    options?: OpenLocalFileOptions,
  ) => Promise<void>;
  setActiveCenterTab: Dispatch<SetStateAction<string>>;
  setScrollRequestNonce: Dispatch<SetStateAction<number>>;
  showToast: (text: string, tone?: "info" | "error") => void;
  t: (key: I18nKey, vars?: Record<string, string | number>) => string;
}

export function useSessionFeedback({
  lang,
  preferences,
  overlayContext,
  selectedSession,
  selectedSessionRef,
  activeTurnId,
  setActiveTurnId,
  activeFilePath,
  turnIndexById,
  focusTurnInWindow,
  handleOpenLocalFile,
  setActiveCenterTab,
  setScrollRequestNonce,
  showToast,
  t,
}: UseSessionFeedbackOptions) {
  const [annotations, setAnnotations] = useState<Annotation[]>([]);
  const [bookmarks, setBookmarks] = useState<Bookmark[]>([]);
  const [commentScope, setCommentScope] = useState<SidebarScope>("turn");
  const [uncheckedDraftIds, setUncheckedDraftIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [activeAnnotationId, setActiveAnnotationId] = useState<string | null>(null);
  const [activeBookmarkId, setActiveBookmarkId] = useState<string | null>(null);
  const [clearNoteNonce, setClearNoteNonce] = useState(0);
  const [autoEnter, setAutoEnter] = useState(false);
  const [mismatchPending, setMismatchPending] = useState(false);
  const [accessibilityMissing, setAccessibilityMissing] = useState(false);
  const [isSending, setIsSending] = useState(false);

  const loadSessionAnnotations = useCallback(
    async (sessionId: string) => {
      try {
        const list = await tauriApi.listAnnotations(sessionId, true);
        if (selectedSessionRef.current?.id !== sessionId) {
          return;
        }
        setAnnotations(list);
      } catch {
        // Keep current list on transient fetch errors.
      }
    },
    [selectedSessionRef],
  );

  const loadSessionBookmarks = useCallback(async (sessionId: string) => {
    try {
      const list = await tauriApi.listBookmarks(sessionId);
      setBookmarks(Array.isArray(list) ? list : []);
    } catch {
      setBookmarks([]);
    }
  }, []);

  const resetFeedbackForSession = useCallback(() => {
    setMismatchPending(false);
    setAccessibilityMissing(false);
    setActiveAnnotationId(null);
    setActiveBookmarkId(null);
    setCommentScope("turn");
    setUncheckedDraftIds(new Set());
  }, []);

  const draftAnnotations = useMemo(
    () =>
      sortDraftAnnotations(
        annotations.filter((ann) => ann.status === "draft"),
        turnIndexById,
      ),
    [annotations, turnIndexById],
  );

  const sentAnnotations = useMemo(
    () =>
      sortDraftAnnotations(
        annotations.filter((ann) => ann.status === "sent"),
        turnIndexById,
      ),
    [annotations, turnIndexById],
  );

  const sentCount = sentAnnotations.length;

  const scopedDraftAnnotations = useMemo(() => {
    if (commentScope !== "turn") {
      return draftAnnotations;
    }
    if (activeFilePath) {
      return draftAnnotations.filter(
        (ann) => parseFileTurnId(ann.turn_id)?.path === activeFilePath,
      );
    }
    if (activeTurnId) {
      return draftAnnotations.filter((ann) => ann.turn_id === activeTurnId);
    }
    return draftAnnotations;
  }, [commentScope, activeFilePath, activeTurnId, draftAnnotations]);

  const scopedSentAnnotations = useMemo(() => {
    if (commentScope !== "turn") {
      return sentAnnotations;
    }
    if (activeFilePath) {
      return sentAnnotations.filter(
        (ann) => parseFileTurnId(ann.turn_id)?.path === activeFilePath,
      );
    }
    if (activeTurnId) {
      return sentAnnotations.filter((ann) => ann.turn_id === activeTurnId);
    }
    return sentAnnotations;
  }, [commentScope, activeFilePath, activeTurnId, sentAnnotations]);

  const activeFileAnnotations = useMemo(
    () =>
      activeFilePath
        ? annotations.filter(
            (ann) => parseFileTurnId(ann.turn_id)?.path === activeFilePath,
          )
        : [],
    [annotations, activeFilePath],
  );

  const activeFileBookmarks = useMemo(
    () =>
      activeFilePath
        ? bookmarks.filter(
            (bm) => parseFileTurnId(bm.turn_id)?.path === activeFilePath,
          )
        : [],
    [bookmarks, activeFilePath],
  );

  const fileDraftNumberById = useMemo(() => {
    const map: Record<string, number> = {};
    draftAnnotations.forEach((ann, idx) => {
      map[ann.id] = idx + 1;
    });
    return map;
  }, [draftAnnotations]);

  const draftCountByFilePath = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const ann of draftAnnotations) {
      const ref = parseFileTurnId(ann.turn_id);
      if (ref) {
        counts[ref.path] = (counts[ref.path] ?? 0) + 1;
      }
    }
    return counts;
  }, [draftAnnotations]);

  const selectedScopedDraftAnnotations = useMemo(
    () =>
      scopedDraftAnnotations.filter((ann) => !uncheckedDraftIds.has(ann.id)),
    [scopedDraftAnnotations, uncheckedDraftIds],
  );

  const commentCountsByTurn = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const ann of draftAnnotations) {
      counts[ann.turn_id] = (counts[ann.turn_id] ?? 0) + 1;
    }
    return counts;
  }, [draftAnnotations]);

  const handleToggleDraftSelected = useCallback((annotationId: string) => {
    setUncheckedDraftIds((prev) => {
      const next = new Set(prev);
      if (next.has(annotationId)) {
        next.delete(annotationId);
      } else {
        next.add(annotationId);
      }
      return next;
    });
  }, []);

  const handleToggleAllDraftsSelected = useCallback(
    (annotationIds: string[], selected: boolean) => {
      setUncheckedDraftIds((prev) => {
        const next = new Set(prev);
        for (const id of annotationIds) {
          if (selected) {
            next.delete(id);
          } else {
            next.add(id);
          }
        }
        return next;
      });
    },
    [],
  );

  const handleSelectAnnotation = useCallback(
    (annotationId: string) => {
      setActiveBookmarkId(null);
      setActiveAnnotationId(annotationId);
      setCommentScope((prev) => (prev === "bookmarks" ? "turn" : prev));
      setScrollRequestNonce((n) => n + 1);
      const target = annotations.find((a) => a.id === annotationId);
      if (target) {
        const fileRef = parseFileTurnId(target.turn_id);
        if (fileRef) {
          void handleOpenLocalFile(fileRef.path, fileRef.lineStart, fileRef.lineEnd);
        } else {
          setActiveCenterTab("conversation");
          setActiveTurnId(target.turn_id);
        }
      }
    },
    [annotations, handleOpenLocalFile, setActiveCenterTab, setActiveTurnId, setScrollRequestNonce],
  );

  const handleLocateAnnotation = useCallback(
    (annotation: Annotation) => {
      setActiveBookmarkId(null);
      setActiveAnnotationId(annotation.id);
      const fileRef = parseFileTurnId(annotation.turn_id);
      if (fileRef) {
        void handleOpenLocalFile(fileRef.path, fileRef.lineStart, fileRef.lineEnd);
        return;
      }
      setActiveCenterTab("conversation");
      setActiveTurnId(annotation.turn_id);
      const targetIndex = turnIndexById[annotation.turn_id];
      if (targetIndex !== undefined && !document.getElementById(`turn-${annotation.turn_id}`)) {
        void focusTurnInWindow(annotation.turn_id, targetIndex, () => {
          setScrollRequestNonce((n) => n + 1);
        });
      } else {
        setScrollRequestNonce((n) => n + 1);
      }
    },
    [
      focusTurnInWindow,
      handleOpenLocalFile,
      setActiveCenterTab,
      setActiveTurnId,
      setScrollRequestNonce,
      turnIndexById,
    ],
  );

  const handleSelectBookmark = useCallback(
    (bookmarkId: string) => {
      setActiveAnnotationId(null);
      setActiveBookmarkId(bookmarkId);
      setCommentScope("bookmarks");
      setScrollRequestNonce((n) => n + 1);
      const target = bookmarks.find((b) => b.id === bookmarkId);
      if (target) {
        const fileRef = parseFileTurnId(target.turn_id);
        if (fileRef) {
          void handleOpenLocalFile(fileRef.path, fileRef.lineStart, fileRef.lineEnd);
        } else {
          setActiveCenterTab("conversation");
          setActiveTurnId(target.turn_id);
        }
      }
    },
    [bookmarks, handleOpenLocalFile, setActiveCenterTab, setActiveTurnId, setScrollRequestNonce],
  );

  const handleLocateBookmark = useCallback(
    (bookmark: Bookmark) => {
      setActiveAnnotationId(null);
      setActiveBookmarkId(bookmark.id);
      const fileRef = parseFileTurnId(bookmark.turn_id);
      if (fileRef) {
        void handleOpenLocalFile(fileRef.path, fileRef.lineStart, fileRef.lineEnd);
        return;
      }
      setActiveCenterTab("conversation");
      setActiveTurnId(bookmark.turn_id);
      const targetIndex = turnIndexById[bookmark.turn_id];
      if (targetIndex !== undefined && !document.getElementById(`turn-${bookmark.turn_id}`)) {
        void focusTurnInWindow(bookmark.turn_id, targetIndex, () => {
          setScrollRequestNonce((n) => n + 1);
        });
      } else {
        setScrollRequestNonce((n) => n + 1);
      }
    },
    [
      focusTurnInWindow,
      handleOpenLocalFile,
      setActiveCenterTab,
      setActiveTurnId,
      setScrollRequestNonce,
      turnIndexById,
    ],
  );

  const handleCreateBookmark = useCallback(
    async (anchor: TextAnchor, note: string) => {
      const current = selectedSessionRef.current;
      if (!current) {
        return;
      }
      const bookmark: Bookmark = {
        id: `bm-${createAnnotationId()}`,
        session_id: current.id,
        turn_id: anchor.turn_id,
        quote: anchor.quote,
        prefix: anchor.prefix,
        suffix: anchor.suffix,
        start_offset: anchor.start_offset,
        end_offset: anchor.end_offset,
        note,
        created_at: new Date().toISOString(),
      };
      setBookmarks((prev) => [...prev, bookmark]);
      if (!parseFileTurnId(bookmark.turn_id)) {
        setActiveTurnId(bookmark.turn_id);
      }
      setActiveAnnotationId(null);
      setActiveBookmarkId(bookmark.id);
      try {
        await tauriApi.saveBookmark(bookmark);
        showToast(t("toast.bookmarkSaved"));
      } catch (err) {
        setBookmarks((prev) => prev.filter((item) => item.id !== bookmark.id));
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [selectedSessionRef, setActiveTurnId, showToast, t],
  );

  const handleUpdateBookmark = useCallback(
    async (bookmark: Bookmark, newNote: string) => {
      const updated: Bookmark = { ...bookmark, note: newNote };
      setBookmarks((prev) =>
        prev.map((item) => (item.id === bookmark.id ? updated : item)),
      );
      try {
        await tauriApi.saveBookmark(updated);
      } catch (err) {
        setBookmarks((prev) =>
          prev.map((item) => (item.id === bookmark.id ? bookmark : item)),
        );
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, t],
  );

  const handleDeleteBookmark = useCallback(
    async (bookmarkId: string) => {
      const previous = bookmarks;
      setBookmarks((prev) => prev.filter((item) => item.id !== bookmarkId));
      setActiveBookmarkId((prev) => (prev === bookmarkId ? null : prev));
      try {
        await tauriApi.deleteBookmark(bookmarkId);
        showToast(t("toast.bookmarkDeleted"));
      } catch (err) {
        setBookmarks(previous);
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [bookmarks, showToast, t],
  );

  const handleCreateAnnotation = useCallback(
    async (anchor: TextAnchor, body: string) => {
      const current = selectedSessionRef.current;
      if (!current) {
        return;
      }
      const ann: Annotation = {
        id: createAnnotationId(),
        session_id: current.id,
        turn_id: anchor.turn_id,
        quote: anchor.quote,
        prefix: anchor.prefix,
        suffix: anchor.suffix,
        start_offset: anchor.start_offset,
        end_offset: anchor.end_offset,
        body,
        status: "draft",
        batch_id: null,
        created_at: new Date().toISOString(),
        sent_at: null,
      };
      setAnnotations((prev) => [...prev, ann]);
      if (!parseFileTurnId(ann.turn_id)) {
        setActiveTurnId(ann.turn_id);
      }
      setActiveAnnotationId(ann.id);
      setCommentScope((prev) => (prev === "bookmarks" ? "turn" : prev));
      try {
        await tauriApi.saveAnnotation(ann);
      } catch (err) {
        setAnnotations((prev) => prev.filter((item) => item.id !== ann.id));
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [selectedSessionRef, setActiveTurnId, showToast, t],
  );

  const handleUpdateAnnotation = useCallback(
    async (ann: Annotation, newBody: string) => {
      const updated: Annotation = { ...ann, body: newBody };
      setAnnotations((prev) =>
        prev.map((item) => (item.id === ann.id ? updated : item)),
      );
      try {
        await tauriApi.saveAnnotation(updated);
      } catch (err) {
        setAnnotations((prev) =>
          prev.map((item) => (item.id === ann.id ? ann : item)),
        );
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, t],
  );

  const handleDeleteAnnotation = useCallback(
    async (annotationId: string) => {
      const snapshot = annotations;
      setAnnotations((prev) => prev.filter((item) => item.id !== annotationId));
      setUncheckedDraftIds((prev) => {
        if (!prev.has(annotationId)) {
          return prev;
        }
        const next = new Set(prev);
        next.delete(annotationId);
        return next;
      });
      if (activeAnnotationId === annotationId) {
        setActiveAnnotationId(null);
      }
      try {
        await tauriApi.deleteAnnotation(annotationId);
      } catch (err) {
        setAnnotations(snapshot);
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [annotations, activeAnnotationId, showToast, t],
  );

  const handleRequeueAnnotation = useCallback(
    async (ann: Annotation) => {
      const updated: Annotation = {
        ...ann,
        status: "draft",
        batch_id: null,
        sent_at: null,
      };
      setAnnotations((prev) =>
        prev.map((item) => (item.id === ann.id ? updated : item)),
      );
      setUncheckedDraftIds((prev) => {
        if (!prev.has(ann.id)) {
          return prev;
        }
        const next = new Set(prev);
        next.delete(ann.id);
        return next;
      });
      if (!parseFileTurnId(ann.turn_id)) {
        setActiveTurnId(ann.turn_id);
      }
      setActiveAnnotationId(ann.id);
      try {
        await tauriApi.saveAnnotation(updated);
        showToast(t("toast.movedToDraft"));
      } catch (err) {
        setAnnotations((prev) =>
          prev.map((item) => (item.id === ann.id ? ann : item)),
        );
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [setActiveTurnId, showToast, t],
  );

  const buildFormattedFeedback = useCallback(
    (note: string) => {
      const template =
        lang === "zh"
          ? preferences.feedback_template_zh
          : preferences.feedback_template_en;
      return formatFeedbackPrompt(
        selectedScopedDraftAnnotations,
        turnIndexById,
        note,
        template,
        lang,
      );
    },
    [lang, preferences, selectedScopedDraftAnnotations, turnIndexById],
  );

  const handleCopyOnly = useCallback(
    async (note: string) => {
      const formatted = buildFormattedFeedback(note);
      try {
        await tauriApi.copyToClipboard(formatted);
      } catch {
        try {
          await navigator.clipboard?.writeText(formatted);
        } catch {
          // Ignore clipboard permission errors in non-browser/test environments.
        }
      }
      setMismatchPending(false);
      showToast(t("toast.feedbackCopied"));
    },
    [buildFormattedFeedback, showToast, t],
  );

  const handleCopySessionId = useCallback(
    async (sessionId: string) => {
      try {
        await tauriApi.copyToClipboard(sessionId);
      } catch {
        try {
          await navigator.clipboard?.writeText(sessionId);
        } catch {
          // Ignore clipboard permission errors in non-browser/test environments.
        }
      }
      showToast(t("toast.sessionIdCopied", { id: sessionId }));
    },
    [showToast, t],
  );

  const dispatchDrafts = useCallback(
    async (forcePaste: boolean, note: string) => {
      if (!selectedSession) {
        return;
      }
      const { targetAppName, matchesSummonedHarness } = resolveDispatchTarget(
        selectedSession,
        overlayContext,
        preferences.default_terminal,
      );
      const summonedId = overlayContext?.summoned_session_id;
      const isGuiChatHarness =
        selectedSession.harness === "antigravity" ||
        selectedSession.harness === "cursor" ||
        isGuiChatHost(overlayContext?.summoned_app);
      if (
        !forcePaste &&
        matchesSummonedHarness &&
        ((summonedId && selectedSession.id !== summonedId) ||
          (!summonedId && !isGuiChatHarness))
      ) {
        setMismatchPending(true);
        return;
      }

      const formatted = buildFormattedFeedback(note);
      const draftIds = selectedScopedDraftAnnotations.map((ann) => ann.id);
      setIsSending(true);
      try {
        const result = await tauriApi.dispatchFeedback(
          selectedSession.id,
          draftIds,
          formatted,
          autoEnter,
          forcePaste,
          selectedSession.harness,
        );

        if (result.status === "accessibility_missing") {
          setMismatchPending(false);
          setAccessibilityMissing(true);
          if (!result.copied_to_clipboard) {
            showToast(result.message, "error");
          }
          return;
        }
        if (result.status === "session_mismatch") {
          setMismatchPending(true);
          return;
        }
        if (result.status === "copied_only") {
          setMismatchPending(false);
          if (result.copied_to_clipboard) {
            showToast(t("toast.feedbackCopied"));
          } else {
            showToast(result.message, "error");
          }
          return;
        }

        const sentSet = new Set(draftIds);
        const now = new Date().toISOString();
        setAnnotations((prev) =>
          prev.map((item) =>
            sentSet.has(item.id)
              ? {
                  ...item,
                  status: "sent",
                  batch_id: result.batch_id,
                  sent_at: now,
                }
              : item,
          ),
        );
        setUncheckedDraftIds((prev) => {
          if (prev.size === 0) {
            return prev;
          }
          const next = new Set(prev);
          for (const id of draftIds) {
            next.delete(id);
          }
          return next;
        });
        setClearNoteNonce((n) => n + 1);
        setMismatchPending(false);
        setAccessibilityMissing(false);
        setActiveAnnotationId(null);
        showToast(
          t("toast.feedbackSent", {
            app: result.target_app ?? targetAppName ?? "app",
          }),
        );
      } catch (err) {
        showToast(t("toast.error", { error: String(err) }), "error");
      } finally {
        setIsSending(false);
      }
    },
    [
      selectedSession,
      overlayContext,
      preferences.default_terminal,
      buildFormattedFeedback,
      selectedScopedDraftAnnotations,
      autoEnter,
      showToast,
      t,
    ],
  );

  const handleOpenAccessibilitySettings = useCallback(async () => {
    try {
      await tauriApi.openAccessibilitySettings();
    } catch (err) {
      showToast(t("toast.error", { error: String(err) }), "error");
    }
  }, [showToast, t]);

  return {
    annotations,
    setAnnotations,
    bookmarks,
    setBookmarks,
    commentScope,
    setCommentScope,
    uncheckedDraftIds,
    activeAnnotationId,
    setActiveAnnotationId,
    activeBookmarkId,
    setActiveBookmarkId,
    clearNoteNonce,
    autoEnter,
    setAutoEnter,
    mismatchPending,
    setMismatchPending,
    accessibilityMissing,
    setAccessibilityMissing,
    isSending,
    draftAnnotations,
    sentCount,
    scopedDraftAnnotations,
    scopedSentAnnotations,
    activeFileAnnotations,
    activeFileBookmarks,
    fileDraftNumberById,
    draftCountByFilePath,
    commentCountsByTurn,
    loadSessionAnnotations,
    loadSessionBookmarks,
    resetFeedbackForSession,
    handleToggleDraftSelected,
    handleToggleAllDraftsSelected,
    handleSelectAnnotation,
    handleLocateAnnotation,
    handleSelectBookmark,
    handleLocateBookmark,
    handleCreateBookmark,
    handleUpdateBookmark,
    handleDeleteBookmark,
    handleCreateAnnotation,
    handleUpdateAnnotation,
    handleDeleteAnnotation,
    handleRequeueAnnotation,
    handleCopyOnly,
    handleCopySessionId,
    dispatchDrafts,
    handleOpenAccessibilitySettings,
  };
}
