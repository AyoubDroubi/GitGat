import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, mockCalls, resetMock } from "../lib/mock";
import { repo } from "../lib/stores/repo.svelte";
import RepoFiles from "./RepoFiles.svelte";

describe("Try a file: paths while typing", () => {
  beforeEach(async () => {
    resetMock();
    await repo.open(MOCK_ROOT);
    mockCalls.length = 0;
  });

  it("offers what is in the folder, and nothing for a rule", async () => {
    const view = render(RepoFiles);
    const field = await view.findByLabelText("File, folder or rule");
    const offered = () => [...view.container.querySelectorAll("#try-paths option")].map((o) => o.getAttribute("value"));
    await fireEvent.input(field, { target: { value: "content/m" } });
    await waitFor(() => expect(offered()).toEqual(["Content/Maps/"]));
    await fireEvent.input(field, { target: { value: "*.tmp" } });
    await waitFor(() => expect(offered()).toEqual([]));
    expect(mockCalls.filter((c) => c.command === "paths_like").map((c) => c.args.typed)).toEqual(["content/m"]);
  });
});
