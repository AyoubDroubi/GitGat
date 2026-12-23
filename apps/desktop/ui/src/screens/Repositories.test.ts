import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { resetMock } from "../lib/mock";
import { repo } from "../lib/stores/repo.svelte";
import { route } from "../lib/route.svelte";
import Repositories from "./Repositories.svelte";

describe("Repositories screen", () => {
  beforeEach(async () => {
    resetMock();
    repo.close();
    await repo.loadRecents();
  });

  it("lists recents and marks a missing folder", async () => {
    const { getByText, getAllByText } = render(Repositories);
    await waitFor(() => expect(getByText("ShafaqGame")).toBeTruthy());
    expect(getAllByText("Folder missing").length).toBe(1);
  });

  it("a missing recent cannot be opened", async () => {
    const { getByRole } = render(Repositories);
    const missing = getByRole("button", { name: /PrototypeVR/ }) as HTMLButtonElement;
    expect(missing.disabled).toBe(true);
  });

  it("opening a recent switches to Changes", async () => {
    route.go("repositories");
    const { getByRole } = render(Repositories);
    await fireEvent.click(getByRole("button", { name: /ShafaqGame/ }));
    await waitFor(() => expect(route.current).toBe("changes"));
    expect(repo.summary?.name).toBe("ShafaqGame");
  });

  it("shows the Open folder action", () => {
    const { getAllByRole } = render(Repositories);
    expect(getAllByRole("button", { name: "Open folder" }).length).toBeGreaterThan(0);
  });
});
