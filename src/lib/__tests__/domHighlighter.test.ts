import { describe, expect, it, vi } from "vitest";
import {
  applyDomHighlightRange,
  clearDomHighlights,
  collectDomTextSegments,
  createHighlightTracker,
} from "../domHighlighter";

describe("domHighlighter", () => {
  it("collects text segments across nested inline elements while skipping ignored anchor nodes", () => {
    const container = document.createElement("div");
    container.innerHTML =
      '<p>Hello <strong>bold</strong><span data-nf-ignore-anchor="true">IGNORED</span> world</p>';

    const segments = collectDomTextSegments(container);
    const fullText = segments.map((s) => s.node.data).join("");

    expect(fullText).toBe("Hello bold world");
    expect(segments[0]).toMatchObject({ start: 0, end: 6 });
    expect(segments[1]).toMatchObject({ start: 6, end: 10 });
    expect(segments[2]).toMatchObject({ start: 10, end: 16 });
  });

  it("applies highlight marks right-to-left, attaches badge, skips structural whitespace, and cleans up safely", () => {
    const tracker = createHighlightTracker();
    const container = document.createElement("div");
    container.innerHTML = "<ul>\n  <li>Alpha beta</li>\n  <li>Gamma delta</li>\n</ul>";

    const onSelect = vi.fn();
    const text = collectDomTextSegments(container)
      .map((s) => s.node.data)
      .join("");
    const start = text.indexOf("beta");
    const end = text.indexOf("Gamma") + "Gamma".length;

    const firstMark = applyDomHighlightRange(
      container,
      start,
      end,
      "ann-1",
      2,
      "draft",
      true,
      onSelect,
      tracker,
    );

    expect(firstMark).not.toBeNull();
    const marks = container.querySelectorAll('mark[data-nf-mark="ann-1"]');
    expect(marks.length).toBe(2);
    expect(marks[0].textContent).toBe("beta");
    expect(marks[1].textContent).toBe("Gamma");
    expect(marks[0].className).toContain("nf-highlight-active");

    const badge = container.querySelector('sup[data-nf-badge="ann-1"]');
    expect(badge?.textContent).toBe("2");
    (badge as HTMLElement).click();
    expect(onSelect).toHaveBeenCalledWith("ann-1");

    // Mutate container with an async sibling element before clearing — must not throw or call normalize().
    const asyncImg = document.createElement("img");
    container.appendChild(asyncImg);

    clearDomHighlights(container, tracker);
    expect(container.querySelectorAll("mark[data-nf-mark]").length).toBe(0);
    expect(container.querySelectorAll("sup[data-nf-badge]").length).toBe(0);
    expect(container.querySelector("li")?.childNodes.length).toBe(1);
    expect(container.querySelector("li")?.textContent).toBe("Alpha beta");
  });

  it("renders pending highlights without badges or click listeners", () => {
    const tracker = createHighlightTracker();
    const container = document.createElement("div");
    container.innerHTML = "<p>Select this snippet</p>";

    const onSelect = vi.fn();
    const mark = applyDomHighlightRange(
      container,
      7,
      11,
      "pending",
      null,
      "pending",
      false,
      onSelect,
      tracker,
    );

    expect(mark?.textContent).toBe("this");
    expect(mark?.getAttribute("data-nf-status")).toBe("pending");
    expect(container.querySelector("sup[data-nf-badge]")).toBeNull();
    mark?.click();
    expect(onSelect).not.toHaveBeenCalled();
  });
});
