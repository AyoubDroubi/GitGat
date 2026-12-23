import { render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, failMock, mockCalls, mockRealLocks, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { locks } from "../lib/stores/locks.svelte";
import { repo } from "../lib/stores/repo.svelte";
import Locks from "./Locks.svelte";

async function openAt(path: string) {
  await repo.open(path);
  await changes.refresh();
}

describe("Locks screen", () => {
  beforeEach(() => {
    resetMock();
    locks.reset();
  });

  it("with real backend data: rules header, not-connected banner and the lockable changes", async () => {
    await openAt(MOCK_ROOT);
    mockRealLocks();
    await changes.refresh();
    const { getByRole, getByText, container, queryByRole } = render(Locks);
    await waitFor(() => expect(getByText("*.uasset")).toBeTruthy());
    expect(getByText("*.umap")).toBeTruthy();
    expect(container.textContent).toContain("rules read from");
    expect(getByText("origin/main")).toBeTruthy();

    const banner = getByRole("status", { name: "Lock service" });
    expect(banner.textContent).toContain("Lock service not connected — locks arrive with Barrage Keeper");

    const mine = getByRole("group", { name: "Locked by you" });
    expect(mine.textContent).toContain("—");
    expect(mine.textContent).toContain("Barrage Keeper not connected");
    const theirs = getByRole("group", { name: "Locked by teammates" });
    expect(theirs.textContent).toContain("—");

    const list = getByRole("list", { name: "Lockable files in your changes" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows.map((r) => r.getAttribute("data-path"))).toEqual([
      "Content/Maps/L_HeroLevel.umap",
      "Content/Blueprints/BP_HeroDoor.uasset",
      "Content/Materials/M_Stone.uasset",
      "Content/Blueprints/AI/BP_Enemy_Archer.uasset",
    ]);
    expect(rows[0].textContent).toContain("M");
    expect(rows[1].textContent).toContain("A");
    // Nothing that pretends to act on locks.
    expect(queryByRole("button", { name: /Force unlock/ })).toBeNull();
    expect(mockCalls.some((c) => c.command === "lock_rules")).toBe(true);
  });

  it("mock backend shows the full design with lock actions disabled until Barrage Keeper", async () => {
    await openAt(MOCK_ROOT);
    const { getByRole, getAllByRole, getByText, getAllByText } = render(Locks);
    await waitFor(() => expect(getByText("M_Water.uasset")).toBeTruthy());
    expect(getByRole("group", { name: "Locked by you" }).textContent).toContain("2");
    expect(getByRole("group", { name: "Locked by teammates" }).textContent).toContain("3");
    expect(getAllByText("Sara Haddad")).toHaveLength(2);
    expect(getByText("9 days · stale")).toBeTruthy();
    const force = getByRole("button", { name: "Force unlock M_Water.uasset" }) as HTMLButtonElement;
    expect(force.disabled).toBe(true);
    expect(force.title).toBe("Coming with Barrage Keeper");
    for (const b of getAllByRole("button", { name: /^(Unlock|Ask)/ }) as HTMLButtonElement[]) {
      expect(b.disabled).toBe(true);
    }
  });

  it("shows the same neutral default-branch banner as Changes", async () => {
    await openAt(MOCK_TOOLS_ROOT);
    const { getByRole, queryByRole } = render(Locks);
    await waitFor(() => expect(getByRole("status", { name: "Protected-file rules" })).toBeTruthy());
    expect(queryByRole("alert")).toBeNull();
    expect(getByRole("button", { name: "Detect default branch" })).toBeTruthy();
  });

  it("shows the warning when lockability is unavailable for another reason", async () => {
    await openAt(MOCK_ROOT);
    changes.accept({
      ...changes.view!,
      lockability: { state: "unavailable", kind: "attributes_overridden", message: "info/attributes overrides" },
    });
    const { getByRole } = render(Locks);
    expect(getByRole("alert").textContent).toContain("Protected-file rules unavailable: info/attributes overrides");
  });

  it("shows why the rules could not be read", async () => {
    await openAt(MOCK_ROOT);
    failMock("lock_rules", { kind: "no_default_branch", message: "origin/HEAD is not set" });
    const { container } = render(Locks);
    await waitFor(() => expect(container.textContent).toContain("Can't read the lockable rules: origin/HEAD is not set"));
  });

  it("asks to open a repository when none is open", () => {
    repo.close();
    const { getByRole } = render(Locks);
    expect(getByRole("button", { name: "Open repository" })).toBeTruthy();
  });
});
