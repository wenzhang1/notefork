import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "../../i18n";
import { tauriApi } from "../../lib/tauriApi";
import { CommentPopover } from "../CommentPopover";

vi.mock("../../lib/tauriApi", () => ({
  tauriApi: {
    copyToClipboard: vi.fn().mockResolvedValue(undefined),
  },
}));

const mockCopyToClipboard = vi.mocked(tauriApi.copyToClipboard);

function renderPopover(props?: Partial<React.ComponentProps<typeof CommentPopover>>) {
  return render(
    <I18nProvider initialLang="en">
      <CommentPopover
        mode="add"
        quote="Switch to SQLite for safe concurrent writes"
        position={{ top: 100, left: 120 }}
        onSave={vi.fn()}
        onCancel={vi.fn()}
        {...props}
      />
    </I18nProvider>,
  );
}

describe("CommentPopover copy selected text", () => {
  beforeEach(() => {
    mockCopyToClipboard.mockClear();
    mockCopyToClipboard.mockResolvedValue(undefined);
  });

  it("copies the selected quote when clicking the Copy button and shows Copied feedback", async () => {
    renderPopover();
    const copyBtn = screen.getByTestId("popover-copy-quote");
    expect(copyBtn).toHaveTextContent("Copy");

    fireEvent.click(copyBtn);

    await waitFor(() => {
      expect(mockCopyToClipboard).toHaveBeenCalledWith(
        "Switch to SQLite for safe concurrent writes",
      );
      expect(copyBtn).toHaveTextContent("Copied");
    });
  });

  it("copies the selected quote on Cmd+C when textarea has no inner selection", async () => {
    renderPopover();
    const textarea = screen.getByPlaceholderText("Write your inline review comment...");
    expect(document.activeElement).toBe(textarea);

    fireEvent.keyDown(textarea, { key: "c", metaKey: true });

    await waitFor(() => {
      expect(mockCopyToClipboard).toHaveBeenCalledWith(
        "Switch to SQLite for safe concurrent writes",
      );
      expect(screen.getByTestId("popover-copy-quote")).toHaveTextContent("Copied");
    });
  });

  it("does not intercept Cmd+C when the user has selected text inside the comment textarea", () => {
    renderPopover({ initialBody: "Please refactor this helper" });
    const textarea = screen.getByPlaceholderText(
      "Write your inline review comment...",
    ) as HTMLTextAreaElement;
    textarea.focus();
    textarea.setSelectionRange(7, 15); // "refactor"

    fireEvent.keyDown(textarea, { key: "c", metaKey: true });

    expect(mockCopyToClipboard).not.toHaveBeenCalled();
  });
});
