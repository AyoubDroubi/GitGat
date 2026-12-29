import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { historyPage } from "../lib/api";
import { MOCK_ROOT, failMock, holdMock, resetMock } from "../lib/mock";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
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

  it("Enter on a file goes into its changes, and Escape comes back to it", async () => {
    const { getByText, getByRole, findByText } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    await fireEvent.click(getByRole("button", { name: /Merge PR 142/ }));
    await findByText("Files · 6");
    const file = getByRole("button", { name: /ArcherAIController.cpp/ });
    file.focus();
    await fireEvent.keyDown(file, { key: "Enter" });
    const panel = await waitFor(() => getByRole("region", { name: "Diff of Source/Shafaq/ArcherAIController.cpp" }));
    await waitFor(() => expect(panel.contains(document.activeElement)).toBe(true));
    await fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    await waitFor(() => expect(document.activeElement).toBe(getByRole("button", { name: /ArcherAIController.cpp/ })));
  });

  it("Enter on a file leaves the focus where it went while the changes were read", async () => {
    const { getByText, getByRole, findByText } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    await fireEvent.click(getByRole("button", { name: /Merge PR 142/ }));
    await findByText("Files · 6");
    const file = getByRole("button", { name: /ArcherAIController.cpp/ });
    file.focus();
    const go = holdMock("commit_file_diff");
    await fireEvent.keyDown(file, { key: "Enter" });
    const other = getByRole("button", { name: "Copy full commit hash" });
    other.focus();
    go();
    await waitFor(() => expect(getByRole("region", { name: /^Diff of/ }).textContent).toContain("PatrolRadius"));
    expect(document.activeElement).toBe(other);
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

describe("History keys and full texts", () => {
  beforeEach(async () => {
    resetMock();
    history.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("Escape closes the diff and goes back to its file, then to the commit", async () => {
    const { getByText, getByRole, container, queryByRole } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    await fireEvent.click(getByRole("button", { name: /Merge PR 142/ }));
    await waitFor(() => expect(container.querySelector('[data-file="1"]')).not.toBeNull());
    const file = container.querySelector<HTMLElement>('[data-file="1"]')!;
    await fireEvent.click(file);
    const close = await waitFor(() => getByRole("button", { name: "Close" }));
    close.focus();
    await fireEvent.keyDown(close, { key: "Escape" });
    await waitFor(() => expect(queryByRole("button", { name: "Close" })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(container.querySelector('[data-file="1"]')));
    await fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    await waitFor(() => expect(document.activeElement?.getAttribute("data-index")).toBe(String(history.selectedIndex)));
  });

  it("PageDown and PageUp move by one screen", async () => {
    const { getByText, container } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    const first = container.querySelector<HTMLElement>('[data-index="0"]')!;
    await fireEvent.click(first);
    await fireEvent.keyDown(first, { key: "PageDown" });
    const down = history.selectedIndex;
    expect(down).toBeGreaterThan(5);
    await waitFor(() => expect(document.activeElement?.getAttribute("data-index")).toBe(String(down)));
    await fireEvent.keyDown(document.activeElement!, { key: "PageUp" });
    expect(history.selectedIndex).toBe(0);
  });

  it("the author and the exact time are in tooltips, and texts keep their direction", async () => {
    const { getByText, container, getByRole } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    const row = container.querySelector<HTMLElement>('[data-index="1"]')!;
    const commit = history.rows[1];
    expect(row.querySelector<HTMLElement>(".author")!.title).toBe(commit.authorName);
    expect(row.querySelector<HTMLElement>(".date")!.title).toContain(
      String(new Date(commit.time * 1000).getFullYear()),
    );
    await fireEvent.click(row);
    expect(getByRole("heading", { name: MERGE }).getAttribute("dir")).toBe("auto");
  });
});

describe("History goes to commits that are not loaded", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    history.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  /** Makes the first commit's parent one that is `at` rows down. */
  async function withParentAt(at: number) {
    const view = render(History);
    await waitFor(() => expect(view.getByText(MERGE)).toBeTruthy());
    const far = (await historyPage(at, 1)).rows[0].id;
    history.rows = history.rows.map((r, i) => (i === 0 ? { ...r, parents: [far] } : r));
    history.select(0);
    const link = await waitFor(() => view.getByRole("button", { name: far.slice(0, 7) }));
    return { ...view, far, link };
  }

  it("a parent further down is loaded and selected", async () => {
    const { far, link, queryByText } = await withParentAt(350);
    await fireEvent.click(link);
    await waitFor(() => expect(history.selected?.id).toBe(far));
    await waitFor(() => expect(queryByText(/^Looking for/)).toBeNull());
  });

  it("the search can be cancelled and then moves nothing", async () => {
    const { far, link, getByText, getByRole, queryByText } = await withParentAt(350);
    const release = holdMock("history_page");
    await fireEvent.click(link);
    await waitFor(() => expect(getByText(`Looking for ${far.slice(0, 7)}…`)).toBeTruthy());
    await fireEvent.click(getByRole("button", { name: "Cancel" }));
    expect(queryByText(/^Looking for/)).toBeNull();
    release();
    await waitFor(() => expect(history.loading).toBe(false));
    expect(history.selectedIndex).toBe(0);
  });

  it("another commit chosen meanwhile stays chosen", async () => {
    const { link } = await withParentAt(350);
    const release = holdMock("history_page");
    await fireEvent.click(link);
    history.select(3);
    release();
    await waitFor(() => expect(history.loading).toBe(false));
    expect(history.selectedIndex).toBe(3);
  });

  it("a parent is found also when the list is just being read again", async () => {
    const { far, link } = await withParentAt(350);
    const release = holdMock("history_page");
    const refreshed = history.refresh();
    await fireEvent.click(link);
    release();
    await refreshed;
    await waitFor(() => expect(history.selected?.id).toBe(far));
  });

  it("it stops after 2,000 commits and says so", async () => {
    const { link } = await withParentAt(350);
    history.rows = history.rows.map((r, i) => (i === 0 ? { ...r, parents: ["f".repeat(40)] } : r));
    await waitFor(() => expect(link.isConnected).toBe(false));
    expect(await history.find("f".repeat(40), 200)).toBe("missing");
    expect(history.rows.length).toBe(300);
  });

  it("End goes to the last commit of one page more", async () => {
    const { container, getByText } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    const first = container.querySelector<HTMLElement>('[data-index="0"]')!;
    await fireEvent.click(first);
    await fireEvent.keyDown(first, { key: "End" });
    await waitFor(() => expect(history.selectedIndex).toBe(199));
  });
});

describe("History labels", () => {
  beforeEach(async () => {
    resetMock();
    history.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  it("shows two labels and names the others in a tooltip", async () => {
    const { container, getByText } = render(History);
    await waitFor(() => expect(getByText(MERGE)).toBeTruthy());
    const refs = ["one", "two", "three", "four"].map((name) => ({ name, kind: "local" as const }));
    history.rows = history.rows.map((r, i) => (i === 2 ? { ...r, refs } : r));
    const row = container.querySelector<HTMLElement>('[data-index="2"]')!;
    await waitFor(() => expect(row.querySelector(".more-refs")?.textContent).toBe("+2"));
    expect(row.querySelectorAll(".chip")).toHaveLength(2);
    expect(row.querySelector<HTMLElement>(".more-refs")!.title).toBe("three, four");
  });
});

describe("The description of a commit", () => {
  beforeEach(async () => {
    resetMock();
    history.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
  });

  /** Opens the details of a commit and gives its description, when it has one. */
  async function openCommit(view: { container: HTMLElement }, index: number) {
    await waitFor(() => expect(within(view.container).getByText(MERGE)).toBeTruthy());
    history.select(index);
    await history.filesReady();
    return () => view.container.querySelector<HTMLElement>(".commit-text");
  }

  it("is shown as it was written, and nothing when there is none", async () => {
    const view = render(History);
    const text = await openCommit(view, 0);
    await waitFor(() => expect(text()?.textContent).toContain("stairs now.\n\n- warm light"));
    expect(text()!.getAttribute("dir")).toBe("auto");
    expect(view.queryByRole("button", { name: "Show all" })).toBeNull();
    await openCommit(view, 2);
    await waitFor(() => expect(text()).toBeNull());
  });

  it("a long one is cut until somebody asks for all of it", async () => {
    const view = render(History);
    const text = await openCommit(view, 1);
    const more = await waitFor(() => view.getByRole("button", { name: "Show all" }));
    expect(more.getAttribute("aria-expanded")).toBe("false");
    expect(text()!.classList.contains("cut")).toBe(true);
    await fireEvent.click(more);
    expect(text()!.classList.contains("cut")).toBe(false);
    await fireEvent.click(view.getByRole("button", { name: "Show less" }));
    expect(text()!.classList.contains("cut")).toBe(true);
  });

  it("never belongs to the commit chosen before", async () => {
    const view = render(History);
    const release = holdMock("commit_description");
    const text = await openCommit(view, 0);
    history.select(2);
    release();
    await new Promise((r) => setTimeout(r, 50));
    expect(text()).toBeNull();
  });

  it("says so when it can't be read", async () => {
    const view = render(History);
    await waitFor(() => expect(view.getByText(MERGE)).toBeTruthy());
    failMock("commit_description", { kind: "gix", message: "object not found" });
    history.select(0);
    await waitFor(() => expect(view.getByText("The description could not be read.")).toBeTruthy());
  });
});
