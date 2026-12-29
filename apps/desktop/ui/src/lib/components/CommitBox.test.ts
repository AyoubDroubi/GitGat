import { fireEvent, render } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import { closeMenu } from "../menu";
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
  it("keeps what is typed while the commit runs", async () => {
    let end!: (ok: boolean) => void;
    const oncommit = vi.fn(() => new Promise<boolean>((r) => (end = r)));
    const { getByLabelText } = render(CommitBox, { stagedCount: 1, branch: "main", oncommit });
    const summary = getByLabelText("Summary") as HTMLInputElement;
    await fireEvent.input(summary, { target: { value: "first" } });
    await fireEvent.keyDown(summary, { key: "Enter", ctrlKey: true });
    await fireEvent.input(summary, { target: { value: "the next one" } });
    end(true);
    await new Promise((r) => setTimeout(r));
    expect(summary.value).toBe("the next one");
  });

  it("Ctrl+Enter from outside the box asks for the summary when there is none", async () => {
    const oncommit = vi.fn();
    const { getByLabelText } = render(CommitBox, { stagedCount: 2, branch: "main", oncommit });
    expect(document.activeElement).toBe(document.body);
    await fireEvent.keyDown(document.body, { key: "Enter", ctrlKey: true });
    expect(document.activeElement).toBe(getByLabelText("Summary"));
    expect(oncommit).not.toHaveBeenCalled();
  });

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

describe("CommitBox help", () => {
  const help = {
    name: "Ayoub",
    email: "a@example.com",
    messages: ["feat: door\n\nBoth sides.", "إضافة صوت"],
    template: "Why:",
  };
  const box = (props = {}) => {
    const oncommit = vi.fn().mockResolvedValue(true);
    const view = render(CommitBox, { stagedCount: 1, branch: "main", oncommit, help, ...props });
    const summary = view.getByLabelText("Summary") as HTMLInputElement;
    const description = view.getByLabelText("Description") as HTMLTextAreaElement;
    return { ...view, oncommit, summary, description };
  };
  afterEach(() => closeMenu(false));

  it("counts a long summary and never blocks it", async () => {
    const { summary, queryByText, getByText, getByRole } = box();
    await fireEvent.input(summary, { target: { value: "x".repeat(59) } });
    expect(queryByText("59")).toBeNull();
    await fireEvent.input(summary, { target: { value: "x".repeat(72) } });
    expect(getByText("72").classList.contains("over")).toBe(false);
    await fireEvent.input(summary, { target: { value: "x".repeat(80) } });
    expect(getByText("80 · shorter than 73 reads better in lists").classList.contains("over")).toBe(true);
    expect((getByRole("button", { name: /^Commit/ }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("says why the button is off, and who commits when it is on", async () => {
    const { summary, getByText, rerender } = box({ stagedCount: 0 });
    expect(getByText("Stage at least one file.")).toBeTruthy();
    await rerender({ stagedCount: 1 });
    expect(getByText("Write a summary.")).toBeTruthy();
    await fireEvent.input(summary, { target: { value: "x" } });
    expect(getByText("Ayoub").closest(".hint")?.getAttribute("title")).toBe("a@example.com");
  });

  it("Tab takes the suggestion only while the summary is empty", async () => {
    const { summary, queryByText } = box({ suggestion: "Update BP_Door" });
    expect(await fireEvent.keyDown(summary, { key: "Tab", shiftKey: true })).toBe(true);
    expect(await fireEvent.keyDown(summary, { key: "Tab" })).toBe(false);
    expect(summary.value).toBe("Update BP_Door");
    expect(queryByText(/Tab takes/)).toBeNull();
    expect(await fireEvent.keyDown(summary, { key: "Tab" })).toBe(true);
  });

  it("Up in an empty summary offers the last messages and the template", async () => {
    const { summary, description } = box();
    await fireEvent.keyDown(summary, { key: "ArrowUp" });
    const items = () => [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')];
    expect(items().map((i) => i.textContent?.trim())).toEqual(["feat: door", "إضافة صوت", "Use the template of this repository"]);
    await fireEvent.click(items()[0]);
    await vi.waitFor(() => expect(summary.value).toBe("feat: door"));
    expect(description.value).toBe("Both sides.");
    await fireEvent.keyDown(summary, { key: "ArrowUp" });
    expect(items()).toHaveLength(0);
  });

  it("puts the first of several pasted lines into the summary and the rest below", async () => {
    const { summary, description } = box();
    const paste = (text: string) => fireEvent.paste(summary, { clipboardData: { getData: () => text } });
    expect(await paste("one line")).toBe(true);
    expect(await paste("feat: door\r\n\r\nBoth sides.\r\n")).toBe(false);
    expect([summary.value, description.value]).toEqual(["feat: door", "Both sides."]);
  });

  it("asks who is committing before git refuses", async () => {
    const onidentity = vi.fn().mockResolvedValue(true);
    const { summary, oncommit, getByLabelText, getByRole } = box({ help: { ...help, name: null }, onidentity });
    await fireEvent.input(summary, { target: { value: "x" } });
    await fireEvent.keyDown(summary, { key: "Enter", ctrlKey: true });
    expect(oncommit).not.toHaveBeenCalled();
    expect((getByRole("button", { name: /^Commit/ }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.input(getByLabelText("Name"), { target: { value: "أيوب" } });
    await fireEvent.click(getByRole("button", { name: "Save for this repository" }));
    expect(onidentity).toHaveBeenCalledWith("أيوب", "a@example.com");
  });

  describe("file names after @", () => {
    const paths = ["Content/Blueprints/BP_HeroDoor.uasset", "Content/Blueprints/AI/BP_Enemy_Archer.uasset", "Config/.editorconfig"];
    async function type(field: HTMLInputElement | HTMLTextAreaElement, value: string) {
      field.focus();
      field.value = value;
      field.setSelectionRange(value.length, value.length);
      await fireEvent.input(field);
    }

    it("Tab puts the name in, in the summary and in the description", async () => {
      const { getByLabelText, getAllByRole, queryByRole } = render(CommitBox, { stagedCount: 1, branch: "main", oncommit: () => true, paths });
      const summary = getByLabelText("Summary") as HTMLInputElement;
      await type(summary, "إصلاح باب البطل في @bp");
      expect(getAllByRole("option").map((o) => o.querySelector("bdi")?.textContent)).toEqual(["BP_HeroDoor", "BP_Enemy_Archer"]);
      await fireEvent.keyDown(summary, { key: "ArrowDown" });
      await fireEvent.keyDown(summary, { key: "Tab" });
      expect(summary.value).toBe("إصلاح باب البطل في BP_Enemy_Archer");
      expect(queryByRole("option")).toBeNull();

      const description = getByLabelText("Description") as HTMLTextAreaElement;
      await type(description, "See @door");
      await fireEvent.keyDown(description, { key: "Enter" });
      expect(description.value).toBe("See BP_HeroDoor");
    });

    it("leaves e-mail addresses and unknown names alone, and Escape closes the list", async () => {
      const { getByLabelText, queryByRole } = render(CommitBox, { stagedCount: 1, branch: "main", oncommit: () => true, paths });
      const summary = getByLabelText("Summary") as HTMLInputElement;
      for (const text of ["ask sara@bp", "@nothing", "BP_"]) {
        await type(summary, text);
        expect(queryByRole("option")).toBeNull();
      }
      await type(summary, "@BP");
      await fireEvent.keyDown(summary, { key: "Escape" });
      await fireEvent.keyUp(summary, { key: "Escape" });
      expect(queryByRole("option")).toBeNull();
    });
  });
});
