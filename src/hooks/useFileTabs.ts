import {
  useCallback,
  useMemo,
  useState,
  type Dispatch,
  type MutableRefObject,
  type SetStateAction,
} from "react";
import type { I18nKey } from "../i18n";
import { tauriApi } from "../lib/tauriApi";
import type {
  LocalFileContent,
  OpenLocalFileOptions,
  SessionSummary,
} from "../types/domain";

export interface OpenedFileTab {
  path: string;
  fileName: string;
  displayPath: string;
  lineStart?: number;
  lineEnd?: number;
  turnDiff?: string | null;
  turnIndex?: number;
  preferredMode?: "preview" | "source" | "diff";
}

interface UseFileTabsOptions {
  selectedSessionRef: MutableRefObject<SessionSummary | null>;
  showToast: (text: string, tone?: "info" | "error") => void;
  t: (key: I18nKey, vars?: Record<string, string | number>) => string;
  tRef: MutableRefObject<
    (key: I18nKey, vars?: Record<string, string | number>) => string
  >;
  setScrollRequestNonce: Dispatch<SetStateAction<number>>;
}

export function useFileTabs({
  selectedSessionRef,
  showToast,
  t,
  tRef,
  setScrollRequestNonce,
}: UseFileTabsOptions) {
  const [openFiles, setOpenFiles] = useState<OpenedFileTab[]>([]);
  const [activeCenterTab, setActiveCenterTab] = useState<string>("conversation");
  const [fileContentsByPath, setFileContentsByPath] = useState<
    Record<string, LocalFileContent>
  >({});
  const [loadingFilePath, setLoadingFilePath] = useState<string | null>(null);
  const [fileErrorByPath, setFileErrorByPath] = useState<Record<string, string>>({});

  const activeFileTab = useMemo(
    () =>
      activeCenterTab !== "conversation"
        ? openFiles.find((f) => f.path === activeCenterTab) ?? null
        : null,
    [activeCenterTab, openFiles],
  );
  const activeFilePath = activeFileTab?.path ?? null;

  const resetFileTabs = useCallback(() => {
    setOpenFiles([]);
    setActiveCenterTab("conversation");
    setFileContentsByPath({});
    setLoadingFilePath(null);
    setFileErrorByPath({});
  }, []);

  const handleOpenExternalUrl = useCallback(
    async (url: string) => {
      try {
        await tauriApi.openExternalUrl(url);
      } catch (err) {
        showToast(tRef.current("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, tRef],
  );

  const handleOpenLocalFile = useCallback(
    async (
      rawPath: string,
      lineStart?: number,
      lineEnd?: number,
      forceReload = false,
      options?: OpenLocalFileOptions,
    ) => {
      const current = selectedSessionRef.current;
      const workspaceRoot = current?.worktree_path ?? current?.cwd ?? null;
      const fallbackName =
        rawPath.replace(/\\/g, "/").split("/").pop() || rawPath;

      setLoadingFilePath(rawPath);
      try {
        const content = await tauriApi.readLocalFile(rawPath, workspaceRoot);
        if (!content || typeof content.path !== "string") {
          throw new Error("Unable to read local file.");
        }
        setFileContentsByPath((prev) => ({
          ...prev,
          [content.path]: content,
        }));
        setFileErrorByPath((prev) => {
          if (!prev[content.path] && !prev[rawPath]) {
            return prev;
          }
          const next = { ...prev };
          delete next[content.path];
          delete next[rawPath];
          return next;
        });
        setOpenFiles((prev) => {
          const existingIdx = prev.findIndex((f) => f.path === content.path);
          const tab: OpenedFileTab = {
            path: content.path,
            fileName: content.file_name,
            displayPath: content.display_path,
            lineStart,
            lineEnd,
            turnDiff: options?.turnDiff,
            turnIndex: options?.turnIndex,
            preferredMode: options?.preferredMode,
          };
          if (existingIdx >= 0) {
            const copy = [...prev];
            copy[existingIdx] = {
              ...copy[existingIdx],
              ...tab,
              lineStart:
                lineStart ?? (forceReload ? copy[existingIdx].lineStart : undefined),
              lineEnd:
                lineEnd ?? (forceReload ? copy[existingIdx].lineEnd : undefined),
              turnDiff:
                options?.turnDiff !== undefined
                  ? options.turnDiff
                  : forceReload
                    ? copy[existingIdx].turnDiff
                    : undefined,
              turnIndex:
                options?.turnIndex !== undefined
                  ? options.turnIndex
                  : forceReload
                    ? copy[existingIdx].turnIndex
                    : undefined,
              preferredMode:
                options?.preferredMode !== undefined
                  ? options.preferredMode
                  : forceReload
                    ? copy[existingIdx].preferredMode
                    : undefined,
            };
            return copy;
          }
          return [...prev, tab];
        });
        setActiveCenterTab(content.path);
        setScrollRequestNonce((n) => n + 1);
      } catch (err) {
        const msg = String(err);
        setOpenFiles((prev) => {
          const existingIdx = prev.findIndex((f) => f.path === rawPath);
          const nextTab: OpenedFileTab = {
            path: rawPath,
            fileName: fallbackName,
            displayPath: rawPath,
            lineStart,
            lineEnd,
            turnDiff: options?.turnDiff,
            turnIndex: options?.turnIndex,
            preferredMode: options?.preferredMode,
          };
          if (existingIdx >= 0) {
            const copy = [...prev];
            copy[existingIdx] = { ...copy[existingIdx], ...nextTab };
            return copy;
          }
          return [...prev, nextTab];
        });
        setFileErrorByPath((prev) => ({ ...prev, [rawPath]: msg }));
        setActiveCenterTab(rawPath);
        setScrollRequestNonce((n) => n + 1);
      } finally {
        setLoadingFilePath((prev) => (prev === rawPath ? null : prev));
      }
    },
    [selectedSessionRef, setScrollRequestNonce],
  );

  const handleCloseFileTab = useCallback((filePath: string) => {
    setOpenFiles((prev) => {
      const idx = prev.findIndex((f) => f.path === filePath);
      const next = prev.filter((f) => f.path !== filePath);
      setActiveCenterTab((cur) => {
        if (cur !== filePath) {
          return cur;
        }
        if (next.length === 0) {
          return "conversation";
        }
        return next[Math.max(0, idx - 1)]?.path ?? "conversation";
      });
      return next;
    });
  }, []);

  const handleRevealFileInFinder = useCallback(
    async (filePath: string) => {
      try {
        await tauriApi.revealWorktree(filePath, false);
      } catch (err) {
        showToast(t("toast.error", { error: String(err) }), "error");
      }
    },
    [showToast, t],
  );

  return {
    openFiles,
    activeCenterTab,
    setActiveCenterTab,
    activeFileTab,
    activeFilePath,
    fileContentsByPath,
    loadingFilePath,
    fileErrorByPath,
    resetFileTabs,
    handleOpenExternalUrl,
    handleOpenLocalFile,
    handleCloseFileTab,
    handleRevealFileInFinder,
  };
}
