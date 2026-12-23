import { fireEvent, render } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { toasts } from "../stores/toast.svelte";
import Toast from "./Toast.svelte";
import EmptyState from "./EmptyState.svelte";

describe("Toast", () => {
  beforeEach(() => toasts.clear());

  it("shows an error message and dismisses it", async () => {
    toasts.error({ kind: "dirty_worktree", message: "Commit or discard your changes first" });
    const { getByText, getByRole, queryByText } = render(Toast);
    expect(getByText("Commit or discard your changes first")).toBeTruthy();
    await fireEvent.click(getByRole("button", { name: "Dismiss" }));
    expect(queryByText("Commit or discard your changes first")).toBeNull();
  });

  it("never shows the raw kind", () => {
    toasts.error({ kind: "dirty_worktree", message: "Readable text" });
    const { container } = render(Toast);
    expect(container.textContent).not.toContain("dirty_worktree");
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
  it("uses one live region without nested alerts", () => {
    toasts.clear();
    toasts.error({ kind: "x", message: "Broken" });
    const { container } = render(Toast);
    expect(container.querySelectorAll("[aria-live]")).toHaveLength(1);
    expect(container.querySelector("[aria-live] [role='alert'], [aria-live] [role='status']")).toBeNull();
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
    toasts.error(err, bg);
    expect(toasts.items.filter((t) => t.message === "git status failed")).toHaveLength(1);
    expect(toasts.items.at(-1)?.message).toBe("git status failed");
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
    // Bumped to the newest place, with a fresh lifetime.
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
