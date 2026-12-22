import { Orientation, type SerializedDockview } from "dockview";
import type { DockAreaProjection } from "./layoutProjection";

/** The Problems panel "Show problems" adds when no layout shows one (REQ-WRK-07). It exists
 *  only on screen: it is never written to a layout file or to device state. */
export const PROBLEMS_PANEL = "show-problems";

export const PROBLEMS_DOCK: DockAreaProjection = {
  dock: {
    // Made when the layout has no right dock.
    id: "problems",
    side: "right",
    size: 0.25,
    strip: "folded",
    hidden: false,
    root: { node_type: "tabs", id: "problems-tabs", panels: [] },
  },
  layout: {
    grid: {
      root: { type: "branch", size: 0, data: [{ type: "leaf", size: 0, data: { id: "problems-tabs", views: [] } }] },
      width: 0,
      height: 0,
      orientation: Orientation.HORIZONTAL,
    },
    panels: {},
  },
};

type Node = { type: string; data: unknown };
type Leaf = { views: string[]; activeView?: string };

/** The first panel of a kind in what Dockview holds. */
export function findPanel(layout: SerializedDockview | null | undefined, component: string): string | undefined {
  return Object.values(layout?.panels ?? {}).find((panel) => panel.contentComponent === component)?.id;
}

export const findProblems = (layout: SerializedDockview | null | undefined) => findPanel(layout, "diagnostics");

/** A dock's layout with the panel as one more tab, in front unless the person left it. */
export function withProblems(layout: SerializedDockview, inFront = true): SerializedDockview {
  const next = structuredClone(layout);
  let node = next.grid.root as Node;
  while (node.type === "branch") node = (node.data as Node[])[0];
  const leaf = node.data as Leaf;
  leaf.views.push(PROBLEMS_PANEL);
  if (inFront || !leaf.activeView) leaf.activeView = PROBLEMS_PANEL;
  next.panels[PROBLEMS_PANEL] = {
    id: PROBLEMS_PANEL,
    contentComponent: "diagnostics",
    title: "Problems",
    params: { panelName: "Problems" },
  };
  return next;
}

/** What Dockview holds, as the layout file knows it: without the added panel. */
export function withoutProblems(snapshot: SerializedDockview): SerializedDockview {
  if (!snapshot.panels[PROBLEMS_PANEL]) return snapshot;
  const next = structuredClone(snapshot);
  delete next.panels[PROBLEMS_PANEL];
  const keep = (node: Node): boolean => {
    if (node.type === "branch") {
      const children = (node.data as Node[]).filter(keep);
      node.data = children;
      return children.length > 0;
    }
    const leaf = node.data as Leaf;
    leaf.views = leaf.views.filter((view) => view !== PROBLEMS_PANEL);
    if (leaf.activeView === PROBLEMS_PANEL) leaf.activeView = leaf.views[0];
    return leaf.views.length > 0;
  };
  keep(next.grid.root as Node);
  return next;
}
