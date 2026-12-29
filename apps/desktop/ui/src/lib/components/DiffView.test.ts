import { fireEvent, render } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DiffLine, FileDiff } from "../types";
import { view } from "../view.svelte";
import DiffView, { type LineWork } from "./DiffView.svelte";

const textDiff: FileDiff = {
  path: "Config/DefaultEngine.ini",
  kind: {
    type: "text",
    truncated: false,
    hunks: [
      {
        header: "@@ -12,3 +12,4 @@ [/Script/Engine.RendererSettings]",
        oldStart: 12,
        newStart: 12,
        lines: [
          { kind: "context", oldNo: 12, newNo: 12, text: "r.DefaultFeature.AutoExposure=False" },
          { kind: "deleted", oldNo: 13, newNo: null, text: "r.Lumen.HardwareRayTracing=False" },
          { kind: "added", oldNo: null, newNo: 13, text: "r.Lumen.HardwareRayTracing=True" },
          { kind: "added", oldNo: null, newNo: 14, text: "r.Lumen.TraceMeshSDFs=1" },
        ],
      },
    ],
  },
};

describe("Spaces left out", () => {
  afterEach(() => view.reset());

  it("asks again, and gives no work on single lines meanwhile", async () => {
    const onspaces = vi.fn();
    const lineWork: LineWork = { staged: false, disabled: false, run: vi.fn() };
    const { getByRole, queryAllByRole, rerender, getByText } = render(DiffView, { diff: textDiff, lineWork, onspaces });
    expect(queryAllByRole("button", { name: /^Stage/ }).length).toBeGreaterThan(0);
    await fireEvent.click(getByRole("button", { name: "Ignore spaces" }));
    expect(onspaces).toHaveBeenCalledTimes(1);
    expect(view.ignoreSpaces).toBe(true);
    expect(queryAllByRole("button", { name: /^Stage/ })).toHaveLength(0);

    // Nothing else changed: the way back stays.
    await rerender({ diff: { path: "a.ini", kind: { type: "text", truncated: false, hunks: [] } } });
    expect(getByText(/No changes other than spaces\./)).toBeTruthy();
    await fireEvent.click(getByRole("button", { name: "Ignore spaces" }));
    expect(view.ignoreSpaces).toBe(false);
  });
});

describe("The bar over the lines", () => {
  const line = (kind: DiffLine["kind"], no: number, text: string): DiffLine => ({
    kind,
    oldNo: kind === "added" ? null : no,
    newNo: kind === "deleted" ? null : no,
    text,
  });
  const two: FileDiff = {
    path: "a.ini",
    kind: {
      type: "text",
      truncated: false,
      hunks: [
        {
          header: "@@ -1,5 +1,5 @@",
          oldStart: 1,
          newStart: 1,
          lines: [line("deleted", 1, "old"), line("added", 1, "first"), line("added", 2, "  second"), line("context", 3, "same"), line("deleted", 4, "gone")],
        },
      ],
    },
  };

  it("goes from change to change, with buttons and with F7", async () => {
    const { container, getByRole, getByText } = render(DiffView, { diff: two });
    expect(getByText("Change 1 of 2")).toBeTruthy();
    expect(container.querySelector(".here")).toBeNull();
    expect((getByRole("button", { name: "Previous" }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.click(getByRole("button", { name: "Next" }));
    expect(getByText("Change 2 of 2")).toBeTruthy();
    expect(container.querySelector(".here")?.textContent).toContain("gone");
    expect((getByRole("button", { name: "Next" }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.keyDown(getByRole("region", { name: "Diff lines" }), { key: "F7", shiftKey: true });
    expect(getByText("Change 1 of 2")).toBeTruthy();
  });

  it("copies the new lines of the change, or the deleted ones, without numbers and signs", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    const { getByRole } = render(DiffView, { diff: two });
    await fireEvent.click(getByRole("button", { name: "Copy" }));
    expect(writeText).toHaveBeenLastCalledWith("first\n  second");
    await fireEvent.click(getByRole("button", { name: "Next" }));
    await fireEvent.keyDown(getByRole("region", { name: "Diff lines" }), { key: "c", code: "KeyC", ctrlKey: true });
    expect(writeText).toHaveBeenLastCalledWith("gone");
    vi.unstubAllGlobals();
  });

  it("wraps long lines, in both layouts and in the next file too", async () => {
    const first = render(DiffView, { diff: two });
    await fireEvent.click(first.getByRole("button", { name: "Wrap lines" }));
    expect(first.container.querySelectorAll(".wrapped .line")).toHaveLength(5);
    await fireEvent.click(first.getByRole("button", { name: "Split" }));
    expect(first.container.querySelectorAll(".wrapped .pair")).toHaveLength(4);
    first.unmount();
    const next = render(DiffView, { diff: textDiff });
    const wrap = next.getByRole("button", { name: "Wrap lines" });
    expect(wrap.getAttribute("aria-pressed")).toBe("true");
    await fireEvent.click(wrap);
    expect(next.container.querySelector(".wrapped")).toBeNull();
  });
});

describe("DiffView", () => {
  it("shows the path inside <bdi> in the header", () => {
    const { container } = render(DiffView, {
      diff: { ...textDiff, path: "Docs/Levels/مستوى_الكهف.md" },
    });
    const bdi = container.querySelector("header bdi");
    expect(bdi?.textContent).toBe("Docs/Levels/مستوى_الكهف.md");
  });

  it("renders unified lines with numbers and added/deleted marks", () => {
    const { container, getByText } = render(DiffView, { diff: textDiff });
    expect(getByText("@@ -12,3 +12,4 @@ [/Script/Engine.RendererSettings]")).toBeTruthy();
    expect(container.querySelectorAll(".line.added")).toHaveLength(2);
    expect(container.querySelectorAll(".line.deleted")).toHaveLength(1);
    const del = container.querySelector(".line.deleted");
    expect(del?.querySelector(".old")?.textContent).toBe("13");
  });

  it("switches to split view with deleted left and added right", async () => {
    const { container, getByRole } = render(DiffView, { diff: textDiff });
    await fireEvent.click(getByRole("button", { name: "Split" }));
    expect(getByRole("button", { name: "Split" }).getAttribute("aria-pressed")).toBe("true");
    const pair = container.querySelector(".pair.changed");
    expect(pair?.querySelector(".left")?.textContent).toContain("HardwareRayTracing=False");
    expect(pair?.querySelector(".right")?.textContent).toContain("HardwareRayTracing=True");
  });

  it("marks a binary file with sizes and the Git LFS tag", () => {
    const { container, getByText } = render(DiffView, {
      diff: {
        path: "Content/Maps/L_HeroLevel.umap",
        kind: { type: "binary", oldSize: 50_436_096, newSize: 50_960_384, isLfs: true },
      },
    });
    expect(container.querySelector(".binary-card")).not.toBeNull();
    expect(getByText("Binary file")).toBeTruthy();
    expect(getByText("Git LFS")).toBeTruthy();
    expect(container.textContent).toContain("48.1 MB");
    expect(container.textContent).toContain("48.6 MB");
  });

  it("binary without LFS has no LFS tag", () => {
    const { queryByText } = render(DiffView, {
      diff: { path: "a.bin", kind: { type: "binary", oldSize: null, newSize: 2048, isLfs: false } },
    });
    expect(queryByText("Git LFS")).toBeNull();
  });

  it("shows the truncation notice and asks for the full diff", async () => {
    const onshowfull = vi.fn();
    const { getByRole, container } = render(DiffView, {
      diff: { ...textDiff, kind: { ...textDiff.kind, truncated: true } as FileDiff["kind"] },
      onshowfull,
    });
    expect(container.querySelector(".truncated")).not.toBeNull();
    await fireEvent.click(getByRole("button", { name: "Show full diff" }));
    expect(onshowfull).toHaveBeenCalledTimes(1);
  });

  it("no truncation notice for a complete diff", () => {
    const { queryByRole } = render(DiffView, { diff: textDiff });
    expect(queryByRole("button", { name: "Show full diff" })).toBeNull();
  });
});

describe("DiffView focus", () => {
  it("focusBody focuses the binary card when there are no lines, with a focus ring", () => {
    const { component, container } = render(DiffView, {
      diff: { path: "a.uasset", kind: { type: "binary", oldSize: 1, newSize: 2, isLfs: true } },
    });
    (component as unknown as { focusBody(): void }).focusBody();
    expect(document.activeElement).toBe(container.querySelector(".binary-card"));
  });

  it("focusBody focuses the line list when there are lines", () => {
    const { component, container } = render(DiffView, { diff: textDiff });
    (component as unknown as { focusBody(): void }).focusBody();
    expect(document.activeElement).toBe(container.querySelector("[aria-label='Diff lines']"));
  });
});

describe("DiffView, single lines", () => {
  const kind = textDiff.kind as Extract<FileDiff["kind"], { type: "text" }>;
  const second = {
    header: "@@ -30,1 +31,1 @@",
    oldStart: 30,
    newStart: 31,
    lines: [
      { kind: "deleted" as const, oldNo: 30, newNo: null, text: "a" },
      { kind: "added" as const, oldNo: null, newNo: 31, text: "b" },
    ],
  };
  const show = (work: Partial<LineWork> = {}, truncated = false) => {
    const run = vi.fn();
    const view = render(DiffView, {
      diff: { ...textDiff, kind: { ...kind, truncated, hunks: [...kind.hunks, second] } },
      lineWork: { staged: false, disabled: false, run, ...work },
    });
    return { ...view, run, lines: view.getByRole("region", { name: "Diff lines" }) };
  };
  const texts = (run: ReturnType<typeof vi.fn>) => run.mock.calls.map(([to, lines, what]) => [to, lines.map((l: DiffLine) => l.text), what]);

  it("stages one block, and asks for no line of the others", async () => {
    const { run, getAllByRole } = show();
    await fireEvent.click(getAllByRole("button", { name: "Stage block" })[1]);
    expect(texts(run)).toEqual([["stage", ["a", "b"], "block"]]);
  });

  it("chooses lines by their number, and with Shift all between", async () => {
    const { run, getByRole } = show();
    await fireEvent.click(getByRole("button", { name: "Choose deleted line 13" }));
    await fireEvent.click(getByRole("button", { name: "Choose added line 14" }), { shiftKey: true });
    await fireEvent.click(getByRole("button", { name: "Choose added line 13" }));
    await fireEvent.click(getByRole("button", { name: "Discard 2 lines…" }));
    expect(texts(run)).toEqual([
      ["discard", ["r.Lumen.HardwareRayTracing=False", "r.Lumen.TraceMeshSDFs=1"], "2 lines"],
    ]);
  });

  it("works with the keys", async () => {
    const { run, lines } = show();
    const press = (key: string) => fireEvent.keyDown(lines, { key });
    await press("ArrowDown");
    await press("ArrowDown");
    await press("s");
    await press("ArrowUp");
    await press("Enter");
    await press("ArrowDown");
    await press(" ");
    // Out of the lines, but not out of the diff.
    expect(await press("Escape")).toBe(false);
    expect(await press("Escape")).toBe(true);
    await press("s");
    expect(texts(run)).toEqual([
      ["stage", ["a", "b"], "block"],
      ["stage", ["r.Lumen.HardwareRayTracing=True"], "1 line"],
    ]);
  });

  it("only unstages on the staged side", () => {
    const { queryByRole, getAllByRole } = show({ staged: true });
    expect(getAllByRole("button", { name: "Unstage block" })).toHaveLength(2);
    expect(queryByRole("button", { name: /Discard/ })).toBeNull();
  });

  it("offers nothing for a block that was cut, nor for a file that goes as a whole", async () => {
    const { getAllByRole, rerender, queryByRole } = show({}, true);
    expect(getAllByRole("button", { name: "Stage block" })).toHaveLength(1);
    await rerender({ lineWork: null });
    expect(queryByRole("button", { name: /^(Stage|Choose)/ })).toBeNull();
  });
});

describe("Finding words in the diff, and the words that changed", () => {
  const l = (kind: DiffLine["kind"], no: number, text: string): DiffLine => ({
    kind,
    oldNo: kind === "added" ? null : no,
    newNo: kind === "deleted" ? null : no,
    text,
  });
  const of = (truncated: boolean): FileDiff => ({
    path: "Config/DefaultEngine.ini",
    kind: {
      type: "text",
      truncated,
      hunks: [
        {
          header: "@@ -1,3 +1,3 @@",
          oldStart: 1,
          newStart: 1,
          lines: [l("context", 1, "[Lumen]"), l("deleted", 2, "r.Lumen.Trace=False"), l("added", 2, "r.Lumen.Trace=True"), l("context", 3, "r.Other=1")],
        },
      ],
    },
  });

  it("goes round all places, and Esc gives the focus back", async () => {
    const outside = vi.fn();
    window.addEventListener("keydown", outside);
    const { container, getByRole, getByLabelText, queryByLabelText, rerender } = render(DiffView, { diff: of(false) });
    const body = getByRole("group", { name: "The changes of the file" });
    expect(queryByLabelText("Find in this file")).toBeNull();
    await fireEvent.keyDown(body, { key: "f", code: "KeyF", ctrlKey: true });
    // The filter of the screen is not meant.
    expect(outside).not.toHaveBeenCalled();
    window.removeEventListener("keydown", outside);
    const field = getByLabelText("Find in this file");
    await vi.waitFor(() => expect(document.activeElement).toBe(field));
    await fireEvent.input(field, { target: { value: "lumen" } });
    const status = () => getByRole("status").textContent;
    expect(status()).toBe("1 of 3");
    expect(container.querySelectorAll("mark")).toHaveLength(3);
    await fireEvent.keyDown(field, { key: "Enter", shiftKey: true });
    expect(status()).toBe("3 of 3");
    expect(container.querySelector("mark.now")!.closest(".line")!.classList.contains("added")).toBe(true);
    await fireEvent.keyDown(field, { key: "Enter" });
    expect(status()).toBe("1 of 3");
    await fireEvent.input(field, { target: { value: "nowhere" } });
    expect(status()).toBe("Not found");
    await rerender({ diff: of(true) });
    expect(container.querySelector(".find-bar [role=status]")!.textContent).toBe("Not found in the lines shown");
    await fireEvent.keyDown(field, { key: "Escape" });
    expect(queryByLabelText("Find in this file")).toBeNull();
    expect(container.contains(document.activeElement)).toBe(true);
    expect(container.querySelectorAll("mark")).toHaveLength(0);
  });

  it("marks the words that differ, in both layouts", async () => {
    const { container, getByRole } = render(DiffView, { diff: of(false) });
    const words = () => [...container.querySelectorAll("b.word")].map((e) => e.textContent);
    expect(words()).toEqual(["False", "True"]);
    await fireEvent.click(getByRole("button", { name: "Split" }));
    expect(words()).toEqual(["False", "True"]);
    expect([...container.querySelectorAll(".code")].map((e) => e.textContent)).toContain("r.Lumen.Trace=False");
  });
});
