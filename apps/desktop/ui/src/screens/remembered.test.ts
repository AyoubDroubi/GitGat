import { fireEvent, render } from "@testing-library/svelte";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MOCK_ROOT, resetMock } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { VIEW_KEY, view } from "../lib/view.svelte";
import Changes from "./Changes.svelte";
import History from "./History.svelte";

const kept = () => JSON.parse(localStorage.getItem(VIEW_KEY) ?? "{}");

/** What the next start of Gate finds. */
async function nextStart() {
  vi.resetModules();
  return {
    route: (await import("../lib/route.svelte")).route,
    view: (await import("../lib/view.svelte")).view,
  };
}

describe("what Gate remembers of the window", () => {
  beforeEach(async () => {
    localStorage.clear();
    resetMock();
    view.reset();
    route.go("changes");
    await repo.open(MOCK_ROOT);
  });

  it("opens the screen that was open last", async () => {
    route.go("history");
    expect((await nextStart()).route.current).toBe("history");
  });

  it("starts as the first time when what it kept makes no sense", async () => {
    for (const text of ["not json", "null", "[]", '{"screen":"gone","diff":3,"files":"wide","details":-5}']) {
      localStorage.setItem(VIEW_KEY, text);
      const next = await nextStart();
      expect(next.route.current, text).toBe("changes");
      expect(next.view.diff, text).toBe("unified");
      expect(next.view.files, text).toBeNull();
      expect(next.view.details, text).toBeNull();
    }
  });

  it("shows changes side by side in both screens, and after the next start", async () => {
    view.diff = "split";
    expect(kept().diff).toBe("split");
    expect((await nextStart()).view.diff).toBe("split");
  });

  it("moves the border of the file list with the keys, and back with Enter", async () => {
    const { getByRole } = render(Changes);
    const border = getByRole("separator", { name: "Width of the file list" });
    const list = getByRole("region", { name: "Changed files" });
    vi.spyOn(list, "getBoundingClientRect").mockReturnValue({ width: 400 } as DOMRect);
    vi.spyOn(list.parentElement!, "getBoundingClientRect").mockReturnValue({ width: 1200 } as DOMRect);
    await fireEvent.keyDown(border, { key: "ArrowRight" });
    expect(view.files).toBe(416);
    expect(list.style.width).toBe("416px");
    expect(kept().files).toBe(416);
    await fireEvent.keyDown(border, { key: "Enter" });
    expect(view.files).toBeNull();
    expect(list.style.width).toBe("");
  });

  it("moves the border with the pointer, not past what the list needs, and Escape takes it back", async () => {
    const { getByRole } = render(Changes);
    const border = getByRole("separator", { name: "Width of the file list" });
    const list = getByRole("region", { name: "Changed files" });
    vi.spyOn(list, "getBoundingClientRect").mockReturnValue({ width: 400 } as DOMRect);
    vi.spyOn(list.parentElement!, "getBoundingClientRect").mockReturnValue({ width: 1200 } as DOMRect);
    const at = (type: string, clientX: number) =>
      fireEvent(border, new MouseEvent(type, { bubbles: true, clientX, button: 0 }));
    await at("pointerdown", 400);
    await at("pointermove", 500);
    expect(view.files).toBe(500);
    await at("pointermove", 10);
    expect(view.files).toBe(300);
    await at("pointermove", 1190);
    expect(view.files).toBe(720);
    await fireEvent.keyDown(border, { key: "Escape" });
    expect(view.files).toBeNull();
    await at("pointermove", 600);
    expect(view.files).toBeNull();
    await at("pointerdown", 400);
    await at("pointermove", 450);
    await at("pointerup", 450);
    await at("pointermove", 600);
    expect(view.files).toBe(450);
    await fireEvent.dblClick(border);
    expect(view.files).toBeNull();
  });

  it("widens the details of a commit to the left", async () => {
    const { getByRole, findByRole } = render(History);
    const border = await findByRole("separator", { name: "Width of the commit details" });
    const details = getByRole("complementary", { name: "Commit details" });
    vi.spyOn(details, "getBoundingClientRect").mockReturnValue({ width: 300 } as DOMRect);
    vi.spyOn(details.parentElement!, "getBoundingClientRect").mockReturnValue({ width: 1200 } as DOMRect);
    await fireEvent.keyDown(border, { key: "ArrowLeft" });
    expect(view.details).toBe(316);
    expect(details.style.width).toBe("316px");
  });
});
