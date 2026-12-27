// @vitest-environment jsdom
import type { DockviewApi } from "dockview";
import { describe, expect, it } from "vitest";
import type { LayoutLine, LayoutNode, LayoutSpec, NoteLook } from "../../host";
import { dressSpaces, edgesOf } from "./spaceDress";

const tabs = (id: string, count = 1) => ({ node_type: "tabs", id, panels: Array(count).fill({}) }) as unknown as LayoutNode;
const split = (direction: "row" | "column", ...children: Array<[LayoutNode, LayoutLine?]>): LayoutNode =>
  ({ node_type: "split", id: "", direction, children: children.map(([node, line]) => ({ weight: 1, node, ...(line ? { line } : {}) })) });
const THICK: LayoutLine = { width: 4 };
const RED: LayoutLine = { color: "#aa0000" };

describe("lines between spaces", () => {
  it("run along every space beside them", () => {
    const edges = edgesOf(split("row", [tabs("a")], [split("column", [tabs("b")], [tabs("c"), RED]), THICK]));
    expect(edges.get("a")).toEqual({});
    expect(edges.get("b")).toEqual({ left: THICK });
    expect(edges.get("c")).toEqual({ left: THICK, top: RED });
  });

  it("are not drawn for a space that is empty and so not on screen", () => {
    const edges = edgesOf(split("row", [tabs("a", 0)], [tabs("b"), THICK], [tabs("c"), RED]));
    expect(edges.get("b")).toEqual({});
    expect(edges.get("c")).toEqual({ left: RED });
  });
});

describe("the look of a space", () => {
  it("carries the names the file gives each space and dock, and its layer", () => {
    const shell = document.createElement("div");
    shell.innerHTML = `<div id="a"></div><section class="workspace-dock workspace-dock-left" data-dock-id="left"></section>`;
    const element = shell.querySelector<HTMLElement>("#a")!;
    const areas = [{ groups: [{ id: "a", element }] }] as unknown as DockviewApi[];
    const named = (id: string, hooks: string[]) => ({ ...tabs(id), hooks }) as unknown as LayoutNode;
    const spec = { root: named("a", ["alpha", "bravo"]), docks: [{ id: "left", side: "left", root: named("left", ["charlie"]) }] } as unknown as LayoutSpec;
    dressSpaces(shell, areas, { spec, given: {}, look: () => undefined, themed: new Set<string>() });
    expect(element.dataset).toMatchObject({ layer: "panel", hook: "alpha bravo" });
    expect(shell.querySelector<HTMLElement>("section")!.dataset.hook).toBe("charlie");

    dressSpaces(shell, areas, { spec: { ...spec, root: tabs("a"), docks: [] }, given: {}, look: () => undefined, themed: new Set<string>() });
    expect(element.dataset.hook).toBeUndefined();
    expect(shell.querySelector<HTMLElement>("section")!.dataset.hook).toBeUndefined();
  });

  it("marks the space, and is taken off again", () => {
    const shell = document.createElement("div");
    shell.innerHTML = `<div class="dv-split-view-container dv-horizontal"><div class="dv-view-container">
      <div class="dv-view"><div id="a"></div></div><div class="dv-view"><div id="b"></div></div></div>
      <div class="dv-sash-container"><div class="dv-sash"></div></div></div>
      <section class="workspace-dock workspace-dock-left" data-dock-id="left"></section>`;
    const group = (id: string) => ({ id, element: shell.querySelector<HTMLElement>(`#${id}`)! });
    const areas = [{ groups: [group("a"), group("b")] }] as unknown as DockviewApi[];
    const spec = {
      root: split("row", [tabs("a")], [tabs("b"), THICK]),
      docks: [{ id: "left", side: "left", line: RED, root: tabs("left") }],
    } as unknown as LayoutSpec;
    const quiet: NoteLook = { target: "space", name: "quiet", by_hand: null, dark: [], values: [{ property: "background-color", value: "#102040" }] };
    const look = (name: string | undefined) => (name === "quiet" ? quiet : undefined);
    dressSpaces(shell, areas, { spec, given: { b: "quiet" }, look, themed: new Set<string>() });
    const b = group("b").element;
    expect(b.dataset).toMatchObject({ part: "space", spaceId: "b", style: "quiet" });
    expect(b.hasAttribute("data-own-colors")).toBe(true);
    expect(b.hasAttribute("data-own-size")).toBe(false);
    expect(b.style.getPropertyValue("--line-left-width")).toBe("4px");
    expect(b.closest(".dv-view")!.classList.contains("workspace-line-own")).toBe(true);
    expect(shell.querySelector(".dv-sash")!.classList.contains("workspace-line-own")).toBe(true);
    expect(shell.querySelector<HTMLElement>("section")!.style.getPropertyValue("--line-right-color")).toBe("#aa0000");

    dressSpaces(shell, areas, { spec: { ...spec, root: split("row", [tabs("a")], [tabs("b")]), docks: [] }, given: {}, look, themed: new Set<string>() });
    expect(b.dataset.style).toBeUndefined();
    expect(b.getAttribute("style") ?? "").toBe("");
    expect(shell.querySelector(".workspace-line-own, [data-own-colors], [data-line-left], [data-line-right]")).toBeNull();

    // What the theme says about every space reaches what is in each.
    dressSpaces(shell, areas, { spec, given: {}, look, themed: new Set(["space-ink", "space-font", "tab-size"]) });
    expect([b.hasAttribute("data-own-colors"), b.hasAttribute("data-own-font"), b.hasAttribute("data-own-size")]).toEqual([true, true, false]);
  });
});
