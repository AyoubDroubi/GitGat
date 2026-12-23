import { render } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import LockBadge from "./LockBadge.svelte";

describe("LockBadge", () => {
  const cases = [
    { props: { state: "lockable" as const }, text: "Lockable" },
    { props: { state: "yours" as const }, text: "Yours" },
    { props: { state: "theirs" as const, owner: "Sara", age: "2h" }, text: "Sara · 2h" },
    { props: { state: "stale" as const, owner: "Omar Saleh", age: "9 days" }, text: "Omar · 9 days" },
  ];

  for (const { props, text } of cases) {
    it(`${props.state}: shows text and an icon, not colour alone`, () => {
      const { container } = render(LockBadge, props);
      const badge = container.querySelector(".lock");
      expect(badge).not.toBeNull();
      expect(badge?.textContent).toContain(text);
      expect(badge?.querySelector("svg")).not.toBeNull();
      expect(badge?.classList.contains(props.state)).toBe(true);
    });
  }

  it("names the owner for screen readers", () => {
    const { container } = render(LockBadge, { state: "theirs", owner: "Sara", age: "2h" });
    expect(container.textContent).toContain("Locked by");
    expect(container.textContent).toContain("Sara");
  });

  it("theirs without an age shows only the owner", () => {
    const { container } = render(LockBadge, { state: "theirs", owner: "Omar" });
    expect(container.querySelector(".lock")?.textContent).toContain("Omar");
    expect(container.querySelector(".lock")?.textContent).not.toContain("·");
  });

  it("stale is a teammate's lock held too long, with a clock icon instead of the lock", () => {
    const { container: stale } = render(LockBadge, { state: "stale", owner: "Omar Saleh", age: "9 days" });
    const { container: theirs } = render(LockBadge, { state: "theirs", owner: "Omar Saleh", age: "9 days" });
    const badge = stale.querySelector(".lock") as HTMLElement;
    expect(badge.title).toBe("Locked by Omar Saleh for 9 days, held too long");
    expect(badge.textContent).toContain("Locked by");
    expect(badge.textContent).toContain("(Omar Saleh)");
    expect(badge.textContent).toContain("held too long");
    expect(badge.querySelector("svg")?.innerHTML).not.toBe(theirs.querySelector(".lock svg")?.innerHTML);
  });
});
