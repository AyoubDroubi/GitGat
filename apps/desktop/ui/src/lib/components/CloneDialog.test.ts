import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, answerMock, failMock, holdMock, mockCalls, resetMock } from "../mock";
import { route } from "../route.svelte";
import { repo } from "../stores/repo.svelte";
import { toasts } from "../stores/toast.svelte";
import CloneDialog, { cloneDialog, nameIn } from "./CloneDialog.svelte";

const sent = (command: string) => mockCalls.filter((c) => c.command === command);
const ADDRESS = "https://team@dev.azure.com/team/Game/_git/My%20Game";

describe("Clone a repository", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    repo.close();
    route.go("repositories");
    await repo.loadRecents();
    cloneDialog.open = false;
  });

  async function show() {
    const view = render(CloneDialog);
    cloneDialog.open = true;
    const address = (await view.findByLabelText("Address")) as HTMLInputElement;
    const folder = view.getByLabelText("Folder") as HTMLInputElement;
    return { ...view, address, folder, go: () => fireEvent.click(view.getByRole("button", { name: "Clone" })) };
  }

  it("takes the name of the folder from the address", () => {
    expect(nameIn(ADDRESS)).toBe("My Game");
    expect(nameIn("git@example.invalid:team/game.git")).toBe("game");
    expect(nameIn("https://example.invalid/team/game.git/")).toBe("game");
    expect(nameIn("D:\\Servers\\game.git")).toBe("game");
    expect(nameIn("https://example.invalid/100%")).toBe("100%");
    expect(nameIn("https://example.invalid/a%2F..%2Fb")).toBe("a..b");
    expect(nameIn("")).toBe("");
  });

  it("puts the folder beside the last one, and leaves alone what the person typed", async () => {
    const { address, folder, getByRole } = await show();
    expect((getByRole("button", { name: "Clone" }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.input(address, { target: { value: ADDRESS } });
    const parent = MOCK_ROOT.replace(/[\\/][^\\/]+$/, "");
    expect(folder.value).toBe(`${parent}\\My Game`);
    await fireEvent.input(folder, { target: { value: "E:\\Mine" } });
    await fireEvent.input(address, { target: { value: "https://example.invalid/other.git" } });
    expect(folder.value).toBe("E:\\Mine");
    // A chosen folder holds the new one.
    await fireEvent.click(getByRole("button", { name: "Choose…" }));
    await waitFor(() => expect(folder.value).toBe(`${MOCK_ROOT}\\other`));
  });

  it("says how far it is, and opens the repository at the end", async () => {
    const release = holdMock("clone_repo");
    const { address, folder, go, findByText, findByRole, getByRole } = await show();
    await fireEvent.input(address, { target: { value: ADDRESS } });
    await fireEvent.input(folder, { target: { value: MOCK_ROOT } });
    await go();
    await findByRole("heading", { name: "Cloning ShafaqGame" });
    answerMock("clone_progress")({ step: "receivingAssets", percent: 30, done: 412, total: 1390, bytes: 2.1 * 1024 ** 3 });
    await findByText("Receiving large files: 412 of 1,390 files, 2.1 GB");
    expect(getByRole("progressbar").getAttribute("aria-valuenow")).toBe("30");
    release();
    await waitFor(() => expect(route.current).toBe("changes"));
    expect(sent("clone_repo")[0].args).toEqual({ address: ADDRESS, path: MOCK_ROOT });
    expect(repo.summary?.root).toBe(MOCK_ROOT);
    expect(cloneDialog.open).toBe(false);
  });

  it("a failure is told in the dialog, and Try again goes back with what was typed", async () => {
    failMock("clone_repo", { kind: "process", message: "repository not found" });
    const { address, folder, go, findByText, getByRole, getByLabelText } = await show();
    await fireEvent.input(address, { target: { value: ADDRESS } });
    await fireEvent.input(folder, { target: { value: MOCK_ROOT } });
    await go();
    await findByText("The clone did not finish");
    await findByText("repository not found");
    expect(repo.summary).toBeNull();
    await fireEvent.click(getByRole("button", { name: "Try again" }));
    expect((getByLabelText("Address") as HTMLInputElement).value).toBe(ADDRESS);
    expect(sent("clone_repo")).toHaveLength(1);
  });

  it("Cancel stops it and closes without a complaint", async () => {
    const release = holdMock("clone_repo");
    const { address, folder, go, getByRole, findByRole } = await show();
    await fireEvent.input(address, { target: { value: ADDRESS } });
    await fireEvent.input(folder, { target: { value: MOCK_ROOT } });
    await go();
    await fireEvent.click(await findByRole("button", { name: "Cancel" }));
    expect((getByRole("button", { name: "Cancelling…" }) as HTMLButtonElement).disabled).toBe(true);
    await waitFor(() => expect(sent("cancel_clone")).toHaveLength(1));
    failMock("clone_repo", { kind: "cancelled", message: "cancelled" });
    release();
    await waitFor(() => expect(cloneDialog.open).toBe(false));
    expect(repo.summary).toBeNull();
    expect(toasts.items.map((t) => t.message)).toEqual(["Clone cancelled. Nothing was left on the disk."]);
  });

  it("opens the repository also when some assets did not arrive, and says why", async () => {
    answerMock("clone_repo")({ lacking: [], failed: { kind: "network", message: "the connection ended" } });
    const { address, folder, go } = await show();
    await fireEvent.input(address, { target: { value: ADDRESS } });
    await fireEvent.input(folder, { target: { value: MOCK_ROOT } });
    await go();
    await waitFor(() => expect(route.current).toBe("changes"));
    expect(toasts.items.some((t) => t.message.startsWith("The repository is there, but not all large files are:"))).toBe(true);
  });
});
