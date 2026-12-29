import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { cloneDialog } from "../lib/components/CloneDialog.svelte";
import { resetMock } from "../lib/mock";
import { repo } from "../lib/stores/repo.svelte";
import { route } from "../lib/route.svelte";
import Repositories from "./Repositories.svelte";

describe("Repositories screen", () => {
  beforeEach(async () => {
    resetMock();
    repo.close();
    await repo.loadRecents();
  });

  it("lists recents and marks a missing folder", async () => {
    const { getByText, getAllByText } = render(Repositories);
    await waitFor(() => expect(getByText("ShafaqGame")).toBeTruthy());
    expect(getAllByText("Folder missing").length).toBe(1);
  });

  it("a missing recent cannot be opened", async () => {
    const { getByRole } = render(Repositories);
    const missing = getByRole("button", { name: /PrototypeVR/ }) as HTMLButtonElement;
    expect(missing.disabled).toBe(true);
  });

  it("opening a recent switches to Changes", async () => {
    route.go("repositories");
    const { getByRole } = render(Repositories);
    await fireEvent.click(getByRole("button", { name: /ShafaqGame/ }));
    await waitFor(() => expect(route.current).toBe("changes"));
    expect(repo.summary?.name).toBe("ShafaqGame");
  });

  it("Clone… opens its dialog", async () => {
    const { getByRole } = render(Repositories);
    await fireEvent.click(getByRole("button", { name: "Clone…" }));
    expect(cloneDialog.open).toBe(true);
    cloneDialog.open = false;
  });

  it("shows the Open folder action", () => {
    const { getAllByRole } = render(Repositories);
    expect(getAllByRole("button", { name: "Open folder…" }).length).toBeGreaterThan(0);
  });
});

describe("Repositories by keyboard", () => {
  beforeEach(async () => {
    resetMock();
    repo.close();
    await repo.loadRecents();
  });
  const rowOf = () => (document.activeElement?.closest("[data-recent]") as HTMLElement | null)?.dataset.recent;
  const press = (key: string) => fireEvent.keyDown(document.activeElement!, { key });

  it("the arrows, Home and End go through the list, also to a missing folder", async () => {
    const { getByRole } = render(Repositories);
    getByRole("button", { name: /^ShafaqGame/ }).focus();
    await press("End");
    expect(rowOf()).toBe(String(repo.recents.length - 1));
    await press("ArrowDown");
    expect(rowOf()).toBe(String(repo.recents.length - 1));
    await press("Home");
    expect(rowOf()).toBe("0");
    await press("ArrowDown");
    expect(rowOf()).toBe("1");
    await press("ArrowUp");
    expect(rowOf()).toBe("0");
  });

  it("Delete takes the row out, and the keyboard goes on with the next one", async () => {
    const { getByRole } = render(Repositories);
    getByRole("button", { name: /^ShafaqGame/ }).focus();
    await press("Delete");
    await waitFor(() => expect(repo.recents.map((r) => r.name)).not.toContain("ShafaqGame"));
    await waitFor(() => expect(rowOf()).toBe("0"));
  });
});

describe("Repositories remove", () => {
  beforeEach(async () => {
    resetMock();
    repo.close();
    await repo.loadRecents();
  });

  it("Remove forgets a recent, including a missing folder", async () => {
    const { mockCalls } = await import("../lib/mock");
    const { getByText, queryByText } = render(Repositories);
    const item = getByText("PrototypeVR").closest("li")!;
    await fireEvent.click(within(item).getByRole("button", { name: "Remove from recents" }));
    await waitFor(() => expect(queryByText("PrototypeVR")).toBeNull());
    expect(mockCalls).toContainEqual({ command: "remove_recent", args: { path: "E:\\Archive\\PrototypeVR" } });
    expect(repo.recents.map((r) => r.name)).toEqual(["ShafaqGame", "ShafaqTools"]);
  });
});
