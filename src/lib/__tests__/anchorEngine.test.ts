import { describe, expect, it } from "vitest";
import {
  captureTextAnchor,
  getAnchorableTextContent,
  resolveAnchorRange,
} from "../anchorEngine";

describe("anchorEngine", () => {
  it("disambiguates repeated identical substrings using prefix, suffix, and start_offset (Review Focus #2)", () => {
    const text = "First use Redis here. Later use Redis again.";
    const secondStart = text.indexOf("use Redis", 16); // 28
    expect(secondStart).toBe(28);

    const anchor = {
      quote: "use Redis",
      prefix: "Later ",
      suffix: " again.",
      start_offset: 28,
      end_offset: 37,
    };

    expect(resolveAnchorRange(text, anchor)).toEqual({ start: 28, end: 37 });

    // Shifted +5 chars earlier in the text
    const shiftedPlus5 = "Hey! First use Redis here. Later use Redis again.";
    expect(resolveAnchorRange(shiftedPlus5, anchor)).toEqual({ start: 33, end: 42 });

    // Shifted -6 chars ("First " removed)
    const shiftedMinus6 = "use Redis here. Later use Redis again.";
    expect(resolveAnchorRange(shiftedMinus6, anchor)).toEqual({ start: 22, end: 31 });
  });

  it("handles identical prefix and suffix by preferring proximity to start_offset", () => {
    const text = "prefix use Redis suffix and prefix use Redis suffix";
    const secondStart = text.lastIndexOf("use Redis");
    const anchor = {
      quote: "use Redis",
      prefix: "prefix ",
      suffix: " suffix",
      start_offset: secondStart + 3, // shifted slightly
      end_offset: secondStart + 12,
    };

    expect(resolveAnchorRange(text, anchor)).toEqual({
      start: secondStart,
      end: secondStart + "use Redis".length,
    });
  });

  it("returns null when quote cannot be found or is empty", () => {
    expect(
      resolveAnchorRange("Hello world", {
        quote: "missing phrase",
        prefix: "",
        suffix: "",
        start_offset: 0,
        end_offset: 5,
      }),
    ).toBeNull();

    expect(
      resolveAnchorRange("Hello world", {
        quote: "",
        prefix: "",
        suffix: "",
        start_offset: 0,
        end_offset: 0,
      }),
    ).toBeNull();
  });

  it("captures TextAnchor from a DOM Range across inline elements and resolves back to the 2nd occurrence", () => {
    const container = document.createElement("div");
    container.innerHTML =
      "<p>First <code>use Redis</code> here.</p><p>Later <strong>use Redis</strong> again.</p>";
    document.body.appendChild(container);

    try {
      const strongText = container.querySelector("strong")!.firstChild!;
      const range = document.createRange();
      range.setStart(strongText, 0);
      range.setEnd(strongText, "use Redis".length);

      const anchor = captureTextAnchor(container, range, "turn-4");
      expect(anchor).not.toBeNull();
      expect(anchor!.turn_id).toBe("turn-4");
      expect(anchor!.quote).toBe("use Redis");
      expect(anchor!.prefix).toContain("Later ");
      expect(anchor!.suffix).toContain(" again.");
      expect(anchor!.start_offset).toBe(27);
      expect(anchor!.end_offset).toBe(36);

      const resolved = resolveAnchorRange(container.textContent ?? "", anchor!);
      expect(resolved).toEqual({ start: 27, end: 36 });
    } finally {
      container.remove();
    }
  });

  it("excludes ignored UI chrome buttons and highlight badges from anchor offsets", () => {
    const container = document.createElement("div");
    container.innerHTML =
      '<div data-nf-ignore-anchor="true"><button type="button">Copy</button></div>' +
      '<p>Hello <mark>world</mark><sup class="nf-highlight-badge">₁</sup> again.</p>';
    document.body.appendChild(container);

    try {
      expect(getAnchorableTextContent(container)).toBe("Hello world again.");
      const targetText = container.querySelector("p")!.lastChild!; // " again."
      const range = document.createRange();
      range.setStart(targetText, 1);
      range.setEnd(targetText, 6); // "again"

      const anchor = captureTextAnchor(container, range, "turn-1");
      expect(anchor).not.toBeNull();
      expect(anchor!.quote).toBe("again");
      expect(anchor!.start_offset).toBe(12);
      expect(anchor!.end_offset).toBe(17);
      expect(anchor!.prefix).toBe("Hello world ");
    } finally {
      container.remove();
    }
  });
});
