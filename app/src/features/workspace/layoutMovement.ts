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
  if (!raw || raw.id !== nodeId || index.nodeIds.has(nodeId)) {
    return { groupIds: new Set(), panelIds: new Set(), diagnostic: diagnostic("/root", "layout_move_raw_invalid", "The retained layout data no longer matches its parsed tree.") };
  }
  index.nodeIds.add(nodeId);
  if (parsed.node_type === "tabs") {
    if (raw.type !== "tabs" || !Array.isArray(raw.panels) || raw.panels.length !== parsed.panels.length) {
      return { groupIds: new Set(), panelIds: new Set(), diagnostic: diagnostic(`/root/${parsed.id}`, "layout_move_raw_invalid", "The retained tabs node is invalid.") };
    }
    const panelIds = new Set<string>();
    for (const [panelIndex, parsedPanel] of parsed.panels.entries()) {
      if (parsedPanel.kind === "placeholder") {
        return { groupIds: new Set(), panelIds, diagnostic: diagnostic(`/root/${parsed.id}`, "layout_move_placeholder", "Move panels only after unavailable layout entries have been resolved.") };
      }
      const rawPanel = record(raw.panels[panelIndex]);
      if (!rawPanel || (rawPanel.id !== undefined && rawPanel.id !== parsedPanel.id) || index.panels.has(parsedPanel.id)) {
        return { groupIds: new Set(), panelIds, diagnostic: diagnostic(`/root/${parsed.id}`, "layout_move_raw_invalid", "The retained panel list no longer matches the parsed layout.") };
      }
      panelIds.add(parsedPanel.id);
      index.panels.set(parsedPanel.id, raw.panels[panelIndex]);
      index.panelPositions.set(parsedPanel.id, { groupId: parsed.id, index: panelIndex });
    }
    index.tabs.set(parsed.id, { id: parsed.id, raw, panelIds, groupIds: new Set([parsed.id]) });
    return { groupIds: new Set([parsed.id]), panelIds };
  }

  if (raw.type !== "split" || !Array.isArray(raw.children) || raw.children.length !== parsed.children.length) {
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

let generatedIdSequence = 0;

function generatedNodeId(prefix: string, used: Set<string>): string {
  let value: string;
  do {
    const token = globalThis.crypto?.randomUUID?.() ?? `${Date.now().toString(36)}-${generatedIdSequence++}`;
    value = `${prefix}-${token}`;
  } while (used.has(value));
  used.add(value);
  return value;
}

function clearPanelsDeep(value: unknown): void {
  const node = record(value);
  if (!node) return;
  if (node.type === "tabs") node.panels = [];
  else if (node.type === "split" && Array.isArray(node.children)) node.children.forEach(clearPanelsDeep);
}

function appendOrphans(root: JsonRecord, orphanNodes: JsonRecord[], orientation: "row" | "column", usedIds: Set<string>): JsonRecord {
  if (orphanNodes.length === 0) return root;
  if (root.type === "split" && Array.isArray(root.children)) {
    root.children.push(...orphanNodes);
    return root;
  }
  const id = generatedNodeId("layout-split", usedIds);
  return {
    id,
    type: "split",
    direction: orientation,
    children: [{ ...root, weight: 1 }, ...orphanNodes],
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
        existing.raw.panels = node.views.map((panelId) => rawPanels.get(panelId));
        usedTabs.add(node.id);
        return { ok: true, value: existing.raw };
      }
      if (usedNodeIds.has(node.id)) {
        return { ok: false, diagnostic: diagnostic("/root", "layout_move_group_id_collision", "A new workspace group reused an existing layout node ID.") };
      }
      usedNodeIds.add(node.id);
      usedTabs.add(node.id);
      return { ok: true, value: { id: node.id, type: "tabs", panels: node.views.map((panelId) => rawPanels.get(panelId)) } };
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

    const split = match?.raw ?? { id: generatedNodeId("layout-split", usedNodeIds), type: "split" };
    if (match) {
      usedSplits.add(match.id);
      split.direction = direction;
    }
    split.type = "split";
    const weights = normalizeWeights(node.children.map((child) => child.size));
    const children: JsonRecord[] = [];
    for (const [childIndex, child] of node.children.entries()) {
      const built = build(child, depth + 1);
      if (!built.ok) return built;
      built.value.weight = weights[childIndex];
      children.push(built.value);
    }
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
    tab.raw.panels = [];
    orphanNodes.push(tab.raw);
  }

  return {
    ok: true,
    value: appendOrphans(builtRoot.value, orphanNodes, runtimeDirection(0, orientation), usedNodeIds),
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
  if (!rawNode || rawNode.id !== node.id) {
    return diagnostic("/root", "layout_move_raw_invalid", `The retained node ID '${String(rawNode?.id)}' does not match the parsed node ID '${node.id}'.`);
  }
  if (node.node_type === "tabs") {
    if (!declaredGroups.has(node.id) || !Array.isArray(rawNode.panels)) {
      return diagnostic(`/root/${node.id}`, "layout_move_raw_invalid", "The retained tabs node is invalid.");
    }
    const runtime = groups.get(node.id);
    const nextPanels = runtime?.views ?? [];
    for (const panelId of nextPanels) {
      if (!rawPanels.has(panelId)) {
        return diagnostic(`/root/${node.id}`, "layout_move_snapshot_invalid", "The workspace contains a panel that is not declared in this layout.");
      }
    }
    rawNode.panels = nextPanels.map((panelId) => rawPanels.get(panelId));
    return undefined;
  }

  if (!Array.isArray(rawNode.children) || rawNode.children.length !== node.children.length) {
    return diagnostic(`/root/${node.id}`, "layout_move_raw_invalid", "The retained split no longer matches its parsed children.");
  }
  for (const [index, child] of node.children.entries()) {
    const rawChild = record(rawNode.children[index]);
    if (!rawChild) {
      return diagnostic(`/root/${node.id}/children/${index}`, "layout_move_raw_invalid", "The retained split child is invalid.");
    }
    const error = rewritePanelLists(child.node, rawChild, groups, rawPanels, declaredGroups);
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
  const areaPath = areaId === "root" ? "/root" : `/docks/${areaId}/root`;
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
  if (!Array.isArray(root.docks)) return undefined;
  return root.docks.find((item) => record(item)?.id === areaId)
    ? record(root.docks.find((item) => record(item)?.id === areaId))?.root
    : undefined;
}

function setAreaRoot(value: unknown, areaId: string, nextRoot: JsonRecord): boolean {
  const root = record(value);
  if (!root) return false;
  if (areaId === "root") {
    root.root = nextRoot;
    return true;
  }
  if (!Array.isArray(root.docks)) return false;
  const dock = record(root.docks.find((item) => record(item)?.id === areaId));
  if (!dock) return false;
  dock.root = nextRoot;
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
  const sourceTabs = existingPanel ? findRawTabsContainingPanel(source, existingPanel) : undefined;
  const targetTabs = findRawNode(target, targetGroupId, "tabs");
  if (!sourceTabs || !Array.isArray(sourceTabs.panels) || !targetTabs || !Array.isArray(targetTabs.panels)) {
    return { ok: false, diagnostic: diagnostic("/docks", "layout_move_raw_invalid", "The source panel or target tab group is no longer present.") };
  }
  const panelIndex = sourceTabs.panels.indexOf(existingPanel);
  if (panelIndex < 0 || sourceTabs === targetTabs) {
    return { ok: false, diagnostic: diagnostic("/docks", "layout_move_raw_invalid", "The panel is not unique in the declared areas.") };
  }
  const [movingPanel] = sourceTabs.panels.splice(panelIndex, 1);
  const movingPanelRecord = record(movingPanel);
  if (movingPanelRecord && movingPanelRecord.id === undefined) movingPanelRecord.id = panelId;
  targetTabs.panels.push(movingPanel);
  return { ok: true, changed: true, raw: copied };
}

function layoutAreaNode(document: LayoutDocument, areaId: string): LayoutNode | undefined {
  if (areaId === "root") return document.spec.root;
  return document.spec.docks.find((dock) => dock.id === areaId)?.root;
}

function findRawNode(value: unknown, id: string, type: string): JsonRecord | undefined {
  const node = record(value);
  if (!node) return undefined;
  if (node.id === id && node.type === type) return node;
  if (node.type === "split" && Array.isArray(node.children)) {
    for (const child of node.children) {
      const found = findRawNode(child, id, type);
      if (found) return found;
    }
  }
  return undefined;
}

function findRawTabsContainingPanel(value: unknown, panel: unknown): JsonRecord | undefined {
  const node = record(value);
  if (!node) return undefined;
  if (node.type === "tabs" && Array.isArray(node.panels) && node.panels.includes(panel)) return node;
  if (node.type === "split" && Array.isArray(node.children)) {
    for (const child of node.children) {
      const found = findRawTabsContainingPanel(child, panel);
      if (found) return found;
    }
  }
  return undefined;
}
