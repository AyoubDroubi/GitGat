import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, MOCK_TOOLS_ROOT, failMock, mockCalls, mockStartable, resetMock } from "../mock";
import { repo } from "../stores/repo.svelte";
import { toasts } from "../stores/toast.svelte";
import StartRepoDialog from "./StartRepoDialog.svelte";

const sent = (command: string) => mockCalls.filter((c) => c.command === command);
const NO_REPOSITORY = { kind: "not_a_repository", message: "not a git repository" };

describe("Start a repository here", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    repo.startable = null;
    await repo.open(MOCK_ROOT);
    mockCalls.length = 0;
  });

  it("asks for an Unreal project without Git, writes what is ticked, and opens it", async () => {
    mockStartable(MOCK_TOOLS_ROOT, { hasIgnore: true, hasAttributes: false });
    failMock("open_repo", NO_REPOSITORY);
    const view = render(StartRepoDialog);
    expect(await repo.open(MOCK_TOOLS_ROOT)).toBe(false);
    expect(toasts.items).toHaveLength(0);
    await waitFor(() => expect(view.getByText("Start a repository here?")).toBeTruthy());
    expect(view.getByText("There is a .gitignore already. It stays as it is.")).toBeTruthy();
    expect(sent("start_repo")).toEqual([]);

    await fireEvent.click(view.getByRole("button", { name: "Start repository" }));
    await waitFor(() => expect(repo.summary?.root).toBe(MOCK_TOOLS_ROOT));
    expect(sent("start_repo")[0].args).toMatchObject({ path: MOCK_TOOLS_ROOT, leaveOut: false, protect: true });
    expect(repo.startable).toBeNull();
  });

  it("changes nothing on Cancel, and another folder gets the plain error", async () => {
    mockStartable("D:\\Hero", { hasIgnore: false, hasAttributes: false });
    const view = render(StartRepoDialog);
    await repo.open("D:\\Hero");
    await fireEvent.click(await view.findByRole("button", { name: "Cancel" }));
    expect(repo.startable).toBeNull();
    expect(sent("start_repo")).toEqual([]);
    await repo.open("D:\\notes");
    expect(repo.startable).toBeNull();
    expect(toasts.items).toHaveLength(1);
  });
});
