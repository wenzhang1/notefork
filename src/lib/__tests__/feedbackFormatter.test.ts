import { describe, expect, it } from "vitest";
import type { Annotation } from "../../types/domain";
import {
  DEFAULT_FEEDBACK_TEMPLATE_EN,
  DEFAULT_FEEDBACK_TEMPLATE_ZH,
  formatFeedbackPrompt,
} from "../feedbackFormatter";

function makeAnnotation(overrides: Partial<Annotation>): Annotation {
  return {
    id: "a1",
    session_id: "s1",
    turn_id: "t1",
    quote: "default quote",
    prefix: "",
    suffix: "",
    start_offset: 0,
    end_offset: 13,
    body: "default comment",
    status: "draft",
    batch_id: null,
    created_at: "2026-12-22T01:00:00Z",
    sent_at: null,
    ...overrides,
  };
}

describe("formatFeedbackPrompt", () => {
  const turnIndexById: Record<string, number> = {
    t1: 1,
    t2: 2,
    t4: 4,
  };

  it("orders multi-turn comments by turn index asc, start_offset asc, then created_at asc", () => {
    const annotations: Annotation[] = [
      makeAnnotation({
        id: "a-t4-second",
        turn_id: "t4",
        quote: "async queue",
        start_offset: 60,
        end_offset: 71,
        body: "How are retries handled?",
        created_at: "2026-12-22T01:01:00Z",
      }),
      makeAnnotation({
        id: "a-t2",
        turn_id: "t2",
        quote: "7-day expiry",
        start_offset: 20,
        end_offset: 32,
        body: "Change to 24h",
        created_at: "2026-12-22T01:03:00Z",
      }),
      makeAnnotation({
        id: "a-t4-first-later",
        turn_id: "t4",
        quote: "use Redis",
        start_offset: 15,
        end_offset: 24,
        body: "Second comment same offset",
        created_at: "2026-12-22T01:02:00Z",
      }),
      makeAnnotation({
        id: "a-t4-first-earlier",
        turn_id: "t4",
        quote: "use Redis",
        start_offset: 15,
        end_offset: 24,
        body: "Use stateless JWT instead?",
        created_at: "2026-12-22T01:00:30Z",
      }),
    ];

    const out = formatFeedbackPrompt(
      annotations,
      turnIndexById,
      "Update plan only first",
      DEFAULT_FEEDBACK_TEMPLATE_EN,
      "en",
    );

    const posT2 = out.indexOf("7-day expiry");
    const posT4Earlier = out.indexOf("Use stateless JWT instead?");
    const posT4Later = out.indexOf("Second comment same offset");
    const posT4Second = out.indexOf("async queue");

    expect(posT2).toBeGreaterThan(-1);
    expect(posT2).toBeLessThan(posT4Earlier);
    expect(posT4Earlier).toBeLessThan(posT4Later);
    expect(posT4Later).toBeLessThan(posT4Second);
    expect(out).toContain("Turn #2");
    expect(out).toContain("Turn #4");
    expect(out).toContain("Update plan only first");
  });

  it("renders default ZH template cleanly", () => {
    const annotations: Annotation[] = [
      makeAnnotation({
        id: "a1",
        turn_id: "t4",
        quote: "use Redis sessions",
        body: "可以换成无状态 JWT 吗？",
      }),
    ];

    const out = formatFeedbackPrompt(
      annotations,
      turnIndexById,
      "先只更新方案",
      DEFAULT_FEEDBACK_TEMPLATE_ZH,
      "zh",
    );

    expect(out).toContain("请针对以下内联批注进行调整：");
    expect(out).toContain("第 4 轮");
    expect(out).toContain('> "use Redis sessions"');
    expect(out).toContain("可以换成无状态 JWT 吗？");
    expect(out).toContain("先只更新方案");
  });

  it("renders custom template with {{items}} and {{note}}, and omits note cleanly when blank", () => {
    const annotations: Annotation[] = [
      makeAnnotation({
        id: "a1",
        turn_id: "t1",
        quote: "token TTL",
        body: "Shorten TTL to 15m.",
      }),
    ];

    const customTemplate = "Review Items:\n{{items}}\n\nNote: {{note}}";

    const withNote = formatFeedbackPrompt(
      annotations,
      turnIndexById,
      "Keep backward compatibility.",
      customTemplate,
      "en",
    );
    expect(withNote).toBe(
      'Review Items:\n1. [Turn #1]\n> "token TTL"\nShorten TTL to 15m.\n\nNote: Keep backward compatibility.',
    );

    const withoutNote = formatFeedbackPrompt(
      annotations,
      turnIndexById,
      "   \n  ",
      customTemplate,
      "en",
    );
    expect(withoutNote).toBe(
      'Review Items:\n1. [Turn #1]\n> "token TTL"\nShorten TTL to 15m.',
    );
    expect(withoutNote).not.toContain("Note:");
    expect(withoutNote.endsWith("\n")).toBe(false);
  });

  it("omits note block cleanly in default templates and heading-style templates when extraNote is empty", () => {
    const annotations: Annotation[] = [
      makeAnnotation({
        id: "a1",
        turn_id: "t1",
        quote: "foo",
        body: "bar",
      }),
    ];

    const defaultWithoutNote = formatFeedbackPrompt(
      annotations,
      turnIndexById,
      "",
      DEFAULT_FEEDBACK_TEMPLATE_EN,
      "en",
    );
    expect(defaultWithoutNote).toBe(
      'Please address the following inline review comments:\n\n1. [Turn #1]\n> "foo"\nbar',
    );

    const headingTemplate = "Feedback:\n\n{{items}}\n\n### Additional Note\n{{note}}";
    const headingWithoutNote = formatFeedbackPrompt(
      annotations,
      turnIndexById,
      "",
      headingTemplate,
      "en",
    );
    expect(headingWithoutNote).toBe('Feedback:\n\n1. [Turn #1]\n> "foo"\nbar');
  });

  it("preserves literal $&, $$, and $1 sequences in quoted text, comment body, and extraNote", () => {
    const annotations: Annotation[] = [
      makeAnnotation({
        id: "a1",
        turn_id: "t1",
        quote: "replace(/x/, '$&') and awk '$1' and $$HOME",
        body: "Use $& safely without losing $$ or $1.",
      }),
    ];

    const out = formatFeedbackPrompt(
      annotations,
      turnIndexById,
      "Keep $&, $$, and $1 literal in extraNote.",
      DEFAULT_FEEDBACK_TEMPLATE_EN,
      "en",
    );

    expect(out).toBe(
      "Please address the following inline review comments:\n\n" +
        "1. [Turn #1]\n" +
        "> \"replace(/x/, '$&') and awk '$1' and $$HOME\"\n" +
        "Use $& safely without losing $$ or $1.\n\n" +
        "Note: Keep $&, $$, and $1 literal in extraNote.",
    );
  });
});
