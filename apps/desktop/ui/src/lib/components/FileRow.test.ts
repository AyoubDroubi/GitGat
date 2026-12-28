import { fireEvent, render } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import FileRow from "./FileRow.svelte";

function base(overrides: Record<string, unknown> = {}) {
  return {
    path: "Docs/Levels/مستوى_الكهف.md",
    status: "?",
    side: "unstaged" as const,
    checked: false,
    selected: false,
    ontoggle: vi.fn(),
    onselect: vi.fn(),
    ...overrides,
  };
}

describe("FileRow", () => {
  it("renders the Arabic file name and its folder inside <bdi>", () => {
    const { container } = render(FileRow, base());
    const bdis = [...container.querySelectorAll("bdi")].map((b) => b.textContent);
    expect(bdis).toContain("مستوى_الكهف.md");
    expect(bdis).toContain("Docs/Levels/");
  });

  it("keeps the full path as the row title", () => {
    const { container } = render(FileRow, base());
    expect(container.querySelector("[title='Docs/Levels/مستوى_الكهف.md']")).not.toBeNull();
  });

  it("toggles stage when Space is pressed on the focused row", async () => {
    const props = base();
    const { getByRole } = render(FileRow, props);
    const main = getByRole("button", { name: /مستوى_الكهف\.md/ });
    main.focus();
    await fireEvent.keyDown(main, { key: " " });
    expect(props.ontoggle).toHaveBeenCalledTimes(1);
  });

  it("selects on click and toggles from the checkbox", async () => {
    const props = base({ path: "Config/DefaultEngine.ini", status: "M" });
    const { getByRole } = render(FileRow, props);
    await fireEvent.click(getByRole("button", { name: /DefaultEngine\.ini/ }));
    expect(props.onselect).toHaveBeenCalledTimes(1);
    await fireEvent.click(getByRole("checkbox"));
    expect(props.ontoggle).toHaveBeenCalledTimes(1);
  });

  it("toggles on a double click, but not while staging is blocked", async () => {
    const props = base({ path: "Config/DefaultEngine.ini", status: "M" });
    const { getByRole, rerender } = render(FileRow, props);
    await fireEvent.dblClick(getByRole("button", { name: /DefaultEngine\.ini/ }));
    expect(props.ontoggle).toHaveBeenCalledTimes(1);
    // The box counts its clicks itself.
    await fireEvent.dblClick(getByRole("checkbox"));
    expect(props.ontoggle).toHaveBeenCalledTimes(1);
    await rerender({ ...props, disabledReason: "Locked by Sara" });
    await fireEvent.dblClick(getByRole("button", { name: /DefaultEngine\.ini/ }));
    expect(props.ontoggle).toHaveBeenCalledTimes(1);
  });

  it("disables the checkbox with the reason as its label", () => {
    const { getByRole } = render(
      FileRow,
      base({
        path: "Content/Blueprints/AI/BP_Enemy_Archer.uasset",
        status: "M",
        disabledReason: "Cannot stage — locked by Sara",
      }),
    );
    const box = getByRole("checkbox") as HTMLInputElement;
    expect(box.disabled).toBe(true);
    expect(box.getAttribute("aria-label")).toBe("Cannot stage — locked by Sara");
  });

  it("shows the Lockable chip for a lockable file", () => {
    const { getByText } = render(
      FileRow,
      base({ path: "Content/Materials/M_Stone.uasset", status: "M", lock: { state: "lockable" } }),
    );
    expect(getByText("Lockable")).toBeTruthy();
  });
});
