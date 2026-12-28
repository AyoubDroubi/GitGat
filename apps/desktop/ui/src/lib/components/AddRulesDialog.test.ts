import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, expect, it } from "vitest";
import { MOCK_ROOT, failMock, holdMock, mockCalls, resetMock } from "../mock";
import { repo } from "../stores/repo.svelte";
import { toasts } from "../stores/toast.svelte";
import AddRulesDialog from "./AddRulesDialog.svelte";

beforeEach(async () => {
  resetMock();
  repo.close();
  await repo.open(MOCK_ROOT);
  mockCalls.length = 0;
});

it("says what a rule with ! is for, and does not count what it hides", async () => {
  const view = render(AddRulesDialog, { rules: [".env.*", "!.env.example"], onclose: () => {}, onadded: () => {} });
  const row = (rule: string) => within(view.getByText(rule).closest("li") as HTMLElement);
  await waitFor(() => expect(row(".env.*").getByText(/^Hides \d+ new files?\.$/)).toBeTruthy());
  expect(row("!.env.example").getByText("Keeps this visible. Without it, the rules above it can hide it.")).toBeTruthy();
  expect(row("!.env.example").queryByText(/Hides|Counting/)).toBeNull();
  expect(mockCalls.filter((c) => c.command === "preview_rules").map((c) => c.args.text)).toEqual([".env.*"]);
});

it("a failure after it was closed is told in a message", async () => {
  toasts.clear();
  const props = { rules: [".env.*"] as string[] | null, onclose: () => {}, onadded: () => {} };
  const view = render(AddRulesDialog, props);
  const release = holdMock("add_rules");
  failMock("add_rules", { kind: "io", message: "the file is read-only" });
  await fireEvent.click(await view.findByRole("button", { name: "Add 1 rule" }));
  await view.rerender({ ...props, rules: null });
  release();
  await waitFor(() => expect(toasts.items.some((t) => t.tone === "error")).toBe(true));
});

it("opens with Cancel in focus", async () => {
  const view = render(AddRulesDialog, { rules: [".env.*"], onclose: () => {}, onadded: () => {} });
  await waitFor(() => expect(document.activeElement).toBe(view.getByRole("button", { name: "Cancel" })));
});
