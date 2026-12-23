import { render } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import App from "./App.svelte";
import { runtimeMissing } from "./lib/api";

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
