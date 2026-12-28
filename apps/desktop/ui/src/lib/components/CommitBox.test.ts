import { fireEvent, render } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import CommitBox from "./CommitBox.svelte";

describe("CommitBox", () => {
  it("is disabled with nothing staged", async () => {
    const { getByRole, getByLabelText } = render(CommitBox, {
      stagedCount: 0,
      branch: "main",
      oncommit: vi.fn(),
    });
    await fireEvent.input(getByLabelText("Summary"), { target: { value: "fix: x" } });
    expect((getByRole("button", { name: /^Commit/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("uses the exact label for one file", () => {
    const { getByRole } = render(CommitBox, { stagedCount: 1, branch: "main", oncommit: vi.fn() });
    expect(getByRole("button", { name: "Commit 1 file to main" })).toBeTruthy();
  });

  it("uses the exact label for several files", () => {
    const { getByRole } = render(CommitBox, {
      stagedCount: 2,
      branch: "feature/hero-level",
      oncommit: vi.fn(),
    });
    expect(getByRole("button", { name: "Commit 2 files to feature/hero-level" }).querySelector("kbd")?.textContent).toBe("Ctrl Enter");
  });

  it("is disabled while the summary is empty", () => {
    const { getByRole } = render(CommitBox, { stagedCount: 2, branch: "main", oncommit: vi.fn() });
    expect((getByRole("button", { name: /^Commit/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("Ctrl+Enter commits summary and description", async () => {
    const oncommit = vi.fn().mockResolvedValue(true);
    const { getByLabelText } = render(CommitBox, { stagedCount: 2, branch: "main", oncommit });
    const summary = getByLabelText("Summary");
    await fireEvent.input(summary, { target: { value: "feat(level): hero door" } });
    await fireEvent.input(getByLabelText("Description"), { target: { value: "lighting pass" } });
    await fireEvent.keyDown(summary, { key: "Enter", ctrlKey: true });
    expect(oncommit).toHaveBeenCalledWith("feat(level): hero door\n\nlighting pass");
  });

  describe("Enter in Summary", () => {
    async function typed() {
      const oncommit = vi.fn().mockResolvedValue(true);
      const { getByLabelText } = render(CommitBox, { stagedCount: 2, branch: "main", oncommit });
      const summary = getByLabelText("Summary");
      summary.focus();
      await fireEvent.input(summary, { target: { value: "half a sen" } });
      return { oncommit, summary, description: getByLabelText("Description") };
    }

    it("goes to Description and commits nothing", async () => {
      const { oncommit, summary, description } = await typed();
      // A browser submits the form unless the key press was taken.
      expect(await fireEvent.keyDown(summary, { key: "Enter" })).toBe(false);
      expect(document.activeElement).toBe(description);
      expect(oncommit).not.toHaveBeenCalled();
    });

    it("only ends the word while an input method is composing it", async () => {
      const { oncommit, summary } = await typed();
      await fireEvent.keyDown(summary, { key: "Enter", isComposing: true });
      expect(document.activeElement).toBe(summary);
      expect(oncommit).not.toHaveBeenCalled();
    });
  });

  it("Ctrl+Enter does nothing with nothing staged", async () => {
    const oncommit = vi.fn();
    const { getByLabelText } = render(CommitBox, { stagedCount: 0, branch: "main", oncommit });
    const summary = getByLabelText("Summary");
    await fireEvent.input(summary, { target: { value: "x" } });
    await fireEvent.keyDown(summary, { key: "Enter", ctrlKey: true });
    expect(oncommit).not.toHaveBeenCalled();
  });

  it("clears the fields after a successful commit", async () => {
    const oncommit = vi.fn().mockResolvedValue(true);
    const { getByLabelText, getByRole } = render(CommitBox, {
      stagedCount: 1,
      branch: "main",
      oncommit,
    });
    const summary = getByLabelText("Summary") as HTMLInputElement;
    await fireEvent.input(summary, { target: { value: "fix: y" } });
    await fireEvent.click(getByRole("button", { name: /^Commit/ }));
    await vi.waitFor(() => expect(summary.value).toBe(""));
  });
});

describe("CommitBox with a dialog open", () => {
  it("Ctrl+Enter does not commit while a <dialog> is open", async () => {
    const oncommit = vi.fn().mockResolvedValue(true);
    const dialog = document.createElement("dialog");
    dialog.setAttribute("open", "");
    document.body.appendChild(dialog);
    try {
      const { getByLabelText } = render(CommitBox, { stagedCount: 2, branch: "main", oncommit });
      const summary = getByLabelText("Summary");
      await fireEvent.input(summary, { target: { value: "feat: x" } });
      await fireEvent.keyDown(dialog, { key: "Enter", ctrlKey: true });
      expect(oncommit).not.toHaveBeenCalled();
    } finally {
      dialog.remove();
    }
  });

  it("Ctrl+Enter already handled elsewhere is ignored", async () => {
    const oncommit = vi.fn().mockResolvedValue(true);
    const { getByLabelText } = render(CommitBox, { stagedCount: 2, branch: "main", oncommit });
    const summary = getByLabelText("Summary");
    await fireEvent.input(summary, { target: { value: "feat: x" } });
    const stop = (e: Event) => e.preventDefault();
    summary.addEventListener("keydown", stop);
    await fireEvent.keyDown(summary, { key: "Enter", ctrlKey: true });
    summary.removeEventListener("keydown", stop);
    expect(oncommit).not.toHaveBeenCalled();
  });

  it("both fields follow the direction of what is typed", () => {
    const { getByLabelText } = render(CommitBox, { stagedCount: 1, branch: "main", oncommit: vi.fn() });
    expect(getByLabelText("Summary").getAttribute("dir")).toBe("auto");
    expect(getByLabelText("Description").getAttribute("dir")).toBe("auto");
  });
});
