import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_ROOT, failMock, holdMock, mockCalls, resetMock } from "../mock";
import { view } from "../view.svelte";
import { repo } from "./repo.svelte";
import { CHECK_EVERY_MS, sync } from "./sync.svelte";
import { toasts } from "./toast.svelte";

const asked = () => mockCalls.filter((c) => c.command === "check_server").length;

describe("Checking the server by itself", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    view.reset();
    await repo.open(MOCK_ROOT);
    mockCalls.length = 0;
  });

  it("says nothing, and does not ask again before the time is over", async () => {
    await sync.check();
    expect(asked()).toBe(1);
    expect(sync.lastFetched).not.toBeNull();
    expect(toasts.items).toEqual([]);
    await sync.check(CHECK_EVERY_MS);
    expect(asked()).toBe(1);
  });

  it("does not ask when it is turned off", async () => {
    view.checks = false;
    await sync.check();
    expect(asked()).toBe(0);
  });

  it("stops after two failures, without a message, until a fetch works", async () => {
    for (let i = 0; i < 3; i++) {
      failMock("check_server", { kind: "remote_unavailable", message: "no server" });
      await sync.check();
    }
    expect(asked()).toBe(2);
    expect(sync.offlineSince).not.toBeNull();
    expect(toasts.items).toEqual([]);
    await sync.run("fetch");
    expect(sync.offlineSince).toBeNull();
  });

  it("does not keep a pull waiting, and being ended for it is no failure", async () => {
    failMock("check_server", { kind: "cancelled", message: "ended" });
    const release = holdMock("check_server");
    const checking = sync.check();
    await sync.run("pull");
    expect(mockCalls.some((c) => c.command === "pull")).toBe(true);
    release();
    await checking;
    expect(sync.offlineSince).toBeNull();
    expect(toasts.items.filter((i) => i.tone !== "success")).toEqual([]);
  });

  it("leaves a running fetch alone", async () => {
    const release = holdMock("fetch");
    const fetching = sync.run("fetch");
    await sync.check();
    expect(asked()).toBe(0);
    release();
    await fetching;
  });
});
