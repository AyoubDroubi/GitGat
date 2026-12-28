import { render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, expect, it } from "vitest";
import { MOCK_ROOT, mockCalls, resetMock } from "../mock";
import { repo } from "../stores/repo.svelte";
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

it("opens with Cancel in focus", async () => {
  const view = render(AddRulesDialog, { rules: [".env.*"], onclose: () => {}, onadded: () => {} });
  await waitFor(() => expect(document.activeElement).toBe(view.getByRole("button", { name: "Cancel" })));
});
