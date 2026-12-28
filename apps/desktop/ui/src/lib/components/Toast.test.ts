import { fireEvent, render } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MOCK_ROOT, mockCalls, resetMock } from "../mock";
import { repo } from "../stores/repo.svelte";
import { toasts } from "../stores/toast.svelte";
import Toast from "./Toast.svelte";
import EmptyState from "./EmptyState.svelte";

describe("Toast", () => {
  beforeEach(() => toasts.clear());

  it("shows an error message and dismisses it", async () => {
    toasts.error({ kind: "dirty_worktree", message: "Commit or discard your changes first" });
    const { getByText, getByRole, queryByText } = render(Toast);
    expect(getByText("Commit or discard your changes first")).toBeTruthy();
    await fireEvent.click(getByRole("button", { name: "Close" }));
    expect(queryByText("Commit or discard your changes first")).toBeNull();
  });

  it("never shows the raw kind", () => {
    toasts.error({ kind: "dirty_worktree", message: "Readable text" });
    const { container } = render(Toast);
    expect(container.textContent).not.toContain("dirty_worktree");
  });
});

describe("a full stack of messages", () => {
  beforeEach(() => toasts.clear());

  it("lets short messages go before an error that nobody has closed", () => {
    toasts.error({ kind: "process", message: "The push failed" });
    for (let i = 1; i <= 5; i++) toasts.info(`Path ${i} copied`);
    const shown = toasts.items.map((t) => t.message);
    expect(shown).toContain("The push failed");
    expect(shown).toContain("Path 5 copied");
    expect(shown).toHaveLength(4);
  });

  it("drops the oldest when all are errors", () => {
    for (let i = 1; i <= 5; i++) toasts.error({ kind: "process", message: `Error ${i}` });
    expect(toasts.items.map((t) => t.message)).toEqual(["Error 2", "Error 3", "Error 4", "Error 5"]);
  });
});

describe("EmptyState", () => {
  it("renders title, body and action", async () => {
    let clicked = 0;
    const { getByText, getByRole } = render(EmptyState, {
      title: "No repository open",
      body: "Open a local repository to get started.",
      actionLabel: "Open repository",
      onaction: () => clicked++,
    });
    expect(getByText("No repository open")).toBeTruthy();
    await fireEvent.click(getByRole("button", { name: "Open repository" }));
    expect(clicked).toBe(1);
  });
});

describe("Toast live region", () => {
  beforeEach(() => toasts.clear());

  it("says an error at once, and only once", () => {
    toasts.error({ kind: "x", message: "Broken" });
    const { container, getByRole } = render(Toast);
    expect(getByRole("alert").textContent).toContain("Broken");
    expect(container.querySelector("[aria-live] [role='alert'], [role='alert'] [aria-live]")).toBeNull();
  });

  it("says the rest when there is a pause", () => {
    toasts.success("Pushed");
    toasts.info("Cancelled");
    const { container, queryByRole } = render(Toast);
    expect(queryByRole("alert")).toBeNull();
    const polite = container.querySelector("[aria-live='polite']")!;
    expect(polite.textContent).toContain("Pushed");
    expect(polite.textContent).toContain("Cancelled");
  });

  it("keeps the newest message lowest, whatever its kind", () => {
    toasts.error({ kind: "x", message: "Broken" });
    toasts.success("Pushed");
    const { container } = render(Toast);
    const order = (words: string) =>
      Number([...container.querySelectorAll<HTMLElement>(".toast")].find((t) => t.textContent!.includes(words))!.style.order);
    expect(order("Pushed")).toBeGreaterThan(order("Broken"));
  });
});

describe("how long a message stays", () => {
  beforeEach(() => {
    toasts.clear();
    vi.useFakeTimers();
  });
  afterEach(() => vi.useRealTimers());

  it("a short error stays until it is closed", () => {
    toasts.error({ kind: "x", message: "Broken" });
    vi.advanceTimersByTime(600_000);
    expect(toasts.items).toHaveLength(1);
  });

  it("a done message goes by itself", () => {
    toasts.success("Pushed");
    vi.advanceTimersByTime(3_900);
    expect(toasts.items).toHaveLength(1);
    vi.advanceTimersByTime(200);
    expect(toasts.items).toHaveLength(0);
  });

  it("the time stops under the pointer and goes on after it", async () => {
    toasts.success("Pushed");
    const { container } = render(Toast);
    vi.advanceTimersByTime(3_000);
    await fireEvent.pointerEnter(container.querySelector(".toast")!);
    vi.advanceTimersByTime(60_000);
    expect(toasts.items).toHaveLength(1);
    await fireEvent.pointerLeave(container.querySelector(".toast")!);
    vi.advanceTimersByTime(900);
    expect(toasts.items).toHaveLength(1);
    vi.advanceTimersByTime(200);
    expect(toasts.items).toHaveLength(0);
  });

  it("the time stops while a button in it has the focus, also when the pointer leaves", async () => {
    toasts.success("Pushed");
    const { container, getByRole } = render(Toast);
    const close = getByRole("button", { name: "Close" });
    await fireEvent.focusIn(close);
    await fireEvent.pointerEnter(container.querySelector(".toast")!);
    await fireEvent.pointerLeave(container.querySelector(".toast")!);
    vi.advanceTimersByTime(60_000);
    expect(toasts.items).toHaveLength(1);
    await fireEvent.focusOut(close);
    vi.advanceTimersByTime(4_100);
    expect(toasts.items).toHaveLength(0);
  });
});

describe("Toast de-duplication", () => {
  beforeEach(() => toasts.clear());
  afterEach(() => vi.useRealTimers());

  it("background errors: the same kind and message shows once within 10 s", () => {
    vi.useFakeTimers();
    const err = { kind: "process", message: "git status failed" };
    const bg = { background: true };
    toasts.error(err, bg);
    toasts.error({ ...err }, bg);
    toasts.error({ ...err }, bg);
    expect(toasts.items.filter((t) => t.message === "git status failed")).toHaveLength(1);
    // Another kind with the same text is a different error.
    toasts.error({ kind: "timeout", message: "git status failed" }, bg);
    expect(toasts.items).toHaveLength(2);
    vi.advanceTimersByTime(10_001);
    const before = toasts.items.map((t) => t.id);
    toasts.error(err, bg);
    // The one still on screen takes the newest place instead of standing twice.
    expect(toasts.items).toHaveLength(2);
    expect(before).not.toContain(toasts.items.at(-1)?.id);
  });

  it("user-initiated repeats always show: a visible identical toast is bumped, not stacked", () => {
    vi.useFakeTimers();
    const err = { kind: "busy", message: "A pull is in progress" };
    toasts.error(err);
    const first = toasts.items[0].id;
    toasts.info("Fetched");
    vi.advanceTimersByTime(7_000);
    toasts.error({ ...err });
    const same = toasts.items.filter((t) => t.message === err.message);
    expect(same).toHaveLength(1);
    expect(same[0].id).not.toBe(first);
    // Bumped to the newest place.
    expect(toasts.items.at(-1)?.message).toBe(err.message);
    vi.advanceTimersByTime(7_000);
    expect(toasts.items.some((t) => t.message === err.message)).toBe(true);
  });

  it("a user-initiated repeat shows again after the first was dismissed, even within 10 s", () => {
    vi.useFakeTimers();
    const err = { kind: "busy", message: "A pull is in progress" };
    toasts.error(err);
    toasts.dismiss(toasts.items[0].id);
    vi.advanceTimersByTime(1_000);
    toasts.error({ ...err });
    expect(toasts.items.filter((t) => t.message === err.message)).toHaveLength(1);
  });

  it("a background repeat of an error the user just saw is dropped", () => {
    vi.useFakeTimers();
    const err = { kind: "process", message: "git status failed" };
    toasts.error(err);
    toasts.dismiss(toasts.items[0].id);
    toasts.error({ ...err }, { background: true });
    expect(toasts.items).toHaveLength(0);
  });
});

describe("a path that is too long for Windows", () => {
  const long = {
    kind: "path_too_long",
    message:
      "A path is too long for Windows, which stops at 260 characters. Allow long paths in this repository with `git config core.longpaths true`, then try again.",
  };

  beforeEach(async () => {
    toasts.clear();
    resetMock();
    await repo.open(MOCK_ROOT);
  });

  it("has a button in place of the command", async () => {
    toasts.error(long);
    const { getByRole, container } = render(Toast);
    expect(container.textContent).not.toContain("git config");
    await fireEvent.click(getByRole("button", { name: "Allow long paths" }));
    await vi.waitFor(() => expect(container.textContent).toContain("Long paths are allowed in this repository. Try again."));
    expect(mockCalls.filter((c) => c.command === "allow_long_paths")).toHaveLength(1);
    expect(toasts.items.some((t) => t.tone === "error")).toBe(false);
  });

  it("offers nothing for a repository that is no longer open", async () => {
    toasts.error({ message: `Other: ${long.message}` });
    expect(toasts.items[0].action).toBeUndefined();
    toasts.error(long);
    toasts.dismissLeftFiles();
    expect(toasts.items).toHaveLength(1);
  });
});
