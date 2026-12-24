import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, it } from "vitest";
import lock from "../../package-lock.json";
import pkg from "../../package.json";

const tauri = (file: string) => readFileSync(resolve(__dirname, "../../../src-tauri", file), "utf8");

it("the UI, the installer and the app crate have the same version", () => {
  const crate = /^\[package\][^[]*?^version = "([^"]+)"/m.exec(tauri("Cargo.toml"))?.[1];
  expect(pkg.version).toMatch(/^\d+\.\d+\.\d+/);
  expect(JSON.parse(tauri("tauri.conf.json")).version).toBe(pkg.version);
  expect(crate).toBe(pkg.version);
  expect(lock.version).toBe(pkg.version);
});
