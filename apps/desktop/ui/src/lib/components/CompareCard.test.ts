import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, answerMock, failMock, holdMock, mockCalls, mockCompare, mockEmitCompareClosed, resetMock } from "../mock";
import { route } from "../route.svelte";
import { repo } from "../stores/repo.svelte";
import { toasts } from "../stores/toast.svelte";
import type { CompareTarget } from "../types";
import CompareCard from "./CompareCard.svelte";

const HERO: CompareTarget = { type: "unstaged", path: "Content/Hero.uasset" };
const DOOR: CompareTarget = { type: "staged", path: "Content/Door.uasset" };
const NAME = "Compare in Unreal Editor";

const sent = (command: string) => mockCalls.filter((c) => c.command === command);
const card = (target: CompareTarget) => render(CompareCard, { props: { target } });
type View = ReturnType<typeof card>;
const button = (view: View, name = NAME) => view.getByRole("button", { name }) as HTMLButtonElement;
const says = (view: View, text: string) => waitFor(() => expect(view.container.textContent).toContain(text));

async function ready(target = HERO) {
  const view = card(target);
  await waitFor(() => expect(button(view).disabled).toBe(false));
  return view;
}

describe("Compare in Unreal Editor", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    route.go("changes");
    await repo.open(MOCK_ROOT);
    mockCalls.length = 0;
  });

  it("offers it once the check is through, and not as the main thing to do", async () => {
    const release = holdMock("compare_check");
    const view = card(HERO);
    expect(button(view).disabled).toBe(true);
    expect(view.container.textContent).toContain(
      "Opens both versions in Unreal Editor; some asset types open as text. This runs the project’s own code, and what you save there changes its files.",
    );
    release();
    await waitFor(() => expect(button(view).disabled).toBe(false));
    expect(button(view).classList.contains("primary")).toBe(false);
    expect(sent("compare_check")[0].args).toEqual({ target: HERO });
  });

  it("starts the editor, says so, and offers no second one", async () => {
    const view = await ready();
    const release = holdMock("compare_open");
    await fireEvent.click(button(view));
    await says(view, "Starting Unreal Editor 5.7… This can take a while.");
    expect(button(view, "Opening…").disabled).toBe(true);
    release();
    await says(view, "A comparison is already open for this project. Close it in Unreal Editor first.");
    expect(button(view).disabled).toBe(true);
    expect(toasts.items.at(-1)).toMatchObject({ tone: "info", message: "Unreal Editor is starting." });
    expect(sent("compare_open")).toHaveLength(1);
  });

  it("offers it again when that editor is closed", async () => {
    failMock("compare_check", { kind: "compare_running", message: "" });
    const view = card(HERO);
    await says(view, "already open");
    mockEmitCompareClosed(repo.summary!.generation - 1);
    expect(sent("compare_check")).toHaveLength(1);
    mockEmitCompareClosed();
    await waitFor(() => expect(button(view).disabled).toBe(false));
  });

  it("names the download and its size, and can stop it", async () => {
    mockCompare({ engine: "5.7.4", download: 3_250_586 });
    const view = await ready();
    const answer = answerMock("compare_prepare");
    await fireEvent.click(button(view));
    await says(view, "Getting the previous version from Git LFS… 3.1 MB");
    await fireEvent.click(button(view, "Cancel"));
    await waitFor(() => expect(button(view).disabled).toBe(false));
    await waitFor(() => expect(sent("cancel_compare")).toHaveLength(1));
    answer({ id: "late", engine: "5.7.4" });
    await new Promise((r) => setTimeout(r));
    expect(sent("compare_open")).toHaveLength(0);
    expect(toasts.items).toHaveLength(0);
  });

  it("stops the download for another file, and opens nothing late", async () => {
    mockCompare({ engine: "5.7.4", download: 10 });
    const view = await ready();
    const answer = answerMock("compare_prepare");
    await fireEvent.click(button(view));
    await says(view, "Getting the previous version");
    await view.rerender({ target: DOOR });
    await waitFor(() => expect(button(view).disabled).toBe(false));
    await waitFor(() => expect(sent("cancel_compare")).toHaveLength(1));
    answer({ id: "late", engine: "5.7.4" });
    await new Promise((r) => setTimeout(r));
    expect(sent("compare_open")).toHaveLength(0);
  });

  it("says that Unreal did not start, also when another file is open by then", async () => {
    const view = await ready();
    const release = holdMock("compare_open");
    await fireEvent.click(button(view));
    await waitFor(() => expect(sent("compare_open")).toHaveLength(1));
    await view.rerender({ target: DOOR });
    await waitFor(() => expect(button(view).disabled).toBe(false));
    failMock("compare_open", { kind: "editor_not_started", message: "x" });
    release();
    await waitFor(() => expect(toasts.items.map((t) => t.message)).toEqual(["Unreal Editor didn't start. x"]));
    expect(button(view).disabled).toBe(false);
  });

  it("stops the download when the person leaves", async () => {
    mockCompare({ engine: "5.7.4", download: 10 });
    const view = await ready();
    answerMock("compare_prepare");
    await fireEvent.click(button(view));
    view.unmount();
    await waitFor(() => expect(sent("cancel_compare")).toHaveLength(1));
  });

  it("goes on with the download when the list is read again", async () => {
    mockCompare({ engine: "5.7.4", download: 10 });
    const view = await ready();
    answerMock("compare_prepare");
    await fireEvent.click(button(view));
    await says(view, "Getting the previous version");
    await view.rerender({ target: { ...HERO } });
    expect(sent("cancel_compare")).toHaveLength(0);
    expect(sent("compare_check")).toHaveLength(1);
    expect(view.container.textContent).toContain("Getting the previous version");
  });

  it("checks again when the list is read again, without a flicker", async () => {
    const view = await ready();
    const release = holdMock("compare_check");
    await view.rerender({ target: { ...HERO } });
    await waitFor(() => expect(sent("compare_check")).toHaveLength(2));
    expect(button(view).disabled).toBe(false);
    release();
  });

  const blocked: [kind: string, message: string, text: string, action: string | null][] = [
    ["engine_not_found", "5.7", "This project uses Unreal Engine 5.7, which wasn't found on this computer.", "Open Settings"],
    ["custom_engine_not_found", "", "This project uses a custom Unreal Engine build that wasn't found on this computer.", "Open Settings"],
    ["no_project", "", "No .uproject file was found above this file, so Unreal Editor can't open it.", null],
    // Their own look waits for a decision; the folder is named all the same.
    ["engine_not_trusted", "D:\\UE", "This project points to an Unreal Engine that isn't registered on this computer: D:\\UE", null],
    ["diff_in_path", "D:\\a-diff", "Unreal Editor can't compare files here, because this path contains “-diff”: D:\\a-diff", null],
    ["one_version", "", "There is only one version, so there is nothing to compare.", null],
  ];
  it.each(blocked)("%s: says what is missing", async (kind, message, text, action) => {
    failMock("compare_check", { kind, message });
    const view = card(HERO);
    await says(view, text);
    expect(view.container.querySelector("[role=status] svg")).not.toBeNull();
    expect(view.queryAllByRole("button").map((b) => b.textContent!.trim())).toEqual(action ? [action] : []);
    if (!action) return;
    await fireEvent.click(button(view, action));
    expect(route.current).toBe("settings");
  });

  const offline = "Couldn't download the previous version. Check your connection and try again.";
  const failed: [kind: string, message: string, text: string, again: boolean][] = [
    ["lfs_download", "x", offline, true],
    ["authentication_failed", "x", "Couldn't download the previous version: the server refused the sign-in. Sign in to it, then try again.", true],
    ["remote_unavailable", "x", offline, true],
    ["timeout", "x", offline, true],
    ["lfs_not_on_server", "x", "The previous version isn't on the Git LFS server.", false],
    ["lfs_missing", "x", "Git LFS isn't installed, so the previous version can't be downloaded.", true],
    ["temp_write", "x", "Couldn't write the temporary copies. Check the free space on this drive.", true],
    ["editor_not_started", "Access is denied.", "Unreal Editor didn't start. Access is denied.", true],
    ["process", "Something else.", "Something else.", true],
  ];
  it.each(failed)("%s: says why it did not work", async (kind, message, text, again) => {
    const view = await ready();
    failMock("compare_prepare", { kind, message });
    await fireEvent.click(button(view));
    await says(view, text);
    expect(view.container.querySelector("[role=status] svg")).not.toBeNull();
    expect(view.queryAllByRole("button")).toHaveLength(again ? 1 : 0);
    // It stays although the list is read again.
    await view.rerender({ target: { ...HERO } });
    expect(sent("compare_check")).toHaveLength(1);
    if (!again) return;
    await fireEvent.click(button(view, "Try again"));
    await waitFor(() => expect(sent("compare_open")).toHaveLength(1));
  });

  it("tries the check again when that was what failed", async () => {
    failMock("compare_check", { kind: "process", message: "git stopped." });
    const view = card(HERO);
    await says(view, "git stopped.");
    await fireEvent.click(button(view, "Try again"));
    await waitFor(() => expect(button(view).disabled).toBe(false));
    expect(sent("compare_prepare")).toHaveLength(0);
  });
});
