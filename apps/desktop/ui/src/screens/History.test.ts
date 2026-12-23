import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, resetMock } from "../lib/mock";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import History from "./History.svelte";

const MERGE = "Merge PR 142: Archer AI patrol routes";

describe("History screen", () => {
  beforeEach(async () => {
    resetMock();
    history.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("lists commits with the column headers and ref chips", async () => {
    const { getByText, container } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    for (const h of ["Graph", "Message", "Author", "Date", "Commit"]) expect(getByText(h)).toBeTruthy();
    expect(container.querySelector(".chip.head")?.textContent).toBe("feature/hero-level");
    expect(container.querySelector(".chip.local")?.textContent).toBe("main");
    const remotes = [...container.querySelectorAll(".chip.remote")].map((c) => c.textContent);
    expect(remotes).toContain("origin/main");
    expect(container.querySelector(".chip.tag")?.textContent).toBe("v0.3.0");
    expect(container.querySelector("canvas")).not.toBeNull();
  });

  it("selecting a row opens its details with hash, parents and a copy button", async () => {
    const { getByText, getByRole, findByRole } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    await fireEvent.click(getByRole("button", { name: /Merge PR 142/ }));
    const details = await findByRole("complementary", { name: "Commit details" });
    const row = history.selected!;
    expect(row.summary).toBe(MERGE);
    expect(details.textContent).toContain("Merge commit");
    expect(details.textContent).toContain(row.id);
    expect(details.textContent).toContain(row.parents[0].slice(0, 7));
    expect(details.textContent).toContain(row.parents[1].slice(0, 7));
    expect(getByRole("button", { name: "Copy full commit hash" })).toBeTruthy();
    await waitFor(() => expect(details.textContent).toContain("Files · 6"));
  });

  it("ArrowDown moves the selection and Enter focuses the details", async () => {
    const { getByText, getByRole } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    const first = getByRole("button", { name: /hero door and lighting pass/ });
    await fireEvent.click(first);
    expect(history.selectedIndex).toBe(0);
    await fireEvent.keyDown(first, { key: "ArrowDown" });
    expect(history.selectedIndex).toBe(1);
    const second = getByRole("button", { name: /Merge PR 142/ });
    await fireEvent.keyDown(second, { key: "Enter" });
    await waitFor(() => expect(document.activeElement?.id).toBe("commit-details-title"));
  });
});

describe("History commit files", () => {
  beforeEach(async () => {
    resetMock();
    history.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("lists the changed files with status letters and shows a file's diff", async () => {
    const { getByText, getByRole, findByText, container } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    await fireEvent.click(getByRole("button", { name: /Merge PR 142/ }));
    await findByText("Files · 6");
    const file = getByRole("button", { name: /ArcherAIController.cpp/ });
    expect(file.textContent).toContain("M");
    expect(file.querySelector("bdi")).not.toBeNull();
    await fireEvent.keyDown(file, { key: "Enter" });
    const panel = await waitFor(() => getByRole("region", { name: "Diff of Source/Shafaq/ArcherAIController.cpp" }));
    expect(panel).toBeTruthy();
    await waitFor(() => expect(container.querySelector(".diff-panel")?.textContent).toContain("PatrolRadius"));
  });

  it("row labels include ref names and the date", async () => {
    const { getByText, getByRole } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    const row = getByRole("button", { name: /hero door and lighting pass/ });
    expect(row.getAttribute("aria-label")).toContain("feature/hero-level");
    expect(row.getAttribute("aria-label")).toMatch(/ago|Yesterday|[A-Z][a-z]{2} \d/);
  });
});

describe("History revisit", () => {
  beforeEach(async () => {
    resetMock();
    history.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("keeps the loaded pages, the selection and the scroll offset when shown again", async () => {
    await history.load();
    await history.loadMore();
    history.select(150);
    history.scrollTop = 150 * 44;
    const { container, getByText } = render(History);
    await waitFor(() => expect(getByText(/All branches · 200\+ commits/)).toBeTruthy());
    const viewport = container.querySelector<HTMLElement>('[aria-label="Commit list"]')!;
    expect(viewport.scrollTop).toBe(150 * 44);
    expect(history.rows).toHaveLength(200);
    expect(history.selectedIndex).toBe(150);
  });
});
