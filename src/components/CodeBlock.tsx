import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { defaultSchema } from "rehype-sanitize";
import { useI18n } from "../i18n";

export function safeMarkdownUrlTransform(url: string): string {
  const trimmed = url.trim();
  if (/^(javascript|vbscript|data):/i.test(trimmed)) {
    return "";
  }
  return trimmed;
}

export const MARKDOWN_SANITIZE_SCHEMA = {
  ...defaultSchema,
  attributes: {
    ...defaultSchema.attributes,
    div: [...(defaultSchema.attributes?.div ?? []), "align"],
    p: [...(defaultSchema.attributes?.p ?? []), "align"],
    h1: [...(defaultSchema.attributes?.h1 ?? []), "align"],
    h2: [...(defaultSchema.attributes?.h2 ?? []), "align"],
    h3: [...(defaultSchema.attributes?.h3 ?? []), "align"],
    img: [...(defaultSchema.attributes?.img ?? []), "width", "height", "align"],
    a: [...(defaultSchema.attributes?.a ?? []), "id", "name"],
  },
};

export function extractCodeBlockMeta(children: ReactNode): {
  language: string;
  lineCount: number;
} {
  let language = "";
  let text = "";

  const walk = (node: ReactNode): void => {
    if (typeof node === "string" || typeof node === "number") {
      text += String(node);
      return;
    }
    if (Array.isArray(node)) {
      node.forEach(walk);
      return;
    }
    if (node && typeof node === "object" && "props" in node) {
      const props = (node as { props?: { className?: string; children?: ReactNode } }).props;
      if (!language && typeof props?.className === "string") {
        const match = /language-([\w+-]+)/i.exec(props.className);
        if (match) {
          language = match[1].toLowerCase();
        }
      }
      if (props?.children !== undefined) {
        walk(props.children);
      }
    }
  };

  walk(children);
  const normalized = text.replace(/\r\n/g, "\n").replace(/\n$/, "");
  const lineCount = normalized.length === 0 ? 1 : normalized.split("\n").length;
  return { language, lineCount };
}

export function CodeBlock({ children }: { children?: ReactNode }) {
  const { t } = useI18n();
  const [copied, setCopied] = useState(false);
  const preRef = useRef<HTMLPreElement | null>(null);
  const timerRef = useRef<number | null>(null);

  const { language, lineCount } = useMemo(() => extractCodeBlockMeta(children), [children]);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    };
  }, []);

  const handleCopy = async () => {
    const codeText = preRef.current?.textContent ?? "";
    try {
      await navigator.clipboard?.writeText(codeText);
    } catch {
      // Ignore clipboard failures in restricted test environments.
    }
    setCopied(true);
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
    }
    timerRef.current = window.setTimeout(() => setCopied(false), 1600);
  };

  return (
    <div
      className="nf-code-surface my-3 overflow-hidden rounded-lg border"
      style={{ borderColor: "var(--nf-code-border)" }}
    >
      <div
        data-nf-ignore-anchor="true"
        className="flex items-center justify-between border-b px-2.5 py-1"
        style={{
          background: "var(--nf-code-header)",
          borderColor: "var(--nf-code-border)",
        }}
      >
        <span className="font-mono text-[10px] font-medium uppercase tracking-wide opacity-60">
          {language || "code"}
        </span>
        <button
          type="button"
          data-nf-ignore-anchor="true"
          onClick={() => void handleCopy()}
          className="rounded px-1.5 py-0.5 text-[10.5px] font-medium opacity-75 transition-opacity hover:opacity-100"
        >
          {copied ? t("reader.copied") : t("reader.copyCode")}
        </button>
      </div>
      <div className="flex overflow-x-auto" style={{ background: "var(--nf-code-bg)" }}>
        <div
          aria-hidden="true"
          data-nf-ignore-anchor="true"
          data-testid="codeblock-line-numbers"
          className="nf-code-gutter shrink-0 select-none px-2.5 py-[0.85rem] text-right font-mono text-[12.5px] leading-[1.55]"
        >
          {Array.from({ length: lineCount }, (_, idx) => (
            <div key={idx}>{idx + 1}</div>
          ))}
        </div>
        <pre ref={preRef} className="min-w-0 flex-1 !bg-transparent">
          {children}
        </pre>
      </div>
    </div>
  );
}
