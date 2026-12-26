import { useEffect, useRef, useState } from "react";
import { useI18n } from "../i18n";
import { tauriApi } from "../lib/tauriApi";

export interface CommentPopoverProps {
  mode: "add" | "edit";
  quote: string;
  initialBody?: string;
  position: { top: number; left: number } | null;
  closeOnOutsideClick?: boolean;
  onSave: (body: string) => void;
  onSaveBookmark?: (note: string) => void;
  onCancel: () => void;
}

function clampPopoverPos(top: number, left: number): { top: number; left: number } {
  const maxTop = Math.max(12, window.innerHeight - 230);
  const maxLeft = Math.max(12, window.innerWidth - 332);
  return {
    top: Math.max(12, Math.min(maxTop, top)),
    left: Math.max(12, Math.min(maxLeft, left)),
  };
}

export function CommentPopover({
  mode,
  quote,
  initialBody = "",
  position,
  closeOnOutsideClick = false,
  onSave,
  onSaveBookmark,
  onCancel,
}: CommentPopoverProps) {
  const { t } = useI18n();
  const [body, setBody] = useState(initialBody);
  const [dragPos, setDragPos] = useState<{ top: number; left: number } | null>(() =>
    position ? clampPopoverPos(position.top, position.left) : null,
  );
  const [isDragging, setIsDragging] = useState(false);
  const [copied, setCopied] = useState(false);
  const popoverRef = useRef<HTMLDivElement | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const copyTimerRef = useRef<number | null>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const onCancelRef = useRef(onCancel);
  onCancelRef.current = onCancel;

  useEffect(() => {
    setCopied(false);
  }, [quote]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      dragCleanupRef.current?.();
    };
  }, []);

  useEffect(() => {
    setBody(initialBody);
  }, [initialBody]);

  useEffect(() => {
    if (position) {
      setDragPos(clampPopoverPos(position.top, position.left));
    } else {
      setDragPos(null);
    }
  }, [position?.top, position?.left]);

  useEffect(() => {
    textareaRef.current?.focus();
  }, []);

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) {
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onCancelRef.current();
      }
    };
    window.addEventListener("keydown", handleKeyDown, true);
    return () => window.removeEventListener("keydown", handleKeyDown, true);
  }, []);

  useEffect(() => {
    if (!closeOnOutsideClick) {
      return;
    }
    const handlePointerDown = (event: MouseEvent) => {
      if (
        popoverRef.current &&
        !popoverRef.current.contains(event.target as Node)
      ) {
        onCancelRef.current();
      }
    };
    window.addEventListener("mousedown", handlePointerDown, true);
    return () => window.removeEventListener("mousedown", handlePointerDown, true);
  }, [closeOnOutsideClick]);

  const handleDragStart = (event: React.MouseEvent<HTMLDivElement>) => {
    if (event.button !== 0) {
      return;
    }
    const el = popoverRef.current;
    if (!el) {
      return;
    }
    event.preventDefault();
    dragCleanupRef.current?.();
    const rect = el.getBoundingClientRect();
    const startX = event.clientX;
    const startY = event.clientY;
    const origLeft = dragPos?.left ?? rect.left;
    const origTop = dragPos?.top ?? rect.top;
    setIsDragging(true);

    const handleMove = (moveEvent: MouseEvent) => {
      const dx = moveEvent.clientX - startX;
      const dy = moveEvent.clientY - startY;
      setDragPos(clampPopoverPos(origTop + dy, origLeft + dx));
    };

    const cleanup = () => {
      window.removeEventListener("mousemove", handleMove);
      window.removeEventListener("mouseup", handleUp, true);
      window.removeEventListener("blur", handleUp);
      if (dragCleanupRef.current === cleanup) {
        dragCleanupRef.current = null;
      }
    };

    const handleUp = () => {
      setIsDragging(false);
      cleanup();
    };

    dragCleanupRef.current = cleanup;
    window.addEventListener("mousemove", handleMove);
    // Use capture phase so the popover's `onMouseUp={e => e.stopPropagation()}`
    // does not swallow release events when the cursor is over the popover.
    window.addEventListener("mouseup", handleUp, true);
    window.addEventListener("blur", handleUp);
  };

  const handleCopyQuote = async () => {
    if (!quote) {
      return;
    }
    try {
      await tauriApi.copyToClipboard(quote);
    } catch {
      try {
        await navigator.clipboard?.writeText(quote);
      } catch {
        // Ignore clipboard permission errors in restricted environments.
      }
    }
    setCopied(true);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => setCopied(false), 1600);
  };

  const handleSubmit = () => {
    const trimmed = body.trim();
    if (trimmed.length === 0) {
      return;
    }
    onSave(trimmed);
  };

  const style = dragPos
    ? {
        position: "fixed" as const,
        top: `${dragPos.top}px`,
        left: `${dragPos.left}px`,
      }
    : undefined;

  return (
    <div
      ref={popoverRef}
      data-nf-popover="true"
      style={style}
      role="dialog"
      aria-label={
        mode === "edit" ? t("commentPopover.editTitle") : t("commentPopover.addTitle")
      }
      className="z-50 w-80 rounded-xl border nf-border bg-white p-3 shadow-2xl dark:bg-neutral-900"
      onMouseUp={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
          e.preventDefault();
          e.stopPropagation();
          handleSubmit();
          return;
        }
        if (
          (e.metaKey || e.ctrlKey) &&
          !e.shiftKey &&
          !e.altKey &&
          e.key.toLowerCase() === "c"
        ) {
          const ta = textareaRef.current;
          const hasTextareaSelection =
            document.activeElement === ta &&
            ta !== null &&
            ta.selectionStart !== ta.selectionEnd;
          if (!hasTextareaSelection) {
            e.preventDefault();
            e.stopPropagation();
            void handleCopyQuote();
          }
        }
      }}
    >
      <div
        data-testid="comment-popover-drag-handle"
        title={t("commentPopover.dragHint")}
        onMouseDown={handleDragStart}
        className={`mb-1.5 flex items-center justify-between select-none text-[11px] font-semibold text-neutral-600 dark:text-neutral-300 ${
          isDragging ? "cursor-grabbing" : "cursor-grab"
        }`}
      >
        <span>
          {mode === "edit" ? t("commentPopover.editTitle") : t("commentPopover.addTitle")}
        </span>
        <span
          aria-hidden="true"
          className="rounded px-1 text-[11px] tracking-widest text-neutral-400 hover:bg-black/[0.04] dark:hover:bg-white/[0.06]"
        >
          ⋮⋮
        </span>
      </div>
      <div className="mb-2 flex items-start gap-2">
        <blockquote className="min-w-0 flex-1 line-clamp-2 border-l-2 border-amber-400/80 pl-2 text-[11.5px] italic text-neutral-500 dark:text-neutral-400">
          “{quote}”
        </blockquote>
        <button
          type="button"
          data-testid="popover-copy-quote"
          title={t("commentPopover.copyQuoteHint")}
          onClick={() => void handleCopyQuote()}
          className="shrink-0 rounded-md border nf-border bg-neutral-100/80 px-2 py-0.5 text-[11px] font-medium text-neutral-600 transition-colors hover:bg-black/[0.06] dark:bg-neutral-800 dark:text-neutral-300 dark:hover:bg-white/[0.1]"
        >
          {copied ? t("commentPopover.copied") : t("commentPopover.copy")}
        </button>
      </div>
      <textarea
        ref={textareaRef}
        rows={3}
        value={body}
        onChange={(e) => setBody(e.target.value)}
        placeholder={t("commentPopover.placeholder")}
        className="w-full resize-none rounded-lg border nf-border bg-neutral-50 px-2.5 py-2 text-xs text-neutral-900 outline-none focus:border-blue-500/60 dark:bg-neutral-800 dark:text-neutral-100"
      />
      <div className="mt-2 flex items-center justify-end gap-2">
        {mode === "add" && onSaveBookmark && (
          <button
            type="button"
            data-testid="popover-save-bookmark"
            onClick={() => onSaveBookmark(body.trim())}
            className="mr-auto rounded-md border border-blue-500/35 bg-blue-500/10 px-2.5 py-1 text-xs font-medium text-blue-700 transition-colors hover:bg-blue-500/20 dark:text-blue-300"
          >
            {t("commentPopover.saveBookmark")}
          </button>
        )}
        <button
          type="button"
          onClick={onCancel}
          className="rounded-md px-2.5 py-1 text-xs font-medium text-neutral-600 transition-colors hover:bg-black/[0.05] dark:text-neutral-300 dark:hover:bg-white/[0.08]"
        >
          {t("commentPopover.cancel")}
        </button>
        <button
          type="button"
          disabled={body.trim().length === 0}
          onClick={handleSubmit}
          className="rounded-md bg-amber-500 px-2.5 py-1 text-xs font-semibold text-white transition-colors hover:bg-amber-600 disabled:cursor-not-allowed disabled:opacity-45"
        >
          {t("commentPopover.save")}
        </button>
      </div>
    </div>
  );
}
