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

  it("shows the same kind and message once within 10 s", () => {
    vi.useFakeTimers();
    const err = { kind: "process", message: "git status failed" };
    toasts.error(err);
    toasts.error({ ...err });
    toasts.error({ ...err });
    expect(toasts.items.filter((t) => t.message === "git status failed")).toHaveLength(1);
    // Another kind with the same text is a different error.
    toasts.error({ kind: "timeout", message: "git status failed" });
    expect(toasts.items).toHaveLength(2);
    vi.advanceTimersByTime(10_001);
    toasts.error(err);
    expect(toasts.items.filter((t) => t.message === "git status failed")).toHaveLength(1);
    expect(toasts.items.at(-1)?.message).toBe("git status failed");
  });
});
