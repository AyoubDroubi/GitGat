import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { closeMenu, menuOn, openMenu, type MenuEntry } from "./menu";

const boxes = () => [...document.querySelectorAll<HTMLElement>(".ctx")];
const labels = (box = boxes()[0]) =>
  [...box.children].map((e) => (e.className === "ctx-sep" ? "—" : (e.querySelector("bdi")?.textContent ?? e.textContent)));
const focused = () => (document.activeElement?.matches(".ctx-item") ? document.activeElement.querySelector("bdi")!.textContent : null);
const press = (key: string, more: KeyboardEventInit = {}) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more });
  document.activeElement!.dispatchEvent(event);
  return event;
};
const rightClick = (on: Element) => {
  const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: 5, clientY: 5 });
  on.dispatchEvent(event);
  return event;
};

let row: HTMLButtonElement;
beforeEach(() => {
  document.body.innerHTML = `<div id="list"><button data-path="a.txt">a</button><button data-path="b.txt">b</button><input></div><div id="tick" data-path="c.txt"><input type="checkbox"></div><button id="other">x</button>`;
  row = document.querySelector("button")!;
  row.focus();
});
afterEach(() => closeMenu(false));

const three = (run = vi.fn()): MenuEntry[] => [
  { label: "Stage", keys: "Space", run },
  { label: "Show in Explorer", run },
  "line",
  { label: "Stop", danger: true, run },
];

describe("the menu", () => {
  it("chooses nothing for the mouse, and the first entry for a key", () => {
    openMenu({ x: 5, y: 5 }, three());
    expect(focused()).toBeNull();
    expect(document.activeElement).toBe(boxes()[0]);
    openMenu(row, three(), { keyboard: true });
    expect(boxes()).toHaveLength(1);
    expect(focused()).toBe("Stage");
  });

  it("leaves out what is not there, with its lines", () => {
    openMenu(row, ["line", null, { label: "A" }, "line", false, "line", { label: "B" }, "line"]);
    expect(labels()).toEqual(["A", "—", "B"]);
    closeMenu();
    openMenu(row, ["line", null]);
    expect(boxes()).toHaveLength(0);
  });

  it("shows a name as text, never as markup", () => {
    openMenu(row, [{ label: "<img src=x>" }], { title: "<b>file</b>" });
    expect(boxes()[0].querySelector("img, b")).toBeNull();
    expect(labels()).toEqual(["<b>file</b>", "<img src=x>"]);
  });

  it("moves with the arrows, Home, End and the first letter", () => {
    openMenu(row, three(), { keyboard: true });
    press("ArrowDown");
    expect(focused()).toBe("Show in Explorer");
    press("End");
    expect(focused()).toBe("Stop");
    press("ArrowDown");
    expect(focused()).toBe("Stage");
    press("ArrowUp");
    expect(focused()).toBe("Stop");
    press("Home");
    press("s");
    expect(focused()).toBe("Show in Explorer");
    press("s");
    expect(focused()).toBe("Stop");
  });

  it("runs an entry once, closed and with the focus back on the row", () => {
    const run = vi.fn(() => expect(boxes()).toHaveLength(0));
    openMenu(row, three(run), { keyboard: true });
    expect(press("Enter").defaultPrevented).toBe(true);
    expect(run).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(row);
  });

  it("closes with Esc and Tab, and its keys do not reach the page", () => {
    const page = vi.fn();
    addEventListener("keydown", page);
    for (const key of ["Escape", "Tab"]) {
      openMenu(row, three(), { keyboard: true });
      press(key);
      expect(boxes()).toHaveLength(0);
      expect(document.activeElement).toBe(row);
    }
    removeEventListener("keydown", page);
    expect(page).not.toHaveBeenCalled();
  });

  it("keeps an entry that cannot work now, with its reason", () => {
    const run = vi.fn();
    openMenu(row, [{ label: "Open", why: "Gate doesn't run programs", run }], { keyboard: true });
    const entry = document.activeElement as HTMLElement;
    expect(entry.getAttribute("aria-disabled")).toBe("true");
    expect(entry.textContent).toBe("OpenGate doesn't run programs");
    press("Enter");
    entry.click();
    expect(run).not.toHaveBeenCalled();
    expect(boxes()).toHaveLength(1);
  });

  it("a press outside only closes it", () => {
    const other = document.querySelector<HTMLElement>("#other")!;
    const clicked = vi.fn();
    other.addEventListener("click", clicked);
    openMenu(row, three());
    other.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 }));
    other.click();
    expect(boxes()).toHaveLength(0);
    expect(clicked).not.toHaveBeenCalled();
    other.click();
    expect(clicked).toHaveBeenCalledTimes(1);
  });

  it("opens a submenu, and Esc closes only that", () => {
    const run = vi.fn();
    openMenu(row, [{ label: "Ignore", items: [{ label: "This file", run }] }, { label: "Z" }], { keyboard: true });
    press("ArrowRight");
    expect(boxes()).toHaveLength(2);
    expect(focused()).toBe("This file");
    press("Escape");
    expect(boxes()).toHaveLength(1);
    expect(focused()).toBe("Ignore");
    press("Enter");
    press("Enter");
    expect(run).toHaveBeenCalledTimes(1);
    expect(boxes()).toHaveLength(0);
  });

  it("takes the place of the menu where a submenu has no room", () => {
    const width = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(innerWidth - 40);
    openMenu(row, [{ label: "Ignore", items: [{ label: "This file" }] }], { keyboard: true });
    press("ArrowRight");
    expect(labels()).toEqual(["Ignore", "—", "This file"]);
    expect(focused()).toBe("This file");
    press("Escape");
    expect(labels()).toEqual(["Ignore"]);
    expect(focused()).toBe("Ignore");
    width.mockRestore();
  });
});

describe("a list with menus", () => {
  const list = () => document.querySelector<HTMLElement>("#list")!;
  const make = vi.fn((r: HTMLElement) => ({ items: [{ label: `Open ${r.dataset.path}` }] as MenuEntry[] }));
  let off = () => {};
  beforeEach(() => {
    make.mockClear();
    off = menuOn(list(), "[data-path]", make);
  });
  afterEach(() => off());

  it("opens for the row under the mouse, and goes back to it", () => {
    const second = list().children[1] as HTMLElement;
    expect(rightClick(second).defaultPrevented).toBe(true);
    expect(labels()).toEqual(["Open b.txt"]);
    press("Escape");
    expect(document.activeElement).toBe(second);
  });

  it.each([{ key: "ContextMenu" }, { key: "F10", shiftKey: true }])("opens with $key, once", (key) => {
    press(key.key, key);
    // Windows sends this one too.
    rightClick(row);
    expect(make).toHaveBeenCalledTimes(1);
    expect(focused()).toBe("Open a.txt");
  });

  it("leaves text fields to Windows, and shows nothing on empty space", () => {
    expect(rightClick(document.querySelector("input")!).defaultPrevented).toBe(false);
    expect(rightClick(list()).defaultPrevented).toBe(true);
    expect(boxes()).toHaveLength(0);
  });

  it("belongs to the row also on its tick box, which holds no text", () => {
    off();
    off = menuOn(document.getElementById("tick")!, "[data-path]", make);
    expect(rightClick(document.querySelector("[type=checkbox]")!).defaultPrevented).toBe(true);
    expect(boxes()).toHaveLength(1);
  });

  it("stops when its list is gone", () => {
    off();
    rightClick(row);
    expect(boxes()).toHaveLength(0);
  });
});
