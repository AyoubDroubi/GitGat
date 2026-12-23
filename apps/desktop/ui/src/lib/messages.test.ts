import { describe, expect, it } from "vitest";
import { friendlyMessage } from "./messages";

describe("busy messages name the running operation (R13)", () => {
  it.each([
    ["A branch switch is in progress", "A branch switch is in progress"],
    ["A pull is updating the working tree", "A pull is updating the working tree"],
    ["A commit is in progress", "A commit is in progress"],
    ["Another sync is running", "Another sync is running"],
  ])("%s", (backend, shown) => {
    expect(friendlyMessage({ kind: "busy", message: backend })).toBe(shown);
  });
});
