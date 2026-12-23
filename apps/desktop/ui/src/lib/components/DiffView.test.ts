import { fireEvent, render } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import type { FileDiff } from "../types";
import DiffView from "./DiffView.svelte";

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
