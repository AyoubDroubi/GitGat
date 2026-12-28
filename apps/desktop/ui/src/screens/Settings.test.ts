import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import pkg from "../../package.json";
import { MOCK_ROOT, mockCalls, mockGitCase, mockToolVersions, resetMock } from "../lib/mock";
import { repo } from "../lib/stores/repo.svelte";
import { theme } from "../lib/theme.svelte";
import Settings from "./Settings.svelte";

describe("Settings screen", () => {
  it("shows the version of the app", () => {
    expect(render(Settings).getByText(`Barrage Gate ${pkg.version}`)).toBeTruthy();
  });

  beforeEach(async () => {
    resetMock();
    theme.apply("dark");
    await repo.open(MOCK_ROOT);
    mockCalls.length = 0;
  });

  it("shows the git and git-lfs versions", async () => {
    const { getByText } = render(Settings);
    await waitFor(() => expect(getByText("2.47.1.windows.1")).toBeTruthy());
    expect(getByText("3.5.1")).toBeTruthy();
  });

  it("says whether Git LFS is set up here", async () => {
    const first = render(Settings);
    await waitFor(() => expect(first.getByText("Set up")).toBeTruthy());
    first.unmount();
    mockGitCase("no-lfs");
    await repo.open(MOCK_ROOT);
    const { getByText } = render(Settings);
    await waitFor(() => expect(getByText("Not set up")).toBeTruthy());
  });

  it.each([
    ["3.5.1", true],
    ["3.8.0", true],
    ["3.8.1", false],
    ["3.10.0", false],
    ["4.0.0", false],
  ])("Git LFS %s: tells about the repaired security faults: %s", async (gitLfs, told) => {
    mockToolVersions({ git: "2.53.0", gitLfs });
    const { getByText, queryByText } = render(Settings);
    await waitFor(() => expect(getByText(gitLfs)).toBeTruthy());
    expect(queryByText("3.8.1 repairs four security faults.") !== null).toBe(told);
  });

  it("reports a missing git-lfs and that locking needs it", async () => {
    mockToolVersions({ git: "2.47.1.windows.1", gitLfs: null });
    const { getByText, container } = render(Settings);
    await waitFor(() => expect(getByText("Not installed")).toBeTruthy());
    expect(container.textContent).toContain("File locking requires Git LFS");
  });

  it("theme toggle sets data-theme on <html> and persists it via setSetting", async () => {
    const { getByRole } = render(Settings);
    const light = getByRole("radio", { name: "Light" });
    await fireEvent.click(light);
    expect(document.documentElement.dataset.theme).toBe("light");
    await waitFor(() =>
      expect(mockCalls).toContainEqual({ command: "set_setting", args: { key: "theme", value: "light" } }),
    );
    expect((getByRole("radio", { name: "Light" }) as HTMLInputElement).checked).toBe(true);
    await fireEvent.click(getByRole("radio", { name: "Dark" }));
    expect(document.documentElement.dataset.theme).toBe("dark");
  });

  it("optimise for large repositories asks first, then applies the settings", async () => {
    const { getByRole, getByText, container } = render(Settings);
    await fireEvent.click(getByRole("button", { name: "Optimise for large repositories" }));
    const dialog = container.querySelector("dialog")!;
    expect(dialog.hasAttribute("open")).toBe(true);
    expect(dialog.textContent).toContain("core.fsmonitor");
    expect(dialog.textContent).toContain("core.untrackedCache");
    expect(dialog.textContent).toContain("index.version");
    expect(dialog.textContent).toContain("feature.manyFiles");
    expect(mockCalls.some((c) => c.command === "apply_large_repo_settings")).toBe(false);
    await fireEvent.click(getByRole("button", { name: "Apply settings" }));
    await waitFor(() => expect(mockCalls.some((c) => c.command === "apply_large_repo_settings")).toBe(true));
    await waitFor(() => expect(getByText(/Large-repository settings applied/)).toBeTruthy());
  });

  it("says that it is on, and turns it off again", async () => {
    const { getByRole, getByText, findByRole, queryByRole } = render(Settings);
    await fireEvent.click(getByRole("button", { name: "Optimise for large repositories" }));
    await fireEvent.click(getByRole("button", { name: "Apply settings" }));
    const off = await findByRole("button", { name: "Turn off" });
    expect(getByText("On")).toBeTruthy();
    expect(queryByRole("button", { name: "Optimise for large repositories" })).toBeNull();
    await fireEvent.click(off);
    expect(await findByRole("button", { name: "Optimise for large repositories" })).toBeTruthy();
    expect(mockCalls.some((c) => c.command === "remove_large_repo_settings")).toBe(true);
  });

  it("the optimise button needs an open repository", () => {
    repo.close();
    const { getByRole } = render(Settings);
    expect((getByRole("button", { name: "Optimise for large repositories" }) as HTMLButtonElement).disabled).toBe(true);
  });
});
