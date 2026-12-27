import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import App from "./App.svelte";
import { MOCK_ROOT, mockCalls, resetMock } from "./lib/mock";
import { route } from "./lib/route.svelte";
import { repo } from "./lib/stores/repo.svelte";

describe("The window is not a web page", () => {
  beforeEach(async () => {
    resetMock();
    route.go("changes");
    await repo.open(MOCK_ROOT);
  });

  it("a right click opens no browser menu, except in a text field", async () => {
    const { container, getByLabelText } = render(App);
    // fireEvent answers false when the event was cancelled.
    expect(await fireEvent.contextMenu(container.querySelector("main")!)).toBe(false);
    const summary = await waitFor(() => getByLabelText(/^Summary/));
    expect(await fireEvent.contextMenu(summary)).toBe(true);
  });

  it("F5 reads the status again and keeps what was typed", async () => {
    const { getByLabelText } = render(App);
    const summary = (await waitFor(() => getByLabelText(/^Summary/))) as HTMLInputElement;
    await fireEvent.input(summary, { target: { value: "half a message" } });
    const reads = () => mockCalls.filter((c) => c.command === "get_status").length;
    const before = reads();
    expect(await fireEvent.keyDown(window, { key: "F5" })).toBe(false);
    await waitFor(() => expect(reads()).toBeGreaterThan(before));
    expect(summary.value).toBe("half a message");
  });

  it("its title names the repository and the branch", async () => {
    render(App);
    await waitFor(() => expect(document.title).toBe("ShafaqGame · feature/hero-level · Barrage Gate"));
    repo.summary = { ...repo.summary!, branch: null, detachedAt: "1a2b3c4" };
    await waitFor(() => expect(document.title).toBe("ShafaqGame · 1a2b3c4 · Barrage Gate"));
    repo.close();
    await waitFor(() => expect(document.title).toBe("Barrage Gate"));
  });

  it("Ctrl+F goes to the filter, like Ctrl+K", async () => {
    const { container } = render(App);
    const filter = await waitFor(() => {
      const found = container.querySelector<HTMLInputElement>('input[aria-label="Filter files"]');
      expect(found).not.toBeNull();
      return found!;
    });
    await fireEvent.keyDown(window, { key: "f", ctrlKey: true });
    expect(document.activeElement).toBe(filter);
  });
});
