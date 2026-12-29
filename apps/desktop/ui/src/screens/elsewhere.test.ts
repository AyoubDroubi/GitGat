import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import OlderCopyDialog from "../lib/components/OlderCopyDialog.svelte";
import { MOCK_ROOT, failMock, mockCalls, mockElsewhere, resetMock } from "../lib/mock";
import { route } from "../lib/route.svelte";
import { changes } from "../lib/stores/changes.svelte";
import { elsewhere } from "../lib/stores/elsewhere.svelte";
import { finder } from "../lib/stores/finder.svelte";
import { repo } from "../lib/stores/repo.svelte";
import Assets from "./Assets.svelte";
import Changes from "./Changes.svelte";

const STONE = "Content/Materials/M_Stone.uasset";
const ENGINE = "Config/DefaultEngine.ini";
const change = (path: string, newer: boolean) => ({
  path,
  branch: newer ? "main" : "feature/archer",
  newer,
  commit: "a931ac0000000000000000000000000000000000",
  author: "Sara Haddad",
  time: Date.now() / 1000 - 7200,
});

describe("Assets that somebody changed on another branch", () => {
  beforeEach(async () => {
    resetMock();
    changes.filter = "";
    route.go("changes");
    await repo.open(MOCK_ROOT);
    await changes.refresh();
    mockElsewhere([change(STONE, true), change(ENGINE, false)]);
    await elsewhere.load();
  });

  const staged = () => changes.staged.map((e) => e.path);
  const box = (name: string) => ({ name: `Stage ${name}` });

  it("are marked in Changes and in Assets, with who and when", async () => {
    const list = render(Changes);
    expect(list.getByText("Newer on main").title).toContain("Sara Haddad, ");
    expect(list.getByText("Newer on main").title).toContain("a931ac0");
    list.getByText("Also on feature/archer");
    list.unmount();
    const assets = render(Assets);
    const search = await assets.findByRole("textbox", { name: "Search by name or folder" });
    await fireEvent.input(search, { target: { value: "M_Stone" } });
    await assets.findByText("Newer on main");
  });

  it("asks once before staging one that is newer on main", async () => {
    render(OlderCopyDialog);
    const { getByRole, findByText, queryByText } = render(Changes);
    await fireEvent.click(getByRole("checkbox", box("M_Stone.uasset")));
    await findByText("Your copy of this asset is older");
    await fireEvent.click(getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(queryByText("Your copy of this asset is older")).toBeNull());
    expect(staged()).not.toContain(STONE);

    await fireEvent.click(getByRole("checkbox", box("M_Stone.uasset")));
    await fireEvent.click(getByRole("button", { name: "Stage anyway" }));
    await waitFor(() => expect(staged()).toContain(STONE));
    await changes.unstage([STONE]);
    await changes.stage([STONE]);
    expect(staged()).toContain(STONE);
  });

  it("asks nothing for one that is only on another branch", async () => {
    await changes.stage([ENGINE]);
    expect(elsewhere.asked).toEqual([]);
    expect(staged()).toContain(ENGINE);
  });

  it("asks before Stage all, and stages nothing on Cancel", async () => {
    const before = staged();
    const { findByRole } = render(OlderCopyDialog);
    const done = changes.stageAll(changes.unstaged);
    await fireEvent.click(await findByRole("button", { name: "Cancel" }));
    await done;
    expect(staged()).toEqual(before);
    expect(mockCalls.some((c) => c.command === "stage_all")).toBe(false);
  });

  it("shows the change in the history", async () => {
    const { findByRole } = render(OlderCopyDialog);
    const done = changes.stage([STONE]);
    await fireEvent.click(await findByRole("button", { name: "Show the change" }));
    await done;
    expect(route.current).toBe("history");
    expect(finder.text).toBe(change(STONE, true).commit);
  });

  it("says nothing when it cannot be told", async () => {
    failMock("changed_elsewhere", { kind: "no_default_branch", message: "none" });
    await elsewhere.load();
    expect(elsewhere.files.size).toBe(0);
  });
});
