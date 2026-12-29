import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MOCK_ROOT, answerMock, failMock, mockCalls, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import GetBack from "./GetBack.svelte";

const text = (el: Element | null | undefined) => el?.textContent?.replace(/\s+/g, " ").trim() ?? "";
const sent = (command: string) => mockCalls.filter((c) => c.command === command).map((c) => c.args);
const DISCARD = { id: "1000", time: Date.now() - 1000, files: ["Config/DefaultEngine.ini", "Content/M_Stone.uasset"] };
const BRANCH = { id: "900/branch/spike/fog", time: Date.now() - 90_000_000, branch: "spike/fog", tag: null, commit: "a".repeat(40), summary: "test: fog" };
const COMMIT = { id: "800/commit", time: Date.now() - 180_000_000, branch: null, tag: null, commit: "b".repeat(40), summary: "hero door" };

describe("Get something back", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    await changes.refresh();
  });

  async function shown() {
    answerMock("kept")([DISCARD]);
    answerMock("kept_commits")([COMMIT, BRANCH]);
    const view = render(GetBack, { onclose: vi.fn() });
    await waitFor(() => expect(view.getAllByRole("listitem")).toHaveLength(3));
    return view;
  }

  it("lists the latest first, and says what each one is", async () => {
    const view = await shown();
    const rows = view.getAllByRole("listitem").map(text);
    expect(rows[0]).toContain("2 files: DefaultEngine.ini, M_Stone.uasset");
    expect(rows[1]).toContain("Deleted branch, last commit “test: fog”");
    expect(rows[2]).toContain("Commit that you took back");
  });

  it("brings a branch back and names it", async () => {
    const view = await shown();
    answerMock("get_commit_back")("spike/fog");
    await fireEvent.click(view.getByRole("button", { name: "Bring back spike/fog" }));
    await waitFor(() => expect(sent("get_commit_back")[0]).toMatchObject({ id: BRANCH.id }));
    await waitFor(() => expect(toasts.items.map((t) => t.message)).toContain("It is on the branch spike/fog."));
  });

  it("brings a tag back as a tag", async () => {
    answerMock("kept_commits")([{ ...COMMIT, id: "950/tag/v1", tag: "v1" }]);
    const view = render(GetBack, { onclose: vi.fn() });
    await waitFor(() => expect(text(view.getByRole("listitem"))).toContain("Deleted tag, at the commit “hero door”"));
    answerMock("get_commit_back")("v1");
    await fireEvent.click(view.getByRole("button", { name: "Bring back v1" }));
    await waitFor(() => expect(toasts.items.map((t) => t.message)).toContain("The tag v1 is back."));
  });

  it("asks before it replaces a file that changed since", async () => {
    const view = await shown();
    answerMock("undo_discard")(["Config/DefaultEngine.ini"]);
    await fireEvent.click(view.getByRole("button", { name: /^Bring back 2 files/ }));
    const dialog = await waitFor(() => {
      const found = view.container.querySelector<HTMLElement>("dialog[open]");
      expect(found).toBeTruthy();
      return found!;
    });
    expect(text(dialog)).toContain("DefaultEngine.ini has changed since you discarded it.");
    expect(sent("undo_discard_over")).toEqual([]);
    await fireEvent.click(within(dialog).getByRole("button", { name: "Replace it" }));
    await waitFor(() => expect(sent("undo_discard_over")[0]).toMatchObject({ id: DISCARD.id }));
  });

  it("says that nothing is kept, or why it can't tell", async () => {
    const empty = render(GetBack, { onclose: vi.fn() });
    await waitFor(() => expect(empty.getByText("Nothing is kept now.")).toBeTruthy());
    empty.unmount();
    failMock("kept", { kind: "process", message: "the folder can't be read" });
    const broken = render(GetBack, { onclose: vi.fn() });
    await waitFor(() => expect(broken.getByRole("alert")).toBeTruthy());
  });
});
