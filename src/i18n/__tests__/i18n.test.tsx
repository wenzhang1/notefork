import { describe, expect, it } from "vitest";
import { act, render, renderHook, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { I18nProvider, useI18n } from "../index";
import { en } from "../en";
import { zh } from "../zh";

function TestHarness() {
  const { lang, setLang, t } = useI18n();
  return (
    <div>
      <span data-testid="lang">{lang}</span>
      <span data-testid="badge">{t("turn.ctxBadge", { ctx: "48k", cache: 92 })}</span>
      <span data-testid="send">{t("draft.sendTo", { app: "Ghostty" })}</span>
      <button onClick={() => setLang(lang === "en" ? "zh" : "en")}>toggle</button>
    </div>
  );
}

describe("i18n", () => {
  it("defaults to English, switches to Chinese, and interpolates variables", async () => {
    const user = userEvent.setup();
    render(
      <I18nProvider>
        <TestHarness />
      </I18nProvider>,
    );

    expect(screen.getByTestId("lang")).toHaveTextContent("en");
    expect(screen.getByTestId("badge")).toHaveTextContent("48k ctx · 92% cache");
    expect(screen.getByTestId("send")).toHaveTextContent("Send to Ghostty");

    await user.click(screen.getByRole("button", { name: "toggle" }));

    expect(screen.getByTestId("lang")).toHaveTextContent("zh");
    expect(screen.getByTestId("badge")).toHaveTextContent("48k 上下文 · 92% 缓存");
    expect(screen.getByTestId("send")).toHaveTextContent("发送到 Ghostty");
  });

  it("supports useI18n standalone without provider and updates state", () => {
    const { result } = renderHook(() => useI18n());
    expect(result.current.lang).toBe("en");
    expect(result.current.t("turn.ctxBadge", { ctx: "12k", cache: 80 })).toBe(
      "12k ctx · 80% cache",
    );

    act(() => {
      result.current.setLang("zh");
    });

    expect(result.current.lang).toBe("zh");
    expect(result.current.t("turn.ctxBadge", { ctx: "12k", cache: 80 })).toBe(
      "12k 上下文 · 80% 缓存",
    );
  });

  it("has identical key sets in en.ts and zh.ts with matching placeholders", () => {
    const enKeys = Object.keys(en).sort();
    const zhKeys = Object.keys(zh).sort();
    expect(zhKeys).toEqual(enKeys);

    const extractPlaceholders = (s: string) =>
      Array.from(s.matchAll(/\{([a-zA-Z0-9_]+)\}/g))
        .map((m) => m[1])
        .sort();

    for (const key of enKeys as Array<keyof typeof en>) {
      expect(en[key].trim().length).toBeGreaterThan(0);
      expect(zh[key].trim().length).toBeGreaterThan(0);
      expect(extractPlaceholders(zh[key])).toEqual(extractPlaceholders(en[key]));
    }
  });
});
