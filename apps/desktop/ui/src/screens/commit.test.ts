import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, expect, it } from "vitest";
import { MOCK_ROOT, mockCalls, mockCommitHelp, resetMock } from "../lib/mock";
import { changes } from "../lib/stores/changes.svelte";
import { drafts } from "../lib/stores/drafts.svelte";
import { repo } from "../lib/stores/repo.svelte";
import Changes from "./Changes.svelte";

beforeEach(() => {
  resetMock();
  drafts.clear();
  changes.filter = "";
});

it("saves who commits for this repository, and lets the commit through", async () => {
  mockCommitHelp({ name: null, email: null });
  await repo.open(MOCK_ROOT);
  await changes.refresh();
  const view = render(Changes);
  await fireEvent.input(await view.findByLabelText("Name"), { target: { value: "Sara" } });
  await fireEvent.input(view.getByLabelText("E-mail"), { target: { value: "sara@example.com" } });
  await fireEvent.click(view.getByRole("button", { name: "Save for this repository" }));
  await waitFor(() => expect(view.queryByLabelText("E-mail")).toBeNull());
  expect(mockCalls.find((c) => c.command === "set_identity")?.args).toMatchObject({ name: "Sara", email: "sara@example.com" });
  await fireEvent.input(view.getByLabelText("Summary"), { target: { value: "x" } });
  expect((view.getByRole("button", { name: /^Commit \d/ }) as HTMLButtonElement).disabled).toBe(false);
});

it("suggests a summary from the staged files", async () => {
  await repo.open(MOCK_ROOT);
  await changes.refresh();
  const view = render(Changes);
  const summary = view.getByLabelText("Summary") as HTMLInputElement;
  await fireEvent.keyDown(summary, { key: "Tab" });
  expect(summary.value).toMatch(/^(Add|Update|Delete) \S+/);
});
