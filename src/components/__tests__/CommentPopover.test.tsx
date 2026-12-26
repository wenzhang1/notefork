import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { I18nProvider } from "../../i18n";
import { CommentPopover } from "../CommentPopover";

function renderPopover(props?: Partial<React.ComponentProps<typeof CommentPopover>>) {
  return render(
    <I18nProvider initialLang="en">
      <CommentPopover
        mode="add"
        quote="Switch to SQLite for concurrent writes"
        position={{ top: 100, left: 120 }}
        onSave={vi.fn()}
        onCancel={vi.fn()}
        {...props}
      />
    </I18nProvider>,
  );
}

describe("CommentPopover dragging", () => {
  it("releases drag when mouseup fires inside the popover drag handle", () => {
    renderPopover();
    const dialog = screen.getByRole("dialog", { name: "Add Comment" });
    const dragHandle = screen.getByTestId("comment-popover-drag-handle");

    const initialLeft = Number.parseFloat(dialog.style.left);
    const initialTop = Number.parseFloat(dialog.style.top);

    // Press on the drag handle and move the popover
    fireEvent.mouseDown(dragHandle, { button: 0, clientX: 200, clientY: 150 });
    fireEvent.mouseMove(window, { clientX: 260, clientY: 190 });
    expect(Number.parseFloat(dialog.style.left)).toBe(initialLeft + 60);
    expect(Number.parseFloat(dialog.style.top)).toBe(initialTop + 40);

    // Release mouse button directly on the drag handle (inside the popover)
    fireEvent.mouseUp(dragHandle, { button: 0, clientX: 260, clientY: 190 });

    // Further mouse movement must NOT keep moving the popover
    fireEvent.mouseMove(window, { clientX: 400, clientY: 300 });
    expect(Number.parseFloat(dialog.style.left)).toBe(initialLeft + 60);
    expect(Number.parseFloat(dialog.style.top)).toBe(initialTop + 40);
  });

  it("releases drag when the window loses focus mid-drag", () => {
    renderPopover();
    const dialog = screen.getByRole("dialog", { name: "Add Comment" });
    const dragHandle = screen.getByTestId("comment-popover-drag-handle");

    const initialLeft = Number.parseFloat(dialog.style.left);
    const initialTop = Number.parseFloat(dialog.style.top);

    fireEvent.mouseDown(dragHandle, { button: 0, clientX: 200, clientY: 150 });
    fireEvent.mouseMove(window, { clientX: 240, clientY: 180 });
    expect(Number.parseFloat(dialog.style.left)).toBe(initialLeft + 40);
    expect(Number.parseFloat(dialog.style.top)).toBe(initialTop + 30);

    fireEvent.blur(window);

    fireEvent.mouseMove(window, { clientX: 350, clientY: 260 });
    expect(Number.parseFloat(dialog.style.left)).toBe(initialLeft + 40);
    expect(Number.parseFloat(dialog.style.top)).toBe(initialTop + 30);
  });
});
