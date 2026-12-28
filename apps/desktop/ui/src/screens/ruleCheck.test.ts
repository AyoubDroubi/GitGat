import { fireEvent, render, waitFor, within } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import * as api from "../lib/api";
import { MOCK_ROOT, mockCalls, mockRuleCheck, resetMock } from "../lib/mock";
import { repo } from "../lib/stores/repo.svelte";
import { toasts } from "../lib/stores/toast.svelte";
import RepoFiles from "./RepoFiles.svelte";

const sent = (command: string) => mockCalls.filter((c) => c.command === command);
const dialog = () => within(document.querySelector("dialog[aria-labelledby=check-title]") as HTMLElement);

describe("Check rules", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    await api.createRepoFile("gitignore", "/Saved/\n*.log\n/Saved/\n");
    mockCalls.length = 0;
  });

  it("names each line that does nothing, and takes only the double one out, with Undo", async () => {
    mockRuleCheck({
      rules: 24,
      faults: [
        { kind: "same", line: 3, rule: "/Saved/", asLine: 1 },
        { kind: "folderIgnored", line: 14, rule: "!Saved/keep.txt", folder: "Saved" },
        { kind: "cancelled", line: 17, rule: "*.log", by: 21, with: "!*.log" },
      ],
      idle: ["*.opensdf"],
    });
    const view = render(RepoFiles);
    await fireEvent.click(await view.findByRole("button", { name: "Check rules…" }));
    await waitFor(() => expect(dialog().getByText("3 of 24 rules do not do what they seem to.")).toBeTruthy());
    expect(dialog().getByText("The same as line 1.")).toBeTruthy();
    expect(dialog().getByText("Can’t work: the folder Saved itself is ignored.")).toBeTruthy();
    expect(dialog().getByText("Cancelled by line 21, !*.log.")).toBeTruthy();
    expect(dialog().getByText("*.opensdf")).toBeTruthy();

    await fireEvent.click(dialog().getByRole("button", { name: "Remove line 3" }));
    await waitFor(() => expect(view.getByText(/Removed line 3 from \.gitignore\./)).toBeTruthy());
    expect(sent("remove_rule")[0].args).toMatchObject({ line: 3, rule: "/Saved/" });
    await fireEvent.click(view.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(sent("undo_remove_rule")).toHaveLength(1));
    expect(sent("undo_remove_rule")[0].args).toMatchObject({ before: "/Saved/\n*.log\n/Saved/\n" });
  });

  it("says so when every rule works, and offers to remove nothing", async () => {
    const view = render(RepoFiles);
    await fireEvent.click(await view.findByRole("button", { name: "Check rules…" }));
    await waitFor(() => expect(dialog().getByText("The rule does what it says.")).toBeTruthy());
    expect(dialog().queryByRole("button", { name: /^Remove/ })).toBeNull();
  });
});
