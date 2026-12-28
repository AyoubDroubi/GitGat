import { render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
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
    expect(container.querySelector(".status")?.textContent?.trim()).toBe("2 ahead · 0 behind origin");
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
