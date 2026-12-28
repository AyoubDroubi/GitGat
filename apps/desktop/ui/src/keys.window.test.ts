import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import App from "./App.svelte";
import { keysDialog } from "./lib/components/KeysDialog.svelte";
import { MOCK_ROOT, resetMock } from "./lib/mock";
import { route } from "./lib/route.svelte";
import { repo } from "./lib/stores/repo.svelte";

describe("the keys of the window", () => {
  beforeEach(async () => {
    resetMock();
    keysDialog.open = false;
    route.go("changes");
    await repo.open(MOCK_ROOT);
  });

  const list = () => document.querySelector<HTMLDialogElement>('dialog[aria-labelledby="keys-title"]');

  it("lists every key on F1 and on ?, and closes", async () => {
    const { container } = render(App);
    expect(list()?.open ?? false).toBe(false);
    expect(await fireEvent.keyDown(window, { key: "F1" })).toBe(false);
    await waitFor(() => expect(list()?.open).toBe(true));
    const text = list()!.textContent!.replace(/\s+/g, " ");
    for (const part of ["Keyboard shortcuts", "Ctrl Enter", "Space", "Shift F10", "Delete", "F5"]) expect(text).toContain(part);
    await fireEvent.click(within(list()!).getByRole("button", { name: "Close" }));
    expect(list()?.open ?? false).toBe(false);
    await fireEvent.keyDown(container.querySelector("main")!, { key: "?", shiftKey: true });
    await waitFor(() => expect(list()?.open).toBe(true));
  });

  it("leaves a question mark in a text alone", async () => {
    const { getByLabelText } = render(App);
    const summary = await waitFor(() => getByLabelText(/^Summary/));
    expect(await fireEvent.keyDown(summary, { key: "?", shiftKey: true })).toBe(true);
    expect(list()?.open ?? false).toBe(false);
  });

  it("goes to a screen with Ctrl and its number, on any keyboard layout", async () => {
    render(App);
    expect(await fireEvent.keyDown(window, { key: "2", code: "Digit2", ctrlKey: true })).toBe(false);
    expect(route.current).toBe("history");
    await fireEvent.keyDown(window, { key: "٤", code: "Digit4", ctrlKey: true });
    expect(route.current).toBe("assets");
    // AltGr types characters: it arrives as Ctrl with Alt.
    await fireEvent.keyDown(window, { key: "@", code: "Digit2", ctrlKey: true, altKey: true });
    await fireEvent.keyDown(window, { key: "8", code: "Digit8", ctrlKey: true });
    expect(route.current).toBe("assets");
  });

  it("goes nowhere while a question is open", async () => {
    render(App);
    await fireEvent.keyDown(window, { key: "F1" });
    await waitFor(() => expect(list()?.open).toBe(true));
    await fireEvent.keyDown(window, { key: "2", code: "Digit2", ctrlKey: true });
    expect(route.current).toBe("changes");
  });

  it("opens from Settings too", async () => {
    route.go("settings");
    const { getByRole } = render(App);
    await fireEvent.click(getByRole("button", { name: "Keyboard shortcuts" }));
    await waitFor(() => expect(list()?.open).toBe(true));
  });

  it("opens the list of branches with Ctrl+B, and closes it again", async () => {
    const { queryByRole } = render(App);
    const field = () => queryByRole("combobox", { name: "Find a branch" });
    expect(await fireEvent.keyDown(window, { key: "b", code: "KeyB", ctrlKey: true })).toBe(false);
    await waitFor(() => expect(field()).toBeTruthy());
    await fireEvent.keyDown(window, { key: "b", code: "KeyB", ctrlKey: true });
    await waitFor(() => expect(field()).toBeNull());
  });
});
