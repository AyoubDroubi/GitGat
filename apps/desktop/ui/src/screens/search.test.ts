import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, answerMock, failMock, holdMock, mockCalls, resetMock } from "../lib/mock";
import { finder } from "../lib/stores/finder.svelte";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import History from "./History.svelte";

const MERGE = "Merge PR 142: Archer AI patrol routes";
const searches = () => mockCalls.filter((c) => c.command === "search_history").map((c) => c.args);

describe("the search in History", () => {
  beforeEach(async () => {
    resetMock();
    history.reset();
    await repo.open(MOCK_ROOT);
    await history.load();
  });

  async function type(text: string) {
    const view = render(History);
    const field = view.getByRole("textbox", { name: "Search the history" });
    await fireEvent.input(field, { target: { value: text } });
    return { ...view, field };
  }

  it("lists what it found, with the words marked, and shows the details", async () => {
    const { findByRole, container, getByText } = await type("archer PATROL");
    const row = await findByRole("button", { name: new RegExp(MERGE) });
    expect([...row.querySelectorAll("mark")].map((m) => m.textContent)).toEqual(["Archer", "patrol"]);
    getByText(/^2 found in 1,284 commits$/);
    await fireEvent.click(row);
    expect(history.selected?.summary).toBe(MERGE);
    await waitFor(() => expect(container.querySelector("h2")?.textContent).toBe(MERGE));
  });

  it("says that nothing matches, and Clear brings all commits back", async () => {
    const { findByText, getByRole, queryByText } = await type("xyzzy");
    await findByText("No commit matches “xyzzy”");
    await fireEvent.click(getByRole("button", { name: "Clear" }));
    expect(finder.active).toBe(false);
    expect(queryByText("No commit matches “xyzzy”")).toBeNull();
  });

  it("goes on by itself in a long history, and stops on Cancel", async () => {
    answerMock("search_history")({ commits: [], looked: 5000, done: false });
    const release = holdMock("search_history");
    const { findByText, getByRole } = await type("door");
    await waitFor(() => expect(searches().length).toBe(2));
    await findByText(/found in .* so far/);
    await fireEvent.click(getByRole("button", { name: "Cancel" }));
    await findByText(/not searched to the end/);
    const count = searches().length;
    release();
    await new Promise((r) => setTimeout(r, 30));
    expect(searches().length).toBe(count);
    expect(finder.rows).toEqual([]);
  });

  it("drops the answer to a text that has changed", async () => {
    const release = holdMock("search_history");
    const { field } = await type("archer");
    await waitFor(() => expect(searches()).toHaveLength(1));
    await fireEvent.input(field, { target: { value: "" } });
    release();
    await new Promise((r) => setTimeout(r, 20));
    expect(finder.rows).toEqual([]);
    expect(finder.active).toBe(false);
  });

  it("says why it could not search", async () => {
    failMock("search_history", { kind: "git", message: "broken object" });
    const { findByRole } = await type("door");
    expect((await findByRole("alert")).textContent).toContain("broken object");
  });

  it("shows the commits of one file, and Esc goes back", async () => {
    const path = "Source/Shafaq/HeroDoor.h";
    await finder.openFile(path);
    const { container } = render(History);
    const title = () => container.querySelector(".of-file")?.textContent;
    expect(title()).toContain("History of HeroDoor.h");
    expect(finder.rows.length).toBeGreaterThan(0);
    finder.select(0);
    await history.filesReady();
    expect(history.files?.files.some((f) => f.path === path)).toBe(true);
    await fireEvent.keyDown(container.querySelector(".panes")!, { key: "Escape" });
    expect(title()).toBeUndefined();
    expect(finder.path).toBeNull();
  });
});
