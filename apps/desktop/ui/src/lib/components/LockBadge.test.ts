import { render } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import LockBadge from "./LockBadge.svelte";

describe("LockBadge", () => {
  const cases = [
    { props: { state: "lockable" as const }, text: "Lockable" },
    { props: { state: "yours" as const }, text: "Yours" },
    { props: { state: "theirs" as const, owner: "Sara", age: "2h" }, text: "Sara · 2h" },
    { props: { state: "stale" as const }, text: "Stale" },
  ];

  for (const { props, text } of cases) {
    it(`${props.state}: shows text and a lock icon, not colour alone`, () => {
      const { container } = render(LockBadge, props);
      const badge = container.querySelector(".badge");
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
    expect(container.querySelector(".badge")?.textContent).toContain("Omar");
    expect(container.querySelector(".badge")?.textContent).not.toContain("·");
  });
});
