// Marks each space with its look, and draws the lines between spaces as the layout file says
// (REQ-WRK-31). Everything is an attribute or a variable, so the user's own CSS still wins.

import type { DockviewApi } from "dockview";
import type { LayoutLine, LayoutNode, LayoutSpec, NoteLook } from "../../host";

/** The lines at the left and top of one space. */
export interface Edges { left?: LayoutLine; top?: LayoutLine }

const OWN_LINE = "workspace-line-own";

const shows = (node: LayoutNode): boolean => node.node_type === "split" ? node.children.some((child) => shows(child.node))
  : node.node_type !== "tabs" || node.panels.length > 0;

/** Which spaces a line of the layout runs along. An empty space is not on screen, so it has none. */
export function edgesOf(root: LayoutNode): Map<string, Edges> {
  const found = new Map<string, Edges>();
  const visit = (node: LayoutNode, edges: Edges) => {
    if (node.node_type !== "split") {
      if (node.id !== null) found.set(node.id, edges);
      return;
    }
    const side = node.direction === "row" ? "left" : "top";
    node.children.filter((child) => shows(child.node))
      .forEach((child, index) => visit(child.node, index === 0 ? edges : { ...edges, [side]: child.line }));
  };
  visit(root, {});
  return found;
}

function drawLine(element: HTMLElement, side: "left" | "top" | "right" | "bottom", line: LayoutLine | undefined) {
  element.toggleAttribute(`data-line-${side}`, line !== undefined);
  for (const [name, value] of [["width", line?.width === undefined ? undefined : `${line.width}px`], ["style", line?.style], ["color", line?.color]] as const) {
    if (value === undefined) element.style.removeProperty(`--line-${side}-${name}`);
    else element.style.setProperty(`--line-${side}-${name}`, value);
  }
}

/** The part of a row or column that a line runs before, seen from a space along that line. */
function partAfter(element: HTMLElement, side: "left" | "top"): HTMLElement | null {
  const along = side === "left" ? "dv-horizontal" : "dv-vertical";
  for (let view = element.closest<HTMLElement>(".dv-view"); view; view = view.parentElement?.closest<HTMLElement>(".dv-view") ?? null) {
    if (view.previousElementSibling && view.parentElement?.parentElement?.classList.contains(along)) return view;
  }
  return null;
}

export interface Dress {
  spec: LayoutSpec | undefined;
  /** The look of each space, by its ID. */
  given: Readonly<Record<string, string>>;
  look: (name: string | undefined, target: "space" | "all_spaces") => NoteLook | undefined;
}

/** What a space's look sets, so that what is in the space can follow (workspace.css). */
export const FACETS = [
  ["data-own-colors", ["color", "background-color"]],
  ["data-own-size", ["--text-size", "font-size"]],
  ["data-own-font", ["font-family"]],
] as const;

export function dressSpaces(shell: HTMLElement, areas: readonly DockviewApi[], { spec, given, look }: Dress) {
  const edges = spec ? edgesOf(spec.root) : new Map<string, Edges>();
  const everywhere = look("", "all_spaces")?.values ?? [];
  shell.querySelectorAll(`.${OWN_LINE}`).forEach((view) => view.classList.remove(OWN_LINE));
  const wear = (element: HTMLElement, id: string) => {
    const name = given[id];
    element.dataset.part = "space";
    element.dataset.spaceId = id;
    if (name) element.dataset.style = name;
    else delete element.dataset.style;
    const values = [...everywhere, ...(look(name, "space")?.values ?? [])];
    for (const [attribute, properties] of FACETS) {
      element.toggleAttribute(attribute, values.some(({ property }) => (properties as readonly string[]).includes(property)));
    }
    // Lists and menus in the space need a surface nothing shows through.
    const surface = values.filter(({ property }) => property === "background-color").at(-1)?.value;
    if (surface) element.style.setProperty("--space-surface", surface);
    else element.style.removeProperty("--space-surface");
  };
  // A floating piece wears a look like any other space. No line of the layout runs along it.
  shell.querySelectorAll<HTMLElement>(".floating-piece").forEach((element) => wear(element, element.dataset.spaceId ?? ""));
  for (const group of areas.flatMap((area) => area.groups)) {
    const { element } = group;
    wear(element, group.id);
    for (const side of ["left", "top"] as const) {
      const line = edges.get(group.id)?.[side];
      drawLine(element, side, line);
      const part = line && partAfter(element, side);
      if (!part) continue;
      part.classList.add(OWN_LINE);
      // The handle that moves this line lies on it, and has a color of its own.
      const handles = part.parentElement!.parentElement!.querySelector(":scope > .dv-sash-container");
      handles?.children[[...part.parentElement!.children].indexOf(part) - 1]?.classList.add(OWN_LINE);
    }
  }
  for (const element of shell.querySelectorAll<HTMLElement>(".workspace-dock[data-dock-id]")) {
    const dock = spec?.docks.find((each) => each.id === element.dataset.dockId);
    for (const [at, side] of [["left", "right"], ["right", "left"], ["bottom", "top"]] as const) {
      if (element.classList.contains(`workspace-dock-${at}`)) drawLine(element, side, dock?.line);
    }
  }
}
