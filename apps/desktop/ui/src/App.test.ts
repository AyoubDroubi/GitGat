import { render } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import App from "./App.svelte";
import { runtimeMissing } from "./lib/api";
import { answerMock, resetMock } from "./lib/mock";
import { toasts } from "./lib/stores/toast.svelte";

describe("runtimeMissing", () => {
  it("is true only for a production build outside Tauri", () => {
    expect(runtimeMissing({ DEV: false, MODE: "production" })).toBe(true);
    expect(runtimeMissing({ DEV: true, MODE: "development" })).toBe(false);
    expect(runtimeMissing({ DEV: false, MODE: "test" })).toBe(false);
  });
});

describe("App without the desktop runtime", () => {
  it("shows a persistent in-page panel, not only a toast", () => {
    const { getByRole, queryByRole } = render(App, { runtimeMissing: true });
    const panel = getByRole("alert");
    expect(panel.textContent).toContain("Barrage Gate must run as the desktop app");
    expect(queryByRole("navigation", { name: "Main" })).toBeNull();
  });
});

describe("App at its start", () => {
  beforeEach(() => {
    resetMock();
    for (const t of [...toasts.items]) toasts.dismiss(t.id);
  });

  it("says that the old data could not be copied", async () => {
    const answer = answerMock("start_warning");
    const { findByText } = render(App);
    answer({ kind: "no_backup", message: "It could not keep a copy." });
    await findByText("It could not keep a copy.");
  });
});
