import type { LayoutDiagnostic, LayoutDocument, LayoutNode } from "../../host";
import type { SerializedDockview } from "dockview";
import { normalizeWeights } from "./splitWeights";

type JsonRecord = Record<string, unknown>;
type RuntimeGroup = { id: string; views: string[] };
type RuntimeNode =
  | { type: "leaf"; id: string; views: string[]; size: number }
  | { type: "branch"; children: RuntimeNode[]; size: number };
type BuiltRuntimeNode =
  | { ok: true; value: JsonRecord }
  | { ok: false; diagnostic: LayoutDiagnostic };
type ExistingTab = { id: string; raw: JsonRecord; panelIds: Set<string>; groupIds: Set<string> };
type ExistingSplit = {
  id: string;
  raw: JsonRecord;
  direction: "row" | "column";
  panelIds: Set<string>;
  groupIds: Set<string>;
  depth: number;
  ancestors: string[];
};
type ExistingLayout = {
  tabs: Map<string, ExistingTab>;
  panels: Map<string, unknown>;
  panelPositions: Map<string, { groupId: string; index: number }>;
  splits: ExistingSplit[];
  nodeIds: Set<string>;
};

export type LayoutMovementCapture =
  | { ok: true; changed: boolean; raw: unknown }
  | { ok: false; diagnostic: LayoutDiagnostic };

export type LayoutMoveTarget = { areaId: string; groupId: string; label: string };

function diagnostic(path: string, code: string, message: string): LayoutDiagnostic {
  return { path, code, message };
}

function record(value: unknown): JsonRecord | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as JsonRecord
    : undefined;
}

function indexExistingNode(
  parsed: LayoutNode,
  rawValue: unknown,
  index: ExistingLayout,
  depth: number,
  ancestors: string[],
): { groupIds: Set<string>; panelIds: Set<string>; diagnostic?: LayoutDiagnostic } {
  if (parsed.node_type === "placeholder") {
    return { groupIds: new Set(), panelIds: new Set(), diagnostic: diagnostic("/root", "layout_move_placeholder", "Move panels only after unavailable layout entries have been resolved.") };
  }
  const nodeId = parsed.id;
  const raw = record(rawValue);
  if (!raw || index.nodeIds.has(nodeId)) {
    return { groupIds: new Set(), panelIds: new Set(), diagnostic: diagnostic("/root", "layout_move_raw_invalid", "The retained layout data no longer matches its parsed tree.") };
  }
  index.nodeIds.add(nodeId);
  if (parsed.node_type === "tabs") {
    if (!Array.isArray(raw.tabs) || raw.tabs.length !== parsed.panels.length) {
      return { groupIds: new Set(), panelIds: new Set(), diagnostic: diagnostic(`/root/${parsed.id}`, "layout_move_raw_invalid", "The retained tabs node is invalid.") };
    }
    const panelIds = new Set<string>();
    for (const [panelIndex, parsedPanel] of parsed.panels.entries()) {
      if (parsedPanel.kind === "placeholder") {
        return { groupIds: new Set(), panelIds, diagnostic: diagnostic(`/root/${parsed.id}`, "layout_move_placeholder", "Move panels only after unavailable layout entries have been resolved.") };
      }
      const rawPanel = record(raw.tabs[panelIndex]);
      if (!rawPanel || (rawPanel.id !== undefined && rawPanel.id !== parsedPanel.id) || index.panels.has(parsedPanel.id)) {
        return { groupIds: new Set(), panelIds, diagnostic: diagnostic(`/root/${parsed.id}`, "layout_move_raw_invalid", "The retained panel list no longer matches the parsed layout.") };
      }
      panelIds.add(parsedPanel.id);
      index.panels.set(parsedPanel.id, raw.tabs[panelIndex]);
      index.panelPositions.set(parsedPanel.id, { groupId: parsed.id, index: panelIndex });
    }
    index.tabs.set(parsed.id, { id: parsed.id, raw, panelIds, groupIds: new Set([parsed.id]) });
    return { groupIds: new Set([parsed.id]), panelIds };
  }

  if (raw.type !== parsed.direction || !Array.isArray(raw.children) || raw.children.length !== parsed.children.length) {
    return { groupIds: new Set(), panelIds: new Set(), diagnostic: diagnostic(`/root/${parsed.id}`, "layout_move_raw_invalid", "The retained split no longer matches its parsed children.") };
  }
  const direction = parsed.direction;
  const split: ExistingSplit = {
    id: parsed.id,
    raw,
    direction,
    panelIds: new Set(),
    groupIds: new Set(),
    depth,
    ancestors,
  };
  index.splits.push(split);
  for (const [childIndex, child] of parsed.children.entries()) {
    const childResult = indexExistingNode(child.node, raw.children[childIndex], index, depth + 1, [...ancestors, parsed.id]);
    if (childResult.diagnostic) return childResult;
    childResult.panelIds.forEach((panelId) => split.panelIds.add(panelId));
    childResult.groupIds.forEach((groupId) => split.groupIds.add(groupId));
  }
  return { groupIds: split.groupIds, panelIds: split.panelIds };
}

function readRuntimeNode(value: unknown, groups: Map<string, RuntimeGroup>): RuntimeNode | LayoutDiagnostic {
  const node = record(value);
  if (!node || (node.type !== "leaf" && node.type !== "branch") ||
      typeof node.size !== "number" || !Number.isFinite(node.size) || node.size <= 0) {
    return diagnostic("/root", "layout_move_snapshot_invalid", "The current workspace structure or pane sizes are invalid.");
  }
  if (node.type === "branch") {
    if (!Array.isArray(node.data)) {
      return diagnostic("/root", "layout_move_snapshot_invalid", "The current workspace structure cannot be read safely.");
    }
    const children: RuntimeNode[] = [];
    for (const child of node.data) {
      const parsed = readRuntimeNode(child, groups);
      if ("code" in parsed) return parsed;
      children.push(parsed);
    }
    // Dockview wraps a lone group in a root branch; the layout tree has no such node.
    if (children.length === 1 && children[0]!.type === "leaf") return children[0]!;
    return { type: "branch", children, size: node.size };
  }
  const data = record(node.data);
  if (!data || typeof data.id !== "string" || !Array.isArray(data.views) ||
      data.views.some((view) => typeof view !== "string") || groups.has(data.id)) {
    return diagnostic("/root", "layout_move_snapshot_invalid", "The current workspace groups or panel IDs are invalid.");
  }
  const views = data.views as string[];
  groups.set(data.id, { id: data.id, views });
  return { type: "leaf", id: data.id, views, size: node.size };
}

function runtimeIds(node: RuntimeNode): { groupIds: Set<string>; panelIds: Set<string> } {
  if (node.type === "leaf") return { groupIds: new Set([node.id]), panelIds: new Set(node.views) };
  const groupIds = new Set<string>();
  const panelIds = new Set<string>();
  for (const child of node.children) {
    const ids = runtimeIds(child);
    ids.groupIds.forEach((id) => groupIds.add(id));
    ids.panelIds.forEach((id) => panelIds.add(id));
  }
  return { groupIds, panelIds };
}

function visibleShape(value: unknown, availableGroups: ReadonlySet<string>): unknown {
  const node = record(value);
  if (!node || (node.type !== "leaf" && node.type !== "branch")) return null;
  if (node.type === "leaf") {
    const data = record(node.data);
    if (!data || typeof data.id !== "string" || !Array.isArray(data.views) || data.views.length === 0 || !availableGroups.has(data.id)) return null;
    return { type: "leaf", id: data.id };
  }
  if (!Array.isArray(node.data)) return null;
  const children = node.data.map((child) => visibleShape(child, availableGroups)).filter((child) => child !== null);
  if (children.length === 0) return null;
  if (children.length === 1) return children[0];
  return { type: "branch", children };
}

function sameVisibleShape(expected: SerializedDockview, snapshot: SerializedDockview, availableGroups: ReadonlySet<string>): boolean {
  return JSON.stringify(visibleShape(expected.grid.root, availableGroups)) ===
    JSON.stringify(visibleShape(snapshot.grid.root, availableGroups));
}

function runtimeDirection(depth: number, orientation: SerializedDockview["grid"]["orientation"]): "row" | "column" {
  const horizontal = orientation === "HORIZONTAL";
  const isHorizontal = depth % 2 === 0 ? horizontal : !horizontal;
  return isHorizontal ? "row" : "column";
}

function sameSet(left: ReadonlySet<string>, right: ReadonlySet<string>): boolean {
  return left.size === right.size && [...left].every((value) => right.has(value));
}

function clearPanelsDeep(value: unknown): void {
  const node = record(value);
  if (!node) return;
  if (Array.isArray(node.tabs)) node.tabs = [];
  else if ((node.type === "row" || node.type === "column") && Array.isArray(node.children)) node.children.forEach(clearPanelsDeep);
}

function appendOrphans(root: JsonRecord, orphanNodes: JsonRecord[], orientation: "row" | "column"): JsonRecord {
  if (orphanNodes.length === 0) return root;
  if ((root.type === "row" || root.type === "column") && Array.isArray(root.children)) {
    const existingCount = root.children.length;
    const existingWeights = Array.isArray(root.weights) && root.weights.length === existingCount
      ? root.weights
      : root.children.map(() => 1);
    root.children.push(...orphanNodes);
    root.weights = normalizeWeights([...existingWeights, ...orphanNodes.map(() => 1)]);
    return root;
  }
  return {
    type: orientation,
    weights: normalizeWeights([1, ...orphanNodes.map(() => 1)]),
    children: [root, ...orphanNodes],
  };
}

function rebuildRuntimeTree(
  runtime: RuntimeNode,
  index: ExistingLayout,
  rawPanels: ReadonlyMap<string, unknown>,
  groups: ReadonlyMap<string, RuntimeGroup>,
  orientation: SerializedDockview["grid"]["orientation"],
): BuiltRuntimeNode {
  const usedNodeIds = new Set(index.nodeIds);
  const usedTabs = new Set<string>();
  const usedSplits = new Set<string>();

  const build = (node: RuntimeNode, depth: number): BuiltRuntimeNode => {
    if (node.type === "leaf") {
      const existing = index.tabs.get(node.id);
      if (existing) {
        existing.raw.tabs = node.views.map((panelId) => rawPanels.get(panelId));
        usedTabs.add(node.id);
        return { ok: true, value: existing.raw };
      }
      if (usedNodeIds.has(node.id)) {
        return { ok: false, diagnostic: diagnostic("/root", "layout_move_group_id_collision", "A new workspace group reused an existing layout node ID.") };
      }
      usedNodeIds.add(node.id);
      usedTabs.add(node.id);
      return { ok: true, value: { tabs: node.views.map((panelId) => rawPanels.get(panelId)) } };
    }

    const ids = runtimeIds(node);
    const direction = runtimeDirection(depth, orientation);
    let match: ExistingSplit | undefined;
    let bestScore = 0;
    for (const candidate of index.splits) {
      if (usedSplits.has(candidate.id)) continue;
      const panelOverlap = [...candidate.panelIds].filter((id) => ids.panelIds.has(id)).length;
      const groupOverlap = [...candidate.groupIds].filter((id) => ids.groupIds.has(id)).length;
      const exactPanels = sameSet(candidate.panelIds, ids.panelIds);
      if (!exactPanels && panelOverlap === 0 && groupOverlap === 0) continue;
      const score = (exactPanels ? 1_000_000 : 0) + panelOverlap * 10_000 +
        groupOverlap * 100 + (candidate.direction === direction ? 10 : 0) - Math.abs(candidate.depth - depth);
      if (score > bestScore) {
        match = candidate;
        bestScore = score;
      }
    }

    const split = match?.raw ?? { type: direction };
    if (match) {
      usedSplits.add(match.id);
    }
    split.type = direction;
    const weights = normalizeWeights(node.children.map((child) => child.size));
    const children: JsonRecord[] = [];
    for (const child of node.children) {
      const built = build(child, depth + 1);
      if (!built.ok) return built;
      children.push(built.value);
    }
    split.weights = weights;
    split.children = children;
    return { ok: true, value: split };
  };

  const builtRoot = build(runtime, 0);
  if (!builtRoot.ok) return builtRoot;

  const activeGroupIds = new Set([...groups.values()].filter((group) => group.views.length > 0).map((group) => group.id));
  const orphanNodes: JsonRecord[] = [];
  const coveredTabs = new Set<string>();
  const orphanSplits = index.splits
    .filter((split) => !usedSplits.has(split.id) && ![...split.groupIds].some((id) => activeGroupIds.has(id)))
    .sort((left, right) => left.depth - right.depth);
  const selectedOrphans = new Set<string>();
  for (const split of orphanSplits) {
    if (split.ancestors.some((ancestor) => selectedOrphans.has(ancestor))) continue;
    const copy = JSON.parse(JSON.stringify(split.raw)) as JsonRecord;
    clearPanelsDeep(copy);
    orphanNodes.push(copy);
    selectedOrphans.add(split.id);
    split.groupIds.forEach((id) => coveredTabs.add(id));
  }
  for (const tab of index.tabs.values()) {
    if (usedTabs.has(tab.id) || coveredTabs.has(tab.id)) continue;
    tab.raw.tabs = [];
    orphanNodes.push(tab.raw);
  }

  return {
    ok: true,
    value: appendOrphans(builtRoot.value, orphanNodes, runtimeDirection(0, orientation)),
  };
}

function rewritePanelLists(
  node: LayoutNode,
  rawValue: unknown,
  groups: ReadonlyMap<string, RuntimeGroup>,
  rawPanels: ReadonlyMap<string, unknown>,
  declaredGroups: ReadonlySet<string>,
): LayoutDiagnostic | undefined {
  if (node.node_type === "placeholder") {
    return diagnostic("/root", "layout_move_placeholder", "Move panels only after unavailable layout entries have been resolved.");
  }
  const rawNode = record(rawValue);
  if (!rawNode) {
    return diagnostic("/root", "layout_move_raw_invalid", "The retained layout node is invalid.");
  }
  if (node.node_type === "tabs") {
    if (!declaredGroups.has(node.id) || !Array.isArray(rawNode.tabs)) {
      return diagnostic(`/root/${node.id}`, "layout_move_raw_invalid", "The retained tabs node is invalid.");
    }
    const runtime = groups.get(node.id);
    const nextPanels = runtime?.views ?? [];
    for (const panelId of nextPanels) {
      if (!rawPanels.has(panelId)) {
        return diagnostic(`/root/${node.id}`, "layout_move_snapshot_invalid", "The workspace contains a panel that is not declared in this layout.");
      }
    }
    rawNode.tabs = nextPanels.map((panelId) => rawPanels.get(panelId));
    return undefined;
  }

  if (rawNode.type !== node.direction || !Array.isArray(rawNode.children) || rawNode.children.length !== node.children.length) {
    return diagnostic(`/root/${node.id}`, "layout_move_raw_invalid", "The retained split no longer matches its parsed children.");
  }
  for (const [index, child] of node.children.entries()) {
    const error = rewritePanelLists(child.node, rawNode.children[index], groups, rawPanels, declaredGroups);
    if (error) return error;
  }
  return undefined;
}

/** Captures panel moves and tab order while retaining every existing layout member. */
export function captureLayoutPanelMoves(
  document: LayoutDocument,
  expected: SerializedDockview,
  snapshot: SerializedDockview,
  areaId = "root",
): LayoutMovementCapture {
  if (document.read_only) {
    return { ok: false, diagnostic: diagnostic("/", "layout_read_only", "A newer layout format cannot be rewritten.") };
  }

  const groups = new Map<string, RuntimeGroup>();
  const runtime = readRuntimeNode(snapshot.grid.root, groups);
  if ("code" in runtime) return { ok: false, diagnostic: runtime };
  if (areaId !== "root" && runtime.type === "branch") {
    return {
      ok: false,
      diagnostic: diagnostic(`/docks/${areaId}`, "layout_dock_split_unsupported", "A dock contains one tab group and cannot be split."),
    };
  }
  const runtimePanelIds = [...groups.values()].flatMap((group) => group.views);
  if (runtimePanelIds.length !== new Set(runtimePanelIds).size) {
    return {
      ok: false,
      diagnostic: diagnostic("/root", "layout_move_snapshot_invalid", "A panel ID appears more than once in the current workspace."),
    };
  }

  let copied: unknown;
  try {
    copied = JSON.parse(JSON.stringify(document.raw)) as unknown;
  } catch {
    return { ok: false, diagnostic: diagnostic("/", "layout_move_raw_invalid", "The retained layout data cannot be copied safely.") };
  }
  const parsedRoot = areaId === "root" ? document.spec.root : document.spec.docks.find((dock) => dock.id === areaId)?.root;
  const rawRoot = findAreaRoot(copied, areaId);
  const root = record(rawRoot);
  const areaPath = areaId === "root" ? "/root" : `/docks/${areaId}`;
  if (!parsedRoot || !root) return { ok: false, diagnostic: diagnostic(areaPath, "layout_move_raw_invalid", "The retained layout area is missing.") };

  const index: ExistingLayout = { tabs: new Map(), panels: new Map(), panelPositions: new Map(), splits: [], nodeIds: new Set() };
  const existing = indexExistingNode(parsedRoot, root, index, 0, []);
  if (existing.diagnostic) return { ok: false, diagnostic: existing.diagnostic };
  if (index.panels.size !== runtimePanelIds.length || runtimePanelIds.some((panelId) => !index.panels.has(panelId))) {
    return { ok: false, diagnostic: diagnostic("/root", "layout_move_snapshot_invalid", "The current workspace no longer contains each declared panel exactly once.") };
  }

  const availableGroups = new Set([...groups.values()].filter((group) => group.views.length > 0).map((group) => group.id));
  const shapeChanged = !sameVisibleShape(expected, snapshot, availableGroups);
  // Omitted IDs include the tree path. Persist them if the panel changes tabs or
  // order, and persist every one when a tree edit may change its path.
  for (const group of groups.values()) {
    for (const [panelIndex, panelId] of group.views.entries()) {
      const original = index.panelPositions.get(panelId);
      if (!shapeChanged && original?.groupId === group.id && original.index === panelIndex) continue;
      const rawPanel = record(index.panels.get(panelId));
      if (rawPanel && rawPanel.id === undefined) rawPanel.id = panelId;
    }
  }

  if (shapeChanged) {
    const rebuilt = rebuildRuntimeTree(runtime, index, index.panels, groups, snapshot.grid.orientation);
    if (!rebuilt.ok) return { ok: false, diagnostic: rebuilt.diagnostic };
    if (!setAreaRoot(copied, areaId, rebuilt.value)) {
      return { ok: false, diagnostic: diagnostic(areaPath, "layout_move_raw_invalid", "The retained layout area is invalid.") };
    }
  } else {
    const declaredGroups = new Set(index.tabs.keys());
    const rewriteError = rewritePanelLists(parsedRoot, root, groups, index.panels, declaredGroups);
    if (rewriteError) return { ok: false, diagnostic: rewriteError };
  }

  let previous: string;
  let next: string;
  try {
    previous = JSON.stringify(document.raw);
    next = JSON.stringify(copied);
  } catch {
    return { ok: false, diagnostic: diagnostic("/", "layout_move_raw_invalid", "The retained layout data cannot be compared safely.") };
  }
  return { ok: true, changed: previous !== next, raw: previous === next ? document.raw : copied };
}

function findAreaRoot(value: unknown, areaId: string): unknown {
  const root = record(value);
  if (!root) return undefined;
  if (areaId === "root") return root.root;
  const docks = record(root.docks);
  return docks ? docks[areaId] : undefined;
}

function setAreaRoot(value: unknown, areaId: string, nextRoot: JsonRecord): boolean {
  const root = record(value);
  if (!root) return false;
  if (areaId === "root") {
    root.root = nextRoot;
    return true;
  }
  const docks = record(root.docks);
  if (!docks || !record(docks[areaId])) return false;
  docks[areaId] = nextRoot;
  return true;
}

function collectMoveGroups(node: LayoutNode, areaId: string, groups: Array<{ areaId: string; id: string; panelIds: string[] }>) {
  if (node.node_type === "split") node.children.forEach((child) => collectMoveGroups(child.node, areaId, groups));
  else if (node.node_type === "tabs") {
    groups.push({
      areaId,
      id: node.id,
      panelIds: node.panels.flatMap((panel) => panel.kind !== "placeholder" ? [panel.id] : []),
    });
  }
}

/** Lists existing tab groups in the main area and docks for the accessible Move to menu. */
export function layoutMoveTargets(document: LayoutDocument, panelId: string): LayoutMoveTarget[] {
  const groups: Array<{ areaId: string; id: string; panelIds: string[] }> = [];
  collectMoveGroups(document.spec.root, "root", groups);
  for (const dock of document.spec.docks) collectMoveGroups(dock.root, dock.id, groups);
  if (!groups.some((group) => group.panelIds.includes(panelId))) return [];
  const ordinals = new Map<string, number>();
  return groups.map((group) => {
    const ordinal = (ordinals.get(group.areaId) ?? 0) + 1;
    ordinals.set(group.areaId, ordinal);
    return {
      areaId: group.areaId,
      groupId: group.id,
      panelIds: group.panelIds,
      label: group.areaId === "root" ? `Group ${ordinal}` : `${group.areaId} · Group ${ordinal}`,
    };
  }).filter((group) => group.panelIds.length > 0 && !group.panelIds.includes(panelId))
    .map(({ areaId, groupId, label }) => ({ areaId, groupId, label }));
}

/** Moves a panel between areas by changing only the two declared tabs lists. */
export function capturePanelMoveAcrossAreas(
  document: LayoutDocument,
  panelId: string,
  sourceAreaId: string,
  targetAreaId: string,
  targetGroupId: string,
): LayoutMovementCapture {
  if (document.read_only) {
    return { ok: false, diagnostic: diagnostic("/", "layout_read_only", "A newer layout format cannot be rewritten.") };
  }
  if (sourceAreaId === targetAreaId) {
    return { ok: false, diagnostic: diagnostic("/", "layout_move_same_area", "Cross-area movement requires two different areas.") };
  }
  let copied: unknown;
  try {
    copied = JSON.parse(JSON.stringify(document.raw)) as unknown;
  } catch {
    return { ok: false, diagnostic: diagnostic("/", "layout_move_raw_invalid", "The retained layout data cannot be copied safely.") };
  }
  const source = findAreaRoot(copied, sourceAreaId);
  const target = findAreaRoot(copied, targetAreaId);
  const parsedSource = layoutAreaNode(document, sourceAreaId);
  const parsedTarget = layoutAreaNode(document, targetAreaId);
  if (!parsedSource || !parsedTarget) {
    return { ok: false, diagnostic: diagnostic("/docks", "layout_move_raw_invalid", "The source or target layout area is no longer present.") };
  }
  const sourceIndex: ExistingLayout = { tabs: new Map(), panels: new Map(), panelPositions: new Map(), splits: [], nodeIds: new Set() };
  const sourceResult = indexExistingNode(parsedSource, source, sourceIndex, 0, []);
  if (sourceResult.diagnostic) return { ok: false, diagnostic: sourceResult.diagnostic };
  const existingPanel = sourceIndex.panels.get(panelId);
  const sourceGroupId = sourceIndex.panelPositions.get(panelId)?.groupId;
  const sourceTabs = sourceGroupId ? findRawTabsById(parsedSource, source, sourceGroupId) : undefined;
  const targetTabs = findRawTabsById(parsedTarget, target, targetGroupId);
  if (!sourceTabs || !Array.isArray(sourceTabs.tabs) || !targetTabs || !Array.isArray(targetTabs.tabs)) {
    return { ok: false, diagnostic: diagnostic("/docks", "layout_move_raw_invalid", "The source panel or target tab group is no longer present.") };
  }
  const panelIndex = sourceTabs.tabs.indexOf(existingPanel);
  if (panelIndex < 0 || sourceTabs === targetTabs) {
    return { ok: false, diagnostic: diagnostic("/docks", "layout_move_raw_invalid", "The panel is not unique in the declared areas.") };
  }
  const [movingPanel] = sourceTabs.tabs.splice(panelIndex, 1);
  const movingPanelRecord = record(movingPanel);
  if (movingPanelRecord && movingPanelRecord.id === undefined) movingPanelRecord.id = panelId;
  targetTabs.tabs.push(movingPanel);
  return { ok: true, changed: true, raw: copied };
}

function layoutAreaNode(document: LayoutDocument, areaId: string): LayoutNode | undefined {
  if (areaId === "root") return document.spec.root;
  return document.spec.docks.find((dock) => dock.id === areaId)?.root;
}

function findRawTabsById(parsed: LayoutNode, rawValue: unknown, id: string): JsonRecord | undefined {
  if (parsed.node_type === "placeholder") return undefined;
  const raw = record(rawValue);
  if (!raw) return undefined;
  if (parsed.node_type === "tabs") {
    return parsed.id === id && Array.isArray(raw.tabs) ? raw : undefined;
  }
  if (raw.type !== parsed.direction || !Array.isArray(raw.children)) return undefined;
  for (const [index, child] of parsed.children.entries()) {
    const found = findRawTabsById(child.node, raw.children[index], id);
    if (found) return found;
  }
  return undefined;
}
