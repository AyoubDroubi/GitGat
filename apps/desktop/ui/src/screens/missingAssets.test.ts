import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, failMock, holdMock, mockCalls, mockMissingAssets, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { sync } from "../lib/stores/sync.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Changes from "./Changes.svelte";

const DOOR = "Content/Blueprints/BP_HeroDoor.uasset";
const STONE = "Content/Materials/M_Stone.uasset";
const sent = (command: string) => mockCalls.filter((c) => c.command === command);

async function shown(missing: string[], lacking: string[] = []) {
  mockMissingAssets(missing, lacking);
  const view = render(Changes);
  const notice = missing.length ? within(await view.findByRole("status", { name: "Missing assets" })) : null;
  return { view, notice: notice!, dialog: () => view.container.querySelector<HTMLElement>("dialog.missing-assets")! };
}

beforeEach(async () => {
  resetMock();
  toasts.clear();
  await repo.open(MOCK_ROOT);
  await changes.refresh();
});

describe("assets that did not arrive", () => {
  it("are not mentioned when there are none", async () => {
    const { view } = await shown([]);
    await waitFor(() => expect(sent("missing_assets")).not.toEqual([]));
    expect(view.queryByRole("status", { name: "Missing assets" })).toBeNull();
  });

  it("are named, and gone from the notice once they are downloaded", async () => {
    const { view, notice, dialog } = await shown([DOOR, STONE]);
    expect(notice.getByText(/2 assets were not downloaded\. Unreal can’t open them\./)).toBeTruthy();
    await fireEvent.click(notice.getByRole("button", { name: "Show them" }));
    expect(within(dialog()).getByText(DOOR)).toBeTruthy();
    await fireEvent.click(within(dialog()).getByRole("button", { name: "Close" }));
    await fireEvent.click(notice.getByRole("button", { name: "Download" }));
    await waitFor(() => expect(view.queryByRole("status", { name: "Missing assets" })).toBeNull());
    expect(dialog().hasAttribute("open")).toBe(false);
  });

  it("are named when the server does not have them either", async () => {
    const { notice, dialog } = await shown([DOOR, STONE], [STONE]);
    await fireEvent.click(notice.getByRole("button", { name: "Download" }));
    await waitFor(() => expect(dialog().hasAttribute("open")).toBe(true));
    expect(dialog().textContent).toMatch(/1 asset is not on the server/);
    expect(dialog().textContent).toMatch(/1 of 2 were downloaded/);
    expect(within(dialog()).getByText(STONE)).toBeTruthy();
    expect(within(dialog()).queryByText(DOOR)).toBeNull();
  });

  it("no pull starts beside the download, and it can be stopped", async () => {
    const release = holdMock("download_missing");
    const { notice } = await shown([DOOR]);
    await fireEvent.click(notice.getByRole("button", { name: "Download" }));
    expect(await sync.run("pull")).toBe(false);
    await fireEvent.click(notice.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(sent("cancel_network")).toHaveLength(1));
    release();
    await waitFor(() => expect(sync.downloading).toBe(false));
  });

  it("stay in the notice when the server can't be reached", async () => {
    failMock("download_missing", { kind: "offline", message: "could not reach the server" });
    const { notice } = await shown([DOOR]);
    await fireEvent.click(notice.getByRole("button", { name: "Download" }));
    await waitFor(() => expect(toasts.items.some((t) => t.tone === "error")).toBe(true));
    expect(notice.getByRole("button", { name: "Download" })).toBeTruthy();
  });
});
