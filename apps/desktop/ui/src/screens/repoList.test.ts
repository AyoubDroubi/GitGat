import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import App from "../App.svelte";
import { MOCK_ROOT, mockCalls, mockDrag, resetMock } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Repositories from "./Repositories.svelte";

const rows = () => repo.recents.map((r) => r.name);
const sent = (command: string) => mockCalls.filter((c) => c.command === command).map((c) => c.args);

beforeEach(async () => {
  resetMock();
  toasts.clear();
  repo.close();
  await repo.loadRecents();
});

describe("The list of repositories", () => {
  it("offers Undo after Remove, and the entry comes back to its place", async () => {
    const before = rows();
    const view = render(Repositories);
    const row = view.getByText("PrototypeVR").closest("li")!;
    await fireEvent.click(within(row).getByRole("button", { name: "Remove from recents" }));
    await waitFor(() => expect(rows()).not.toContain("PrototypeVR"));
    const toast = toasts.items.at(-1)!;
    expect(toast.message).toBe("PrototypeVR was removed from the list. The folder was not touched.");
    toast.action!.run();
    await waitFor(() => expect(rows()).toEqual(before));
  });

  it("finds a folder that moved, and only then forgets the old place", async () => {
    const view = render(Repositories);
    const old = repo.recents.find((r) => r.name === "PrototypeVR")!.path;
    const row = view.getByText("PrototypeVR").closest("li")!;
    await fireEvent.click(within(row).getByRole("button", { name: "Locate…" }));
    await waitFor(() => expect(sent("remove_recent")).toEqual([{ path: old }]));
    expect(repo.summary).not.toBeNull();
    // A folder that is there has no such button.
    await waitFor(() => expect(view.queryAllByRole("button", { name: "Locate…" })).toHaveLength(0));
  });
});

describe("A folder dragged over the window", () => {
  it("is named, and opened when it is let go", async () => {
    const view = render(App);
    route.go("settings");
    await waitFor(() => {
      mockDrag(MOCK_ROOT);
      expect(view.getByText("Drop the folder to open it")).toBeTruthy();
    });
    mockDrag(null);
    await waitFor(() => expect(view.queryByText("Drop the folder to open it")).toBeNull());
    mockDrag(MOCK_ROOT, true);
    await waitFor(() => expect(repo.summary?.root).toBe(MOCK_ROOT));
    await waitFor(() => expect(route.current).toBe("changes"));
  });
});
