import { render } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import Icon, { type IconName } from "./Icon.svelte";

const GENERAL: IconName[] = [
  "changes", "history", "branches", "assets", "pulls", "lock", "search", "chevron", "shield", "branch",
  "lock-open", "folder", "alert", "close", "file", "caret-down", "copy", "check", "settings", "clock",
];
const KINDS: IconName[] = [
  "kind-level", "kind-levelActor", "kind-blueprint", "kind-widget", "kind-material", "kind-texture",
  "kind-mesh", "kind-animation", "kind-effect", "kind-sound", "kind-data", "kind-asset", "kind-file",
];

function draw(name: IconName, size?: number): SVGSVGElement {
  return render(Icon, { name, size }).container.querySelector("svg")!;
}

describe("Icon", () => {
  it.each([...GENERAL, ...KINDS])("draws %s on the Lucide grid", (name) => {
    const svg = draw(name);
    expect(svg.getAttribute("viewBox")).toBe("0 0 24 24");
    expect(svg.getAttribute("stroke-width")).toBe("2");
    expect(svg.children.length).toBeGreaterThan(0);
    for (const shape of svg.children) expect(shape.namespaceURI).toBe("http://www.w3.org/2000/svg");
  });

  it("gives every asset kind its own drawing", () => {
    const drawings = KINDS.map((name) => draw(name).innerHTML);
    expect(new Set(drawings).size).toBe(KINDS.length);
  });

  it("keeps Gate's own mark as it was", () => {
    const svg = draw("logo");
    expect(svg.getAttribute("viewBox")).toBe("0 0 16 16");
    expect(svg.getAttribute("stroke-width")).toBe("1.5");
    expect(svg.querySelectorAll("circle")).toHaveLength(3);
  });

  it("takes the size it is given and is hidden from screen readers", () => {
    const svg = draw("lock", 11);
    expect(svg.getAttribute("width")).toBe("11");
    expect(svg.getAttribute("height")).toBe("11");
    expect(svg.getAttribute("aria-hidden")).toBe("true");
  });
});
