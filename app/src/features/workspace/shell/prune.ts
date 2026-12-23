import type { LayoutNode, PanelViewState, WorkspaceState } from "../../../host";
import type { state } from "../../../state/vault";
import { panelStateHashes } from "../layoutProjection";

export function panelPreferenceKey(params: Record<string, unknown> | undefined) {
  const layoutId = params?.layoutId;
  const panelId = params?.panelId;
  const panelHash = params?.panelHash;
  return typeof layoutId === "string" && typeof panelId === "string" && typeof panelHash === "string"
    ? { layoutId, panelId, panelHash }
    : null;
}

export function pruneFoldedDocks(
  current: NonNullable<WorkspaceState["folded_docks"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["folded_docks"]> {
  let changed = false;
  const next: NonNullable<WorkspaceState["folded_docks"]> = {};
  const docks = new Map(registry.layouts.map((layout) => [
    layout.spec.id,
    new Set(layout.spec.docks.map((dock) => dock.id)),
  ]));
  for (const [layoutId, states] of Object.entries(current)) {
    const declared = docks.get(layoutId);
    if (!declared) {
      changed = true;
      continue;
    }
    const retained: Record<string, boolean> = {};
    for (const [dockId, folded] of Object.entries(states)) {
      if (declared.has(dockId) && folded) retained[dockId] = true;
      else changed = true;
    }
    if (Object.keys(retained).length) next[layoutId] = retained;
    else if (Object.keys(states).length) changed = true;
  }
  return changed ? next : current;
}

export function prunePanelPreferences(
  current: WorkspaceState["panel_views"],
  registry: NonNullable<typeof state.layoutRegistry>,
): WorkspaceState["panel_views"] {
  let changed = false;
  const next: WorkspaceState["panel_views"] = {};
  const layouts = new Map(registry.layouts.map((layout) => [layout.spec.id, layout]));
  for (const [layoutId, panels] of Object.entries(current)) {
    const layout = layouts.get(layoutId);
    if (!layout) {
      changed = true;
      continue;
    }
    const hashes = panelStateHashes(layout);
    const retained: Record<string, PanelViewState> = {};
    for (const [panelId, preferences] of Object.entries(panels)) {
      if (hashes[panelId] === preferences.panel_hash) retained[panelId] = preferences;
      else changed = true;
    }
    if (Object.keys(retained).length) next[layoutId] = retained;
    else if (Object.keys(panels).length) changed = true;
  }
  return changed ? next : current;
}

export function pruneDockSizes(
  current: NonNullable<WorkspaceState["dock_sizes"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["dock_sizes"]> {
  let changed = false;
  const next: NonNullable<WorkspaceState["dock_sizes"]> = {};
  const docks = new Map(registry.layouts.map((layout) => [
    layout.spec.id,
    new Set(layout.spec.docks.map((dock) => dock.id)),
  ]));
  for (const [layoutId, sizes] of Object.entries(current)) {
    const declared = docks.get(layoutId);
    if (!declared) {
      changed = true;
      continue;
    }
    const retained = Object.fromEntries(Object.entries(sizes).filter(([dockId]) => declared.has(dockId)));
    if (Object.keys(retained).length !== Object.keys(sizes).length) changed = true;
    if (Object.keys(retained).length) next[layoutId] = retained;
  }
  return changed ? next : current;
}

/** Drops folded spaces that no layout declares any more. */
export function pruneFoldedSpaces(
  current: NonNullable<WorkspaceState["folded_spaces"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["folded_spaces"]> {
  const next: NonNullable<WorkspaceState["folded_spaces"]> = {};
  for (const { spec } of registry.layouts) {
    const spaces = new Set<string>();
    const visit = (node: LayoutNode) => {
      if (node.node_type === "tabs") spaces.add(node.id);
      else if (node.node_type === "split") node.children.forEach((child) => visit(child.node));
    };
    visit(spec.root);
    spec.docks.forEach((dock) => visit(dock.root));
    spec.floating?.forEach((piece) => visit(piece.root));
    const kept = Object.entries(current[spec.id] ?? {}).filter(([id, folded]) => folded && spaces.has(id));
    if (kept.length) next[spec.id] = Object.fromEntries(kept);
  }
  const count = (all: typeof next) => Object.values(all).reduce((sum, spaces) => sum + Object.keys(spaces).length, Object.keys(all).length);
  return count(next) === count(current) ? current : next;
}

/** Drops this device's sizes for spaces and docks that no longer keep theirs. */
export function pruneKeptSizes(
  current: NonNullable<WorkspaceState["kept_sizes"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["kept_sizes"]> {
  const next: NonNullable<WorkspaceState["kept_sizes"]> = {};
  let changed = Object.keys(current).some((id) => !registry.layouts.some((layout) => layout.spec.id === id));
  for (const { spec } of registry.layouts) {
    const own = current[spec.id];
    if (!own) continue;
    const keeping = new Set(spec.docks.filter((dock) => dock.keep).map((dock) => dock.id));
    const visit = (node: LayoutNode) => {
      if (node.node_type === "tabs" && node.keep) keeping.add(node.id);
      else if (node.node_type === "split") node.children.forEach((child) => visit(child.node));
    };
    visit(spec.root);
    const kept = Object.entries(own).filter(([id]) => keeping.has(id));
    if (kept.length !== Object.keys(own).length) changed = true;
    if (kept.length) next[spec.id] = Object.fromEntries(kept);
  }
  return changed ? next : current;
}

export function pruneSplitWeights(
  current: NonNullable<WorkspaceState["split_weights"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["split_weights"]> {
  let changed = false;
  const next: NonNullable<WorkspaceState["split_weights"]> = {};
  const declaredByLayout = new Map<string, Map<string, Set<string>>>();
  for (const layout of registry.layouts) {
    const splits = new Map<string, Set<string>>();
    const visit = (node: LayoutNode, path: string) => {
      if (node.node_type !== "split") return;
      splits.set(node.id, new Set(node.children.map((child, index) => child.node.id ?? `${path}/children/${index}`)));
      node.children.forEach((child, index) => visit(child.node, `${path}/children/${index}`));
    };
    visit(layout.spec.root, "/root");
    layout.spec.docks.forEach((dock) => visit(dock.root, "/root"));
    declaredByLayout.set(layout.spec.id, splits);
  }

  for (const [layoutId, splitStates] of Object.entries(current)) {
    const declaredSplits = declaredByLayout.get(layoutId);
    if (!declaredSplits) {
      changed = true;
      continue;
    }
    const retainedSplits: Record<string, Record<string, number>> = {};
    for (const [splitId, weights] of Object.entries(splitStates)) {
      const declaredChildren = declaredSplits.get(splitId);
      if (!declaredChildren) {
        changed = true;
        continue;
      }
      const retained = Object.fromEntries(Object.entries(weights).filter(([childId]) => declaredChildren.has(childId)));
      if (Object.keys(retained).length !== Object.keys(weights).length) changed = true;
      if (Object.keys(retained).length) retainedSplits[splitId] = retained;
    }
    if (Object.keys(retainedSplits).length) next[layoutId] = retainedSplits;
  }
  return changed ? next : current;
}
