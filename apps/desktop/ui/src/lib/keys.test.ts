import { describe, expect, it } from "vitest";
import { letterOf } from "./keys";

const press = (key: string, code: string) => letterOf(new KeyboardEvent("keydown", { key, code }));

describe("the letter of a key", () => {
  it("is what a Latin layout types, wherever the key is", () => {
    expect(press("k", "KeyK")).toBe("k");
    expect(press("K", "KeyK")).toBe("k");
    // Dvorak: C is where a QWERTY keyboard has I.
    expect(press("c", "KeyI")).toBe("c");
    expect(press("j", "KeyC")).toBe("j");
  });

  it("is the place of the key when the layout has no Latin letters", () => {
    expect(press("ن", "KeyK")).toBe("k");
    expect(press("ب", "KeyF")).toBe("f");
    expect(press("ؤ", "KeyC")).toBe("c");
  });

  it("is nothing for other keys", () => {
    expect(press("Enter", "Enter")).toBe("");
    expect(press("1", "Digit1")).toBe("");
  });
});
