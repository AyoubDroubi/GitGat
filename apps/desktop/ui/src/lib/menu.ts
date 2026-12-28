// The right-click menu that all Barrage tools share, ported from the Design
// System's reference: nothing here is about Gate. Styles: styles/menu.css.

export interface MenuItem {
  label: string;
  run?: () => void;
  /** Shown on the right, only for a key that really works there. */
  keys?: string;
  /** It cannot work now, and this is why, in six words at most. */
  why?: string;
  /** Throws something away. */
  danger?: boolean;
  /** Variants of one action. One level, never two. */
  items?: MenuEntry[];
  /** A choice, with a tick when it is the present one. */
  checked?: boolean;
}

/** What is `null` or `false` is left out, and an empty group takes its line with it. */
export type MenuEntry = MenuItem | "line" | null | false;

export interface MenuOptions {
  /** Only where the row itself does not say what the menu is about. */
  title?: string;
  /** Opened with a key: the first entry gets the focus. */
  keyboard?: boolean;
  /** Gets the focus when the menu closes; by default what had it. */
  back?: Element | null;
}

type Shown = MenuItem & { isBack?: boolean };
type Box = HTMLDivElement;

const RIGHT = "m9 18 6-6-6-6";
const LEFT = "m15 18-6-6 6-6";
/** The room between the menu and the edge of the window. */
const EDGE = 8;

let open: { boxes: Box[]; back: Element | null; stop: AbortController } | null = null;
const itemOf = new WeakMap<Element, Shown>();

export function closeMenu(giveBack = true) {
  if (!open) return;
  const { boxes, back, stop } = open;
  open = null;
  stop.abort();
  const had = boxes.some((box) => box.contains(document.activeElement));
  for (const box of boxes) box.remove();
  if (giveBack && had && back?.isConnected) focus(back);
}

/** Opens at the mouse, or under the element that the menu is about. */
export function openMenu(at: { x: number; y: number } | Element, entries: MenuEntry[], options: MenuOptions = {}) {
  const { title, keyboard = false, back = document.activeElement } = options;
  closeMenu(false);
  const items = tidy(entries);
  if (!items.length) return;
  const box = build(items, 0, title);
  document.body.append(box);
  const stop = new AbortController();
  open = { boxes: [box], back, stop };
  if (at instanceof Element) {
    const r = at.getBoundingClientRect();
    place(box, isRtl() ? r.right - 24 : r.left + 24, r.bottom - 4, r.top + 4);
  } else {
    place(box, at.x, at.y, at.y);
  }
  focus(keyboard ? itemsIn(box)[0] : box);

  const isInside = (e: Event) => open?.boxes.some((b) => b.contains(e.target as Node)) ?? false;
  const listen = { capture: true, signal: stop.signal };
  // A press outside only closes the menu: it must not press what is under it too.
  addEventListener(
    "pointerdown",
    (e) => {
      if (isInside(e)) return;
      swallow(e);
      closeMenu();
      if (e.button === 0) {
        const wait = new AbortController();
        setTimeout(() => wait.abort(), 600);
        addEventListener("click", swallow, { capture: true, once: true, signal: wait.signal });
      }
    },
    listen,
  );
  addEventListener("blur", (e) => e.target === window && closeMenu(), listen);
  addEventListener("resize", () => closeMenu(), listen);
  // Selecting a row that is half out of view scrolls the list, a frame later.
  // That must not close the menu.
  const from = performance.now() + 120;
  addEventListener("scroll", (e) => performance.now() > from && !isInside(e) && closeMenu(), listen);
}

/**
 * Gives the rows in `root` that match `find` a menu. `make` selects the row and
 * says what is in it. Returns what takes the menus away again.
 */
export function menuOn(
  root: HTMLElement,
  find: string,
  make: (row: HTMLElement) => { items: MenuEntry[]; title?: string } | null,
): () => void {
  const stop = new AbortController();
  const show = (target: Element, at: { x: number; y: number } | null) => {
    const row = target.closest<HTMLElement>(find);
    if (!row || !root.contains(row)) return;
    if (!at) row.scrollIntoView?.({ block: "nearest" });
    const menu = make(row);
    if (!menu) return;
    openMenu(at ?? row, menu.items, {
      title: menu.title,
      keyboard: !at,
      back: at ? row : document.activeElement,
    });
  };
  // Windows sends `contextmenu` for the key too, at a place of its own. The key
  // itself comes first.
  let byKey = false;
  root.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "ContextMenu" && !(e.key === "F10" && e.shiftKey)) return;
      const target = e.target as Element;
      if (isField(target)) return;
      e.preventDefault();
      byKey = true;
      setTimeout(() => (byKey = false), 300);
      show(target, null);
    },
    { signal: stop.signal },
  );
  root.addEventListener(
    "contextmenu",
    (e) => {
      const target = e.target as Element;
      // These keep the menu of Windows, with Cut, Copy and Paste.
      if (isField(target) || isOnSelectedText(e)) return;
      e.preventDefault();
      if (!byKey) show(target, { x: e.clientX, y: e.clientY });
    },
    { signal: stop.signal },
  );
  return () => stop.abort();
}

const isField = (target: Element) => target.closest("input:not([type=checkbox], [type=radio]), textarea, [contenteditable]") !== null;
const isRtl = () => getComputedStyle(document.documentElement).direction === "rtl";
const itemsIn = (box: Element) => [...box.querySelectorAll<HTMLElement>(":scope > .ctx-item")];

function focus(element: Element | undefined) {
  (element as HTMLElement | undefined)?.focus({ preventScroll: true });
}

function swallow(e: Event) {
  e.preventDefault();
  e.stopPropagation();
}

function isOnSelectedText(e: MouseEvent): boolean {
  const selection = getSelection();
  if (!selection || selection.isCollapsed || !selection.rangeCount) return false;
  return [...selection.getRangeAt(0).getClientRects()].some(
    (r) => e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom,
  );
}

/** No line at the top, at the end, or two in a row, whatever was left out. */
function tidy(entries: MenuEntry[]): (MenuItem | "line")[] {
  const out: (MenuItem | "line")[] = [];
  for (const entry of entries) {
    if (entry && (entry !== "line" || (out.length && out.at(-1) !== "line"))) out.push(entry);
  }
  if (out.at(-1) === "line") out.pop();
  return out;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text?: string) {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function arrow(path: string) {
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  const attributes = {
    width: "11",
    height: "11",
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    "stroke-width": "2.4",
    "stroke-linecap": "round",
    "stroke-linejoin": "round",
    "aria-hidden": "true",
  };
  for (const [name, value] of Object.entries(attributes)) svg.setAttribute(name, value);
  const line = document.createElementNS(NS, "path");
  line.setAttribute("d", path);
  svg.append(line);
  return svg;
}

function build(items: (Shown | "line")[], level: 0 | 1, title?: string): Box {
  const box = el("div", "ctx");
  box.setAttribute("role", "menu");
  box.tabIndex = -1;
  if (title) {
    const head = el("div", "ctx-title", title);
    head.dir = "auto";
    head.id = "ctx-title";
    box.setAttribute("aria-labelledby", head.id);
    box.append(head);
  }
  const hasTicks = items.some((item) => item !== "line" && item.checked !== undefined);
  for (const item of items) {
    if (item === "line") {
      const line = el("div", "ctx-sep");
      line.setAttribute("role", "separator");
      box.append(line);
    } else {
      box.append(entry(item, level, hasTicks));
    }
  }
  box.addEventListener("keydown", (e) => onKey(e, box));
  box.addEventListener("contextmenu", (e) => e.preventDefault());
  return box;
}

function entry(item: Shown, level: 0 | 1, hasTicks: boolean): HTMLButtonElement {
  const button = el("button", "ctx-item");
  button.classList.toggle("danger", item.danger === true);
  button.classList.toggle("ctx-back", item.isBack === true);
  button.type = "button";
  button.tabIndex = -1;
  button.setAttribute("role", item.checked === undefined ? "menuitem" : "menuitemcheckbox");
  if (item.checked !== undefined) button.setAttribute("aria-checked", String(item.checked));
  if (hasTicks || item.isBack) {
    const tick = el("span", "ctx-ico", item.checked ? "✓" : "");
    if (item.isBack) tick.append(arrow(LEFT));
    button.append(tick);
  }
  const label = el("span", "ctx-label");
  // Keeps names in order in a right-to-left window.
  label.append(el("bdi", "", item.label));
  if (item.why) {
    // Not `disabled`: the arrows could not reach it, and nobody would hear why.
    button.setAttribute("aria-disabled", "true");
    label.append(el("span", "ctx-why", item.why));
  }
  button.append(label);
  if (item.keys) {
    const keys = el("span", "ctx-kbd", item.keys);
    keys.dir = "ltr";
    button.append(keys);
    button.setAttribute("aria-keyshortcuts", item.keys.replace("Ctrl", "Control"));
  }
  if (item.items) {
    button.setAttribute("aria-haspopup", "menu");
    button.setAttribute("aria-expanded", "false");
    const more = el("span", "ctx-more");
    more.append(arrow(RIGHT));
    button.append(more);
  }
  button.addEventListener("click", () => choose(button, item, false));
  if (level === 0) {
    let rest: ReturnType<typeof setTimeout>;
    button.addEventListener("pointerenter", () => {
      rest = setTimeout(() => (item.items && !item.why ? openSub(button, item, false) : closeSub()), 200);
    });
    button.addEventListener("pointerleave", () => clearTimeout(rest));
  }
  itemOf.set(button, item);
  return button;
}

function choose(button: HTMLElement, item: Shown, byKey: boolean) {
  // It stays open, so that the reason can be read.
  if (item.why) return;
  if (item.items) openSub(button, item, byKey);
  else if (item.isBack) item.run?.();
  else {
    closeMenu();
    item.run?.();
  }
}

function closeSub(focusParent = false) {
  if (!open || open.boxes.length < 2) return;
  const [main, box] = open.boxes;
  const parent = main.querySelector<HTMLElement>('[aria-expanded="true"]');
  parent?.setAttribute("aria-expanded", "false");
  if (focusParent || box.contains(document.activeElement)) focus(parent ?? main);
  box.remove();
  open.boxes.length = 1;
}

function openSub(button: HTMLElement, item: Shown, byKey: boolean) {
  // The menu may have closed while the mouse rested on the entry.
  if (!open?.boxes[0].contains(button)) return;
  if (button.getAttribute("aria-expanded") === "true") {
    if (byKey) focus(itemsIn(open.boxes[1])[0]);
    return;
  }
  closeSub();
  const items = tidy(item.items ?? []);
  if (!items.length) return;
  const main = open.boxes[0];
  // From the layout, not from the screen: the opening movement may still scale it.
  const left = main.offsetLeft;
  const right = left + main.offsetWidth;
  const box = build(items, 1);
  box.setAttribute("aria-label", item.label);
  document.body.append(box);
  const width = box.offsetWidth;
  const after = innerWidth - right - EDGE;
  const before = left - EDGE;
  if (Math.max(after, before) < width - 4) {
    box.remove();
    replaceBySub(main, button, item, items, byKey);
    return;
  }
  button.setAttribute("aria-expanded", "true");
  open.boxes.push(box);
  const toRight = isRtl() ? before < width - 4 : after >= width - 4;
  const top = main.offsetTop + button.offsetTop - main.scrollTop - 6;
  box.style.left = `${toRight ? right - 4 : left - width + 4}px`;
  box.style.top = `${Math.max(EDGE, Math.min(top, innerHeight - box.offsetHeight - EDGE))}px`;
  if (byKey) focus(itemsIn(box)[0]);
}

/** No room on either side: the submenu takes the menu's place, with a way back on top. */
function replaceBySub(main: Box, button: HTMLElement, item: Shown, items: (MenuItem | "line")[], byKey: boolean) {
  const { offsetLeft: x, offsetTop: y } = main;
  const before = [...main.children];
  const goBack: Shown = {
    label: item.label,
    isBack: true,
    run: () => {
      main.replaceChildren(...before);
      place(main, x, y, y);
      focus(button);
    },
  };
  main.replaceChildren(...build([goBack, "line", ...items], 1).children);
  place(main, x, y, y);
  focus(itemsIn(main)[byKey ? 1 : 0]);
}

/** After and below the point, turned round where there is no room, never outside the window. */
function place(box: Box, x: number, y: number, above: number) {
  const width = box.offsetWidth;
  const height = box.offsetHeight;
  let left = x;
  if (isRtl() ? x - width >= EDGE : x + width > innerWidth - EDGE) left = x - width;
  const top = y + height > innerHeight - EDGE && above - height >= EDGE ? above - height : y;
  box.style.left = `${Math.max(EDGE, Math.min(left, innerWidth - width - EDGE))}px`;
  box.style.top = `${Math.max(EDGE, Math.min(top, innerHeight - height - EDGE))}px`;
}

let typed = "";
let typedAt = 0;

function byLetters(all: HTMLElement[], at: number, letter: string) {
  typed = Date.now() - typedAt > 700 ? letter : typed + letter;
  typedAt = Date.now();
  // The same letter again goes on to the next entry that starts with it.
  const isRepeated = [...typed].every((c) => c === typed[0]);
  const start = (isRepeated ? typed[0] : typed).toLowerCase();
  const first = Math.max(at, -1) + (isRepeated ? 1 : 0);
  const order = all.map((_, i) => all[(first + i + all.length) % all.length]);
  focus(order.find((entry) => itemOf.get(entry)?.label.toLowerCase().startsWith(start)));
}

function onKey(e: KeyboardEvent, box: Box) {
  // Not for the page: its own keys would act behind the menu.
  e.stopPropagation();
  const all = itemsIn(box);
  const at = all.indexOf(document.activeElement as HTMLElement);
  const now = all[at];
  const item = now && itemOf.get(now);
  const wayBack = itemOf.get(all[0]);
  const isSub = open?.boxes[1] === box || wayBack?.isBack === true;
  const [into, out] = isRtl() ? ["ArrowLeft", "ArrowRight"] : ["ArrowRight", "ArrowLeft"];
  if (e.key === "ArrowDown") focus(all[(at + 1) % all.length]);
  else if (e.key === "ArrowUp") focus(all.at(at < 1 ? -1 : at - 1));
  else if (e.key === "Home") focus(all[0]);
  else if (e.key === "End") focus(all.at(-1));
  else if (e.key === "Enter" || e.key === " ") {
    if (item) choose(now, item, true);
  } else if (e.key === into && item?.items && !item.why) openSub(now, item, true);
  else if (isSub && (e.key === out || e.key === "Escape")) {
    if (wayBack?.isBack) wayBack.run?.();
    else closeSub(true);
  } else if (e.key === "Escape" || e.key === "Tab") closeMenu();
  else if (e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey) byLetters(all, at, e.key);
  else if (["Shift", "Control", "Alt", "Meta"].includes(e.key)) return;
  e.preventDefault();
}
