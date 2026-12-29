import { render, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MOCK_ROOT, resetMock } from "../mock";
import { repo } from "../stores/repo.svelte";
import TopBar from "./TopBar.svelte";

describe("TopBar", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("shows ahead/behind against the upstream remote", () => {
    const { container } = render(TopBar);
    expect(container.querySelector(".words")?.textContent?.trim()).toBe("2 ahead · 0 behind origin");
  });

  it("warns by colour only when both sides have new commits", () => {
    const warns = (ahead: number, behind: number) => {
      repo.head = { ...repo.head!, ahead, behind };
      const { container, unmount } = render(TopBar);
      const found = container.querySelector(".status")!.classList.contains("both");
      unmount();
      return found;
    };
    expect(warns(2, 3)).toBe(true);
    expect(warns(0, 3)).toBe(false);
    expect(warns(2, 0)).toBe(false);
  });

  it("says the upstream is gone instead of 0 ahead · 0 behind", () => {
    repo.head = { ...repo.head!, gone: true, ahead: 0, behind: 0 };
    const { container } = render(TopBar);
    expect(container.querySelector(".status")?.textContent?.trim()).toBe("Upstream gone");
  });

  describe("where the words do not fit", () => {
    let lines = 2;
    let resized: () => void = () => {};
    beforeEach(() => {
      lines = 2;
      vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(() => lines * 20);
      vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(20);
      vi.stubGlobal("ResizeObserver", class {
        constructor(told: () => void) {
          resized = told;
        }
        observe() {}
        disconnect() {}
      });
    });
    afterEach(() => {
      vi.restoreAllMocks();
      vi.unstubAllGlobals();
    });

    const shown = async (ahead: number, behind: number) => {
      repo.head = { ...repo.head!, ahead, behind };
      const { container, unmount } = render(TopBar);
      await waitFor(() => expect(container.querySelector(".status")!.classList.contains("tight")).toBe(true));
      const short = container.querySelector(".short")!;
      const seen = { text: short.textContent!.replace(/\s+/g, " ").trim(), warned: short.querySelector(".behind")?.textContent };
      // For the tooltip and for a screen reader nothing is lost.
      expect(container.querySelector<HTMLElement>(".status")!.title).toBe(`${ahead} ahead · ${behind} behind origin, as of the last fetch`);
      expect(short.getAttribute("aria-hidden")).toBe("true");
      expect(container.querySelector(".words")!.getAttribute("aria-hidden")).toBeNull();
      unmount();
      return seen;
    };

    it("shows signs with the counts, and leaves out a side that is 0", async () => {
      expect(await shown(2, 3)).toEqual({ text: "↑2 ↓3", warned: "↓3" });
      expect(await shown(2, 0)).toEqual({ text: "↑2", warned: undefined });
      expect(await shown(0, 3)).toEqual({ text: "↓3", warned: "↓3" });
      expect(await shown(0, 0)).toEqual({ text: "", warned: undefined });
    });

    it("shows the words again when there is room", async () => {
      const { container } = render(TopBar);
      const status = container.querySelector(".status")!;
      await waitFor(() => expect(status.classList.contains("tight")).toBe(true));
      lines = 1;
      resized();
      await waitFor(() => expect(status.classList.contains("tight")).toBe(false));
    });

    it("keeps the words of a branch without counts", () => {
      repo.head = { ...repo.head!, gone: true, ahead: 0, behind: 0 };
      const { container } = render(TopBar);
      expect(container.querySelector(".short")).toBeNull();
      expect(container.querySelector(".status")!.classList.contains("tight")).toBe(false);
    });
  });
});

describe("TopBar during a branch switch", () => {
  it("shows Switching to <name>… while the switch runs", async () => {
    const { resetMock, MOCK_ROOT, holdMock } = await import("../mock");
    const { repo } = await import("../stores/repo.svelte");
    const { branches } = await import("../stores/branches.svelte");
    resetMock();
    await repo.open(MOCK_ROOT);
    const release = holdMock("switch_branch");
    const { findByRole, queryByRole } = render(TopBar);
    const switching = branches.switchTo("main");
    const status = await findByRole("status");
    expect(status.textContent?.replace(/s+/g, " ").trim()).toBe("Switching to main…");
    release();
    await switching;
    await waitFor(() => expect(queryByRole("status")).toBeNull());
  });
});
