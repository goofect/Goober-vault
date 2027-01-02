import { Orientation, type SerializedDockview, type SerializedGridObject } from "dockview";
import type { LayoutChild, LayoutDiagnostic, LayoutDock, LayoutDocument, LayoutNode, LayoutPanelEntry } from "../../host";
import { resolveSplitWeights } from "./splitWeights";

type GroupState = { id: string; views: string[]; activeView?: string };
type ProjectedChild = { node: LayoutNode; weight: number; path: string };
export type LayoutSplitWeights = Record<string, Record<string, number>>;

export type LayoutProjection =
  | { ok: true; layout: SerializedDockview; diagnostics: LayoutDiagnostic[] }
  | { ok: false; diagnostic: LayoutDiagnostic };

export type DockAreaProjection = { dock: LayoutDock; layout: SerializedDockview };
export type FloatingTab = { id: string; component: string; title: string; params: Record<string, unknown> };
/** One piece that lies over the window. Its `id` is its space's, as the layout file names it. */
export type FloatingProjection = { id: string; tabs: FloatingTab[]; active: string };
export type LayoutAreasProjection =
  | { ok: true; main: SerializedDockview | null; docks: DockAreaProjection[]; floating: FloatingProjection[]; diagnostics: LayoutDiagnostic[] }
  | { ok: false; diagnostic: LayoutDiagnostic };

function stableJson(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(stableJson).join(",")}]`;
  if (value !== null && typeof value === "object") {
    const entries = Object.entries(value).sort(([left], [right]) => left.localeCompare(right));
    return `{${entries.map(([key, entry]) => `${JSON.stringify(key)}:${stableJson(entry)}`).join(",")}}`;
  }
  return JSON.stringify(value) ?? "null";
}

/** Stable non-cryptographic hash used only to invalidate per-device panel state. */
export function panelStateHash(
  kind: string,
  source: unknown,
  followFocus: unknown,
  target: unknown,
  view: unknown,
  tree: unknown = null,
): string {
  const serialized = stableJson([kind, source, followFocus, target, view, tree]);
  let hash = 0xcbf29ce484222325n;
  for (let index = 0; index < serialized.length; index += 1) {
    hash ^= BigInt(serialized.charCodeAt(index));
    hash = BigInt.asUintN(64, hash * 0x100000001b3n);
  }
  return hash.toString(16).padStart(16, "0");
}

export function panelStateHashes(document: LayoutDocument): Record<string, string> {
  const hashes: Record<string, string> = {};
  const visit = (node: LayoutNode) => {
    if (node.node_type === "split") {
      node.children.forEach((child) => visit(child.node));
    } else if (node.node_type === "tabs") {
      for (const panel of node.panels) {
        if (panel.kind !== "placeholder" && !Object.hasOwn(hashes, panel.id)) {
          hashes[panel.id] = panelStateHash(
            panel.kind,
            "source" in panel ? panel.source : null,
            "follow_focus" in panel ? panel.follow_focus : null,
            "target" in panel ? panel.target : null,
            "view" in panel ? panel.view : null,
            "tree" in panel ? panel.tree : null,
          );
        }
      }
    }
  };
  visit(document.spec.root);
  document.spec.docks.forEach((dock) => visit(dock.root));
  document.spec.floating?.forEach((piece) => visit(piece.root));
  return hashes;
}

type ProjectionContext = {
  layoutId: string;
  width: number;
  height: number;
  activeTabs: Readonly<Record<string, string>>;
  splitWeights: Readonly<LayoutSplitWeights>;
  panels: SerializedDockview["panels"];
  panelIds: Set<string>;
  reservedPanelIds: Set<string>;
  groupIds: Set<string>;
  diagnostics: LayoutDiagnostic[];
  nextPlaceholderId: number;
};

const panelKinds = new Set([
  "file_tree", "editor", "record", "list", "table", "board", "tree", "canvas", "diagnostics", "search", "tags", "outline", "links", "relations", "trash", "buttons", "heading", "text", "picture", "line", "ornament", "label", "property", "path", "surface",
]);

function componentForPanel(kind: string): string {
  if (kind === "file_tree") return "file-tree";
  if (kind === "editor") return "note";
  return kind;
}

function diagnostic(path: string, code: string, message: string): LayoutDiagnostic {
  return { path, code, message };
}

function isDiagnostic(value: SerializedGridObject<GroupState> | LayoutDiagnostic): value is LayoutDiagnostic {
  return "code" in value && "path" in value;
}

function weightsFor(
  children: Array<LayoutChild & { weightKey: string }>,
  splitId: string,
  splitWeights: Readonly<LayoutSplitWeights>,
  path: string,
):
  | { ok: true; weights: number[] }
  | { ok: false; diagnostic: LayoutDiagnostic } {
  if (children.length === 0) {
    return { ok: false, diagnostic: diagnostic(path, "layout_split_empty", "A split without children cannot be displayed.") };
  }
  const overrides = splitWeights[splitId] ?? {};
  return {
    ok: true,
    weights: resolveSplitWeights(children.map((child) => overrides[child.weightKey] ?? child.weight)),
  };
}

function isStructurallyValidLayoutNode(value: unknown): value is LayoutNode {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
  const node = value as Record<string, unknown>;
  if (node.node_type === "placeholder") {
    return (node.id === null || typeof node.id === "string") && typeof node.message === "string";
  }
  if (node.node_type === "tabs") {
    return typeof node.id === "string" && node.id.length > 0 && Array.isArray(node.panels);
  }
  if (
    node.node_type !== "split" ||
    typeof node.id !== "string" ||
    node.id.length === 0 ||
    (node.direction !== "row" && node.direction !== "column") ||
    !Array.isArray(node.children) ||
    node.children.length === 0
  ) {
    return false;
  }
  return node.children.every((child) => {
    if (child === null || typeof child !== "object" || Array.isArray(child)) return false;
    return isStructurallyValidLayoutNode((child as Record<string, unknown>).node);
  });
}

function hasVisiblePanel(node: LayoutNode): boolean {
  if (node.node_type === "tabs") return node.panels.length > 0;
  if (node.node_type === "split") return node.children.some((child) => hasVisiblePanel(child.node));
  return true;
}

function flattenedChildren(
  direction: "row" | "column",
  splitId: string,
  children: { weight: number | null; node: LayoutNode }[],
  splitWeights: Readonly<LayoutSplitWeights>,
  path: string,
): { ok: true; children: ProjectedChild[] } | { ok: false; diagnostic: LayoutDiagnostic } {
  const visibleChildren = children
    .map((child, index) => ({ ...child, weightKey: child.node.id ?? `${path}/children/${index}` }))
    .filter((child) => hasVisiblePanel(child.node));
  if (visibleChildren.length === 0) return { ok: true, children: [] };
  const normalized = weightsFor(visibleChildren, splitId, splitWeights, `${path}/children`);
  if (!normalized.ok) return normalized;

  const result: ProjectedChild[] = [];
  for (const [index, child] of visibleChildren.entries()) {
    const childPath = `${path}/children/${index}`;
    const weight = normalized.weights[index];
    if (child.node.node_type === "split" && child.node.direction === direction) {
      const nested = flattenedChildren(direction, child.node.id, child.node.children, splitWeights, childPath);
      if (!nested.ok) return nested;
      for (const grandchild of nested.children) {
        result.push({ ...grandchild, weight: weight * grandchild.weight });
      }
    } else {
      result.push({ node: child.node, weight, path: childPath });
    }
  }
  return { ok: true, children: result };
}

function uniqueId(context: ProjectionContext, requested: string, groups: boolean): string {
  const used = groups ? context.groupIds : context.panelIds;
  let result = requested;
  let suffix = 1;
  while (used.has(result)) {
    result = `${requested}_${suffix}`;
    suffix += 1;
  }
  used.add(result);
  return result;
}

function collectPanelIds(node: LayoutNode, ids: Set<string>) {
  if (node.node_type === "tabs") {
    for (const panel of node.panels) {
      if (panel.kind !== "placeholder") ids.add(panel.id);
    }
  } else if (node.node_type === "split") {
    for (const child of node.children) collectPanelIds(child.node, ids);
  }
}

function allPanelIds(document: LayoutDocument): Set<string> {
  const ids = new Set<string>();
  collectPanelIds(document.spec.root, ids);
  document.spec.docks.forEach((dock) => collectPanelIds(dock.root, ids));
  document.spec.floating?.forEach((piece) => collectPanelIds(piece.root, ids));
  return ids;
}

function placeholderPanel(
  context: ProjectionContext,
  path: string,
  title: string,
  message: string,
  raw: unknown,
  code: string,
): string {
  let id = `layout_placeholder_${context.nextPlaceholderId++}`;
  while (context.panelIds.has(id) || context.reservedPanelIds.has(id)) {
    id = `layout_placeholder_${context.nextPlaceholderId++}`;
  }
  context.panelIds.add(id);
  context.panels[id] = {
    id,
    contentComponent: "layout-placeholder",
    title,
    params: { layoutId: context.layoutId, message, raw },
  };
  context.diagnostics.push(diagnostic(path, code, message));
  return id;
}

function panelId(context: ProjectionContext, panel: LayoutPanelEntry, path: string): string {
  if (panel.kind === "placeholder") {
    return placeholderPanel(
      context,
      path,
      panel.name ?? panel.id ?? "Unavailable panel",
      panel.message,
      panel.raw,
      "layout_panel_placeholder",
    );
  }

  if (context.panelIds.has(panel.id)) {
    return placeholderPanel(
      context,
      path,
      panel.name,
      "This panel ID appears more than once in the layout.",
      panel.raw,
      "layout_panel_id_duplicate",
    );
  }
  if (!panelKinds.has(panel.kind)) {
    return placeholderPanel(
      context,
      path,
      panel.name,
      `Panel kind '${panel.kind}' is not supported by this app version.`,
      panel.raw,
      "layout_panel_kind_unknown",
    );
  }

  context.panelIds.add(panel.id);
  context.panels[panel.id] = {
    id: panel.id,
    contentComponent: componentForPanel(panel.kind),
    title: panel.name,
    params: {
      layoutId: context.layoutId,
      panelId: panel.id,
      panelHash: panelStateHash(
        panel.kind,
        "source" in panel ? panel.source : null,
        "follow_focus" in panel ? panel.follow_focus : null,
        "target" in panel ? panel.target : null,
        "view" in panel ? panel.view : null,
        "tree" in panel ? panel.tree : null,
      ),
      panelName: panel.name,
      ...( "source" in panel ? { source: panel.source } : {}),
      ...( "follow_focus" in panel ? { followFocus: panel.follow_focus } : {}),
      ...( "target" in panel && panel.target ? { target: panel.target } : {}),
      ...( "view" in panel ? { view: panel.view } : {}),
      ...( "items" in panel && panel.items ? { items: panel.items.map((item) => ({ ...item })) } : {}),
      ...( "menu" in panel && panel.menu ? { menu: panel.menu } : {}),
      ...( "text" in panel ? { text: panel.text } : {}),
      ...( "image" in panel ? { image: panel.image } : {}),
      ...( "fit" in panel && panel.fit ? { fit: panel.fit } : {}),
      ...( "line" in panel && panel.line ? { line: panel.line } : {}),
      ...( "ornament" in panel ? { ornament: panel.ornament } : {}),
      ...( "motion" in panel && panel.motion ? { motion: panel.motion } : {}),
      ...( "color" in panel && panel.color ? { color: panel.color } : {}),
      ...( "form" in panel && panel.form ? { form: panel.form } : {}),
      ...( "value" in panel && panel.value ? { value: panel.value } : {}),
      ...( "property" in panel && panel.property ? { property: panel.property } : {}),
      ...( "options" in panel && panel.options ? { options: panel.options } : {}),
      ...( "properties" in panel && panel.properties ? { properties: panel.properties } : {}),
      ...( "tree" in panel && panel.tree ? { tree: panel.tree } : {}),
    },
  };
  return panel.id;
}

function groupLeaf(
  context: ProjectionContext,
  nodeId: string | null,
  entries: LayoutPanelEntry[],
  path: string,
  size: number,
): SerializedGridObject<GroupState> {
  const requestedId = nodeId ?? `layout_placeholder_group_${context.nextPlaceholderId++}`;
  const id = uniqueId(context, requestedId, true);
  const views = entries.map((entry, index) => panelId(context, entry, `${path}/panels/${index}`));
  const preferredActive = context.activeTabs[requestedId];
  const activeView = preferredActive && views.includes(preferredActive) ? preferredActive : views[0];
  return {
    type: "leaf",
    size,
    data: { id, views, ...(activeView ? { activeView } : {}) },
  };
}

function projectedNode(
  context: ProjectionContext,
  node: LayoutNode,
  path: string,
  size: number,
  splitWeights: Readonly<LayoutSplitWeights>,
): SerializedGridObject<GroupState> | LayoutDiagnostic {
  if (node.node_type === "tabs") {
    if (node.panels.length === 0) {
      return diagnostic(path, "layout_tabs_empty", "An empty tabs group is kept in the layout file but is not displayed.");
    }
    return groupLeaf(context, node.id, node.panels, path, size);
  }
  if (node.node_type === "placeholder") {
    const id = placeholderPanel(
      context,
      path,
      node.type_name ?? "Unavailable layout node",
      node.message,
      node.raw,
      "layout_node_placeholder",
    );
    return {
      type: "leaf",
      size,
      data: { id: uniqueId(context, `layout_placeholder_group_${context.nextPlaceholderId++}`, true), views: [id], activeView: id },
    };
  }

  const children = flattenedChildren(node.direction, node.id, node.children, splitWeights, path);
  if (!children.ok) return children.diagnostic;
  if (children.children.length === 0) {
    return diagnostic(path, "layout_split_empty", "This split has no visible panels.");
  }
  const axisSize = node.direction === "row" ? context.width : context.height;
  const projected = children.children.map((child) => {
    const childSize = axisSize * child.weight;
    return projectedNode(context, child.node, child.path, childSize, context.splitWeights);
  });
  const failed = projected.find(isDiagnostic);
  if (failed) return failed;
  return { type: "branch", size, data: projected as SerializedGridObject<GroupState>[] };
}

/** Converts a parsed D81 layout tree to Dockview's pixel-sized runtime tree. */
export function projectLayoutToDockview(
  document: LayoutDocument,
  width: number,
  height: number,
  activeTabs: Readonly<Record<string, string>> = {},
  duplicatePanelIds: ReadonlySet<string> = new Set(),
  reservedPanelIds: ReadonlySet<string> = new Set(),
  splitWeights: Readonly<LayoutSplitWeights> = {},
): LayoutProjection {
  if (!Number.isFinite(width) || width < 0 || !Number.isFinite(height) || height < 0) {
    return {
      ok: false,
      diagnostic: diagnostic("/root", "layout_size_invalid", "Workspace dimensions must be finite and non-negative."),
    };
  }

  const context: ProjectionContext = {
    layoutId: document.spec.id,
    width,
    height,
    activeTabs,
    splitWeights,
    panels: {},
    panelIds: new Set(duplicatePanelIds),
    reservedPanelIds: new Set(reservedPanelIds),
    groupIds: new Set(),
    diagnostics: [...document.diagnostics],
    nextPlaceholderId: 1,
  };
  const rootNode = document.spec.root;
  collectPanelIds(rootNode, context.reservedPanelIds);
  reservedPanelIds.forEach((id) => context.reservedPanelIds.add(id));
  let orientation = Orientation.HORIZONTAL;
  let root: SerializedGridObject<GroupState>;

  if (rootNode.node_type === "split") {
    orientation = rootNode.direction === "row" ? Orientation.HORIZONTAL : Orientation.VERTICAL;
    const children = flattenedChildren(rootNode.direction, rootNode.id, rootNode.children, splitWeights, "/root");
    if (!children.ok) return { ok: false, diagnostic: children.diagnostic };
    if (children.children.length === 0) {
      return {
        ok: false,
        diagnostic: diagnostic("/root", "layout_root_empty", "The selected layout has no visible panels; the code fallback remains active."),
      };
    }
    const axisSize = rootNode.direction === "row" ? width : height;
    const crossSize = rootNode.direction === "row" ? height : width;
    const projected = children.children.map((child) =>
      projectedNode(context, child.node, child.path, axisSize * child.weight, splitWeights));
    const failed = projected.find(isDiagnostic);
    if (failed) return { ok: false, diagnostic: failed };
    root = { type: "branch", size: crossSize, data: projected as SerializedGridObject<GroupState>[] };
  } else {
    if (rootNode.node_type === "tabs" && rootNode.panels.length === 0) {
      return {
        ok: false,
        diagnostic: diagnostic("/root", "layout_root_empty", "The selected layout has no visible panels; the code fallback remains active."),
      };
    }
    const projectedRoot = projectedNode(context, rootNode, "/root", width, splitWeights);
    if (isDiagnostic(projectedRoot)) return { ok: false, diagnostic: projectedRoot };
    // Dockview restores only a grid whose root is a branch, so a lone group goes inside one.
    root = { type: "branch", size: height, data: [projectedRoot] };
  }

  return {
    ok: true,
    layout: {
      grid: { root, width, height, orientation },
      panels: context.panels,
    },
    diagnostics: context.diagnostics,
  };
}

/** Projects the main work area and each declared D86 dock into independent Dockview roots. */
export function projectLayoutAreas(
  document: LayoutDocument,
  width: number,
  height: number,
  activeTabs: Readonly<Record<string, string>> = {},
  splitWeights: Readonly<LayoutSplitWeights> = {},
  dockSizes: Readonly<Record<string, number>> = {},
): LayoutAreasProjection {
  if (!Number.isFinite(width) || width < 0 || !Number.isFinite(height) || height < 0) {
    return {
      ok: false,
      diagnostic: diagnostic("/root", "layout_size_invalid", "Workspace dimensions must be finite and non-negative."),
    };
  }

  const rootValue = (document as unknown as { spec?: { root?: unknown } }).spec?.root;
  if (!isStructurallyValidLayoutNode(rootValue)) {
    return {
      ok: false,
      diagnostic: diagnostic("/root", "layout_root_invalid", "The selected layout root is missing or structurally invalid; the code fallback remains active."),
    };
  }
  const rootNode = rootValue;
  // A dock the file marks hidden is not projected, so its panels are never mounted. Its panels stay
  // declared (and reserved below), so IDs and saved state survive hiding and showing it again.
  const shownDocks = document.spec.docks.filter((dock) => !dock.hidden);
  const visibleDocks = shownDocks.filter((dock) => hasVisiblePanel(dock.root));
  const emptyDocks = shownDocks.filter((dock) => !hasVisiblePanel(dock.root));
  const visiblePieces = (document.spec.floating ?? []).filter((piece) => !piece.place.hidden && hasVisiblePanel(piece.root));
  if (!hasVisiblePanel(rootNode) && visibleDocks.length === 0 && visiblePieces.length === 0) {
    return {
      ok: false,
      diagnostic: diagnostic("/root", "layout_root_empty", "The selected layout has no visible panels; the code fallback remains active."),
    };
  }

  const bySide = new Map(visibleDocks.map((dock) => [dock.side, dock]));
  const left = bySide.get("left");
  const right = bySide.get("right");
  const top = bySide.get("top");
  const bottom = bySide.get("bottom");
  const sizeOf = (dock: LayoutDock | undefined) => dock ? (dockSizes[dock.id] ?? dock.size) : 0;
  const centerWidth = Math.max(0, width - width * sizeOf(left) - width * sizeOf(right));
  const centerHeight = Math.max(0, height - height * sizeOf(top) - height * sizeOf(bottom));
  const reservedPanelIds = allPanelIds(document);
  const mainProjection = hasVisiblePanel(rootNode)
    ? projectLayoutToDockview(document, centerWidth, centerHeight, activeTabs, new Set(), reservedPanelIds, splitWeights)
    : null;
  if (mainProjection && !mainProjection.ok) return mainProjection;
  const main = mainProjection?.layout ?? null;

  const usedPanelIds = new Set(main ? Object.keys(main.panels) : []);
  const projectedDocks: DockAreaProjection[] = [];
  const diagnostics = [
    ...(mainProjection?.diagnostics ?? []),
    ...emptyDocks.map((dock) => ({
      path: `/docks/${dock.id}`,
      code: "layout_dock_empty",
      message: `Dock '${dock.id}' has no visible panels and is hidden.`,
    })),
  ];
  for (const dock of visibleDocks) {
    const dockWidth = dock.side === "left" || dock.side === "right"
      ? width * sizeOf(dock)
      : centerWidth;
    const dockHeight = dock.side === "top" || dock.side === "bottom"
      ? height * sizeOf(dock)
      : height;
    const scopedDocument: LayoutDocument = {
      ...document,
      spec: { ...document.spec, root: dock.root, docks: [] },
      diagnostics: [],
    };
    const projection = projectLayoutToDockview(
      scopedDocument,
      dockWidth,
      dockHeight,
      activeTabs,
      usedPanelIds,
      reservedPanelIds,
      splitWeights,
    );
    if (!projection.ok) {
      diagnostics.push({
        path: `/docks/${dock.id}`,
        code: "layout_dock_empty",
        message: `Dock '${dock.id}' has no visible panels and is hidden.`,
      });
      continue;
    }
    Object.keys(projection.layout.panels).forEach((panelId) => usedPanelIds.add(panelId));
    diagnostics.push(...projection.diagnostics);
    projectedDocks.push({ dock, layout: projection.layout });
  }
  const floating: FloatingProjection[] = [];
  for (const piece of visiblePieces) {
    const scopedDocument: LayoutDocument = {
      ...document,
      spec: { ...document.spec, root: piece.root, docks: [], floating: [] },
      diagnostics: [],
    };
    const projection = projectLayoutToDockview(scopedDocument, piece.place.width, piece.place.height, activeTabs, usedPanelIds, reservedPanelIds);
    if (!projection.ok) {
      diagnostics.push(projection.diagnostic);
      continue;
    }
    const tabs = Object.values(projection.layout.panels).map((panel) => ({
      id: panel.id,
      component: panel.contentComponent ?? "layout-placeholder",
      title: panel.title ?? panel.id,
      params: (panel.params ?? {}) as Record<string, unknown>,
    }));
    tabs.forEach((tab) => usedPanelIds.add(tab.id));
    diagnostics.push(...projection.diagnostics);
    const saved = activeTabs[piece.root.id ?? ""];
    floating.push({ id: piece.root.id ?? tabs[0].id, tabs, active: tabs.some((tab) => tab.id === saved) ? saved : tabs[0].id });
  }
  if (!main && projectedDocks.length === 0 && floating.length === 0) {
    return {
      ok: false,
      diagnostic: diagnostic("/root", "layout_root_empty", "The selected layout has no visible panels; the code fallback remains active."),
    };
  }
  return { ok: true, main, docks: projectedDocks, floating, diagnostics };
}
