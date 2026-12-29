import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, failMock, mockCalls, resetMock } from "../lib/mock";
import { closeMenu } from "../lib/menu";
import { route } from "../lib/route.svelte";
import { branches } from "../lib/stores/branches.svelte";
import { history } from "../lib/stores/history.svelte";
import { repo } from "../lib/stores/repo.svelte";
import { tags } from "../lib/stores/tags.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import Branches from "./Branches.svelte";
import History from "./History.svelte";

const sent = (command: string) => mockCalls.filter((c) => c.command === command).map((c) => c.args);
const tagRow = (name: string) => document.querySelector<HTMLElement>(`[data-tag="${name}"] [data-row-button]`);

async function pick(label: string) {
  const item = [...document.querySelectorAll<HTMLElement>(".ctx .ctx-item")].find((e) => e.textContent!.includes(label))!;
  await fireEvent.click(item);
}

async function unfolded() {
  const view = render(Branches);
  await fireEvent.click(await view.findByRole("button", { name: /Tags · 1/ }));
  await waitFor(() => expect(tagRow("v0.3.0")).toBeTruthy());
  return view;
}

describe("tags", () => {
  beforeEach(async () => {
    resetMock();
    closeMenu(false);
    toasts.clear();
    branches.reset();
    tags.reset();
    await repo.open(MOCK_ROOT);
    await repo.refreshHead();
    route.go("branches");
    mockCalls.length = 0;
  });

  it("are folded in Branches, and lead to their commit in History", async () => {
    const view = render(Branches);
    const fold = await view.findByRole("button", { name: /Tags · 1/ });
    expect(fold.getAttribute("aria-expanded")).toBe("false");
    expect(tagRow("v0.3.0")).toBeNull();
    await fireEvent.click(fold);
    await waitFor(() => expect(tagRow("v0.3.0")).toBeTruthy());
    await fireEvent.dblClick(tagRow("v0.3.0")!);
    expect(route.current).toBe("history");
    view.unmount();
    render(History);
    await waitFor(() => expect(history.selected?.summary).toBe("release: vertical slice 0.3"));
    expect(history.wanted).toBeNull();
  });

  it("are pushed one by one, and deleted only after a question", async () => {
    const view = await unfolded();
    await fireEvent.contextMenu(tagRow("v0.3.0")!);
    await pick("Push tag");
    await waitFor(() => expect(sent("push_tag")).toEqual([{ name: "v0.3.0" }]));
    await waitFor(() => expect(tags.busy).toBe(false));
    failMock("delete_tag", { kind: "invalid_input", message: "`v0.3.0` is on the server too" });
    for (const left of [1, 0]) {
      await fireEvent.keyDown(tagRow("v0.3.0")!, { key: "Delete" });
      const dialog = await view.findByRole("dialog");
      await fireEvent.click(within(dialog).getByRole("button", { name: "Delete tag" }));
      await waitFor(() => expect([tags.busy, tags.list.length]).toEqual([false, left]));
    }
    expect(sent("delete_tag")).toHaveLength(2);
  });

  it("a new branch starts at the commit of the tag", async () => {
    const view = await unfolded();
    await fireEvent.contextMenu(tagRow("v0.3.0")!);
    await pick("New branch from here…");
    const dialog = await view.findByRole("dialog");
    const start = within(dialog).getByLabelText<HTMLSelectElement>("Start from");
    expect(start.selectedOptions[0].textContent).toBe("The tag v0.3.0");
    expect(start.value).toBe(tags.list[0].commit);
  });

  it("the search finds branches and tags, and Esc shows all again", async () => {
    const view = render(Branches);
    await view.findByText("Local · 4");
    await waitFor(() => expect(tags.list).toHaveLength(1));
    await fireEvent.keyDown(window, { key: "k", code: "KeyK", ctrlKey: true });
    const field = view.getByLabelText("Find a branch or tag");
    expect(document.activeElement).toBe(field);
    await fireEvent.input(field, { target: { value: "0.3" } });
    await waitFor(() => expect(tagRow("v0.3.0")).toBeTruthy());
    expect(document.querySelector('[data-branch="main"]')).toBeNull();
    expect(document.querySelector('[data-branch="origin/release/0.3"]')).toBeTruthy();
    await fireEvent.input(field, { target: { value: "nothing like it" } });
    expect(view.getByText(/No branch or tag with/)).toBeTruthy();
    await fireEvent.keyDown(field, { key: "Escape" });
    await waitFor(() => expect(view.getByText("Local · 4")).toBeTruthy());
  });

  it("are made at a commit of History, and a refusal keeps what was typed", async () => {
    const view = render(History);
    await fireEvent.contextMenu(await view.findByRole("button", { name: /docs: level naming rules/ }));
    await pick("New tag here…");
    const dialog = await view.findByRole("dialog");
    const name = within(dialog).getByLabelText("Tag name");
    const make = () => fireEvent.click(within(dialog).getByRole("button", { name: "Make the tag" }));
    await make();
    expect(within(dialog).getByRole("alert").textContent).toBe("Enter a tag name.");
    await fireEvent.input(name, { target: { value: "v0.3.0" } });
    await fireEvent.input(within(dialog).getByLabelText(/^Message/), { target: { value: "Second playable" } });
    await make();
    await waitFor(() => expect(within(dialog).getByRole("alert").textContent).toContain("already"));
    await fireEvent.input(name, { target: { value: "v 0.4" } });
    expect(dialog.textContent).toContain("Will be named v-0.4");
    await make();
    await waitFor(() => expect(dialog.hasAttribute("open")).toBe(false));
    expect(sent("create_tag").at(-1)).toEqual({ name: "v-0.4", commit: history.selected!.id, message: "Second playable" });
  });

  it("a new branch can start at a commit of History", async () => {
    const view = render(History);
    await fireEvent.contextMenu(await view.findByRole("button", { name: /docs: level naming rules/ }));
    const id = history.selected!.id;
    await pick("New branch from here…");
    expect(route.current).toBe("branches");
    view.unmount();
    const { findByRole } = render(Branches);
    const dialog = await findByRole("dialog");
    expect(within(dialog).getByLabelText<HTMLSelectElement>("Start from").value).toBe(id);
  });
});
