import { beforeEach, describe, expect, it } from "vitest";
import { failMock, MOCK_ROOT, MOCK_TOOLS_ROOT, mockCalls, resetMock } from "../mock";
import * as api from "../api";
import { drafts } from "./drafts.svelte";
import { repo } from "./repo.svelte";
import { toasts } from "./toast.svelte";

const nothing = { summary: "", description: "" };

/** The person chooses `root` when asked where the folder is now. */
async function movedTo(root: string, old: string) {
  const picked = await api.pickFolder();
  expect([MOCK_ROOT, MOCK_TOOLS_ROOT]).toContain(picked);
  expect(picked).toBe(root);
  mockCalls.length = 0;
  return repo.locate(old);
}

describe("A folder that moved", () => {
  let root = "";
  let old = "";

  beforeEach(async () => {
    resetMock();
    toasts.clear();
    drafts.clear();
    root = (await api.pickFolder()) ?? "";
    old = root === MOCK_ROOT ? MOCK_TOOLS_ROOT : MOCK_ROOT;
    await repo.open(old);
    repo.close();
  });

  it("takes the message that was being written there along", async () => {
    await api.keepMessage(old, { summary: "Doors", description: "half" });
    expect(await movedTo(root, old)).toBe(true);
    expect(drafts.of(root)).toMatchObject({ summary: "Doors", description: "half" });
    drafts.of(root).flush();
    await expect.poll(() => api.typedMessage(root)).toEqual({ summary: "Doors", description: "half" });
    expect(await api.typedMessage(old)).toEqual(nothing);
  });

  it("keeps the old entry with its message when the new place cannot be read", async () => {
    await api.keepMessage(old, { summary: "Doors", description: "" });
    failMock("typed_message", { kind: "store", message: "the database is locked" });
    expect(await movedTo(root, old)).toBe(true);
    expect(toasts.items).toHaveLength(1);
    expect(repo.recents.some((r) => r.path === old)).toBe(true);
    expect(await api.typedMessage(old)).toEqual({ summary: "Doors", description: "" });
  });

  it("keeps both messages when the new place has one too", async () => {
    await api.keepMessage(old, { summary: "Doors", description: "" });
    await api.keepMessage(root, { summary: "Windows", description: "" });
    expect(await movedTo(root, old)).toBe(true);
    expect(await api.typedMessage(old)).toEqual({ summary: "Doors", description: "" });
    expect(await api.typedMessage(root)).toEqual({ summary: "Windows", description: "" });
    expect(repo.recents.some((r) => r.path === old)).toBe(true);
  });
});
