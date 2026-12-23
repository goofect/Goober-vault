// Pure helpers for the layout maker (W1b, docs/free-form-css.md section 4). They only build
// requests for the core's `LayoutEdit`; structure, panel-ID writing and reader validation stay in
// Rust. Nothing here names a panel, saved view or layout (INV-OPEN-01): the panel kinds are the
// closed list of D31.

import type { LayoutDocument, LayoutEdit, LayoutNode } from "../../host";
import { layoutOutline, type LayoutOutlineNode } from "./layoutTree";

export const PANEL_KINDS = [
  "editor", "file_tree", "record", "list", "table", "board", "tree", "diagnostics", "canvas", "search", "tags", "outline", "links", "buttons", "heading", "text", "picture", "line", "ornament",
] as const;
export type PanelKind = (typeof PANEL_KINDS)[number];

export const VIEW_SOURCES = ["view", "folder", "tag", "schema", "expression", "focus"] as const;
export type ViewSourceMode = (typeof VIEW_SOURCES)[number];

/** Where a panel kind may take its items. A board needs a saved view's grouping field. */
export function viewSources(kind: unknown): readonly ViewSourceMode[] {
  return kind === "board" ? ["view"] : VIEW_SOURCES;
}

const VIEW_KINDS: ReadonlySet<string> = new Set(["list", "table", "board", "tree"]);
const FOLLOW_FOCUS_KINDS: ReadonlySet<string> = new Set(["editor", "record", "list", "table", "board", "tree"]);

/** The form fields a panel kind declares (D124), so the add form shows only what applies. */
export interface PanelDescriptor {
  followFocus: boolean;
  target: boolean;
  source: boolean;
  tree: boolean;
  view: boolean;
}

export function panelDescriptor(kind: string): PanelDescriptor {
  return {
    followFocus: FOLLOW_FOCUS_KINDS.has(kind),
    target: kind === "editor" || kind === "record",
    source: VIEW_KINDS.has(kind),
    tree: kind === "tree",
    view: kind === "canvas",
  };
}

export interface NewPanelFields {
  name: string;
  followFocus: boolean;
  targetNote: string;
  targetScope: string;
  sourceMode: ViewSourceMode | "";
  sourceValue: string;
  predicate: string;
  view: string;
}

export const EMPTY_PANEL_FIELDS: NewPanelFields = {
  name: "",
  followFocus: false,
  targetNote: "",
  targetScope: "",
  sourceMode: "",
  sourceValue: "",
  predicate: "",
  view: "",
};

export type NewPanelResult = { ok: true; panel: Record<string, unknown> } | { ok: false; reason: string };

/** Builds a panel descriptor from the form, refusing what the reader would reject, in plain words. */
export function newPanel(kind: string, fields: NewPanelFields): NewPanelResult {
  if (!PANEL_KINDS.some((candidate) => candidate === kind)) {
    return { ok: false, reason: "Choose a panel kind." };
  }
  const descriptor = panelDescriptor(kind);
  const panel: Record<string, unknown> = { kind };
  const name = fields.name.trim();
  if (name) panel.name = name;
  if (descriptor.followFocus && fields.followFocus) panel.follow_focus = true;
  if (descriptor.target && fields.targetNote.trim()) {
    const target: Record<string, string> = { note: fields.targetNote.trim() };
    if (fields.targetScope.trim()) target.scope = fields.targetScope.trim();
    panel.target = target;
  }
  if (descriptor.source) {
    if (fields.sourceMode && !viewSources(kind).includes(fields.sourceMode)) {
      return { ok: false, reason: "A board panel needs a saved view, which says what to group by." };
    }
    const focusFollowsTree = kind === "tree" && fields.followFocus && fields.sourceMode === "";
    if (fields.sourceMode === "focus") panel.source = { focus: true };
    else if (fields.sourceMode) {
      if (!fields.sourceValue.trim()) return { ok: false, reason: `Enter the ${fields.sourceMode} this panel shows.` };
      panel.source = { [fields.sourceMode]: fields.sourceValue.trim() };
    } else if (!focusFollowsTree) {
      return { ok: false, reason: "Choose where this panel gets its items." };
    }
  }
  if (descriptor.tree) {
    const predicate = fields.predicate.trim();
    const fromView = fields.sourceMode === "view";
    if (predicate) panel.predicate = predicate;
    else if (!fromView) return { ok: false, reason: "A tree panel needs a relation, unless its saved view has one." };
  }
  if (descriptor.view) {
    if (!fields.view.trim()) return { ok: false, reason: "Choose the saved view this canvas shows." };
    panel.view = fields.view.trim();
  }
  return { ok: true, panel };
}

function object(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

export function valueAtPath(value: unknown, path: readonly (string | number)[]): unknown {
  let current = value;
  for (const segment of path) {
    if (Array.isArray(current) && typeof segment === "number") current = current[segment];
    else current = object(current)?.[segment as string];
  }
  return current;
}

function titleCase(kind: string): string {
  const spaced = kind.replace(/_/g, " ");
  return spaced.charAt(0).toUpperCase() + spaced.slice(1);
}

/** The outline of a layout with each panel's kind and name (its name, else its kind's own label). */
export function makerOutline(raw: unknown): LayoutOutlineNode[] {
  const relabel = (node: LayoutOutlineNode): LayoutOutlineNode => {
    const children = node.children.map(relabel);
    if (node.kind !== "panel") return { ...node, children };
    const panel = object(valueAtPath(raw, node.targetPath));
    const kind = typeof panel?.kind === "string" ? panel.kind : "unknown";
    const name = typeof panel?.name === "string" && panel.name.trim() ? panel.name.trim() : titleCase(kind);
    return { ...node, label: `${name} (${kind})`, children };
  };
  return layoutOutline(raw).map(relabel);
}

export function findOutlineNode(nodes: readonly LayoutOutlineNode[], key: string): LayoutOutlineNode | null {
  for (const node of nodes) {
    if (node.key === key) return node;
    const found = findOutlineNode(node.children, key);
    if (found) return found;
  }
  return null;
}

export function hasOutlineKey(nodes: readonly LayoutOutlineNode[], key: string): boolean {
  return findOutlineNode(nodes, key) !== null;
}

/** The nearest key that still exists, walking up from a key an edit may have removed. */
export function nearestKey(nodes: readonly LayoutOutlineNode[], key: string): string {
  let candidate = key;
  while (candidate && !hasOutlineKey(nodes, candidate)) {
    const cut = candidate.lastIndexOf("/");
    if (cut < 0) return nodes[0]?.key ?? "";
    candidate = candidate.slice(0, cut);
  }
  return candidate || nodes[0]?.key || "";
}

type ArrayPlace = { array: Array<string | number>; name: "children" | "tabs"; index: number };

function placeOf(node: LayoutOutlineNode): ArrayPlace | null {
  const path = node.targetPath;
  const index = path.at(-1);
  const name = path.at(-2);
  if (typeof index !== "number" || (name !== "children" && name !== "tabs")) return null;
  return { array: path.slice(0, -1), name, index };
}

function isAncestorOrSelf(ancestor: LayoutOutlineNode, node: LayoutOutlineNode): boolean {
  return node.key === ancestor.key || ancestor.children.some((child) => isAncestorOrSelf(child, node));
}

function flatten(nodes: readonly LayoutOutlineNode[]): LayoutOutlineNode[] {
  return nodes.flatMap((node) => [node, ...flatten(node.children)]);
}

function lengthOf(raw: unknown, path: readonly (string | number)[]): number {
  const value = valueAtPath(raw, path);
  return Array.isArray(value) ? value.length : 0;
}

function moveBefore(source: ArrayPlace, destination: ArrayPlace): { array: Array<string | number>; index: number } {
  const sameArray = source.array.length === destination.array.length
    && source.array.every((segment, position) => segment === destination.array[position]);
  return {
    array: destination.array,
    index: sameArray && source.index < destination.index ? destination.index - 1 : destination.index,
  };
}

/**
 * The core move for dropping `dragKey` on `targetKey`. A panel dropped on a tab group joins it at
 * the end, dropped on a panel it goes before that panel; a tab group or split dropped on a split
 * goes to its end, dropped on a sibling it goes before it. Anything else is not a move.
 */
export function dropEdit(raw: unknown, outline: readonly LayoutOutlineNode[], dragKey: string, targetKey: string): LayoutEdit | null {
  const dragged = findOutlineNode(outline, dragKey);
  const target = findOutlineNode(outline, targetKey);
  if (!dragged || !target || dragged.key === target.key || isAncestorOrSelf(dragged, target)) return null;
  const source = placeOf(dragged);
  if (!source) return null;
  if (dragged.kind === "panel") {
    if (target.kind === "tabs") {
      return { op: "move_node", node: dragged.targetPath, destination: [...target.targetPath, "tabs"], index: lengthOf(raw, [...target.targetPath, "tabs"]) };
    }
    const place = target.kind === "panel" ? placeOf(target) : null;
    if (!place) return null;
    const move = moveBefore(source, place);
    return { op: "move_node", node: dragged.targetPath, destination: move.array, index: move.index };
  }
  if (dragged.kind !== "tabs" && dragged.kind !== "split") return null;
  if (source.name !== "children") return null;
  if (target.kind === "split") {
    return { op: "move_node", node: dragged.targetPath, destination: [...target.targetPath, "children"], index: lengthOf(raw, [...target.targetPath, "children"]) };
  }
  const place = target.kind === "tabs" || target.kind === "unknown" ? placeOf(target) : null;
  if (!place || place.name !== "children") return null;
  const move = moveBefore(source, place);
  return { op: "move_node", node: dragged.targetPath, destination: move.array, index: move.index };
}

export interface MoveTarget {
  key: string;
  label: string;
  edit: LayoutEdit;
}

/** Where the selection can go with "Move to": tab groups for a panel, splits for a group or split. */
export function moveTargets(raw: unknown, outline: readonly LayoutOutlineNode[], selectedKey: string): MoveTarget[] {
  const selected = findOutlineNode(outline, selectedKey);
  if (!selected) return [];
  const source = placeOf(selected);
  if (!source) return [];
  const all = flatten(outline);
  const describe = (node: LayoutOutlineNode) => {
    const parent = node.parentKey ? findOutlineNode(outline, node.parentKey) : null;
    return parent && parent.kind === "dock" ? parent.label : node.label;
  };
  const targets: MoveTarget[] = [];
  if (selected.kind === "panel") {
    for (const node of all) {
      if (node.kind !== "tabs" || node.key === selected.parentKey) continue;
      const destination = [...node.targetPath, "tabs"];
      targets.push({
        key: node.key,
        label: `${describe(node)} at ${node.key.replace(/\/tabs$/, "")}`,
        edit: { op: "move_node", node: selected.targetPath, destination, index: lengthOf(raw, destination) },
      });
    }
  } else if ((selected.kind === "tabs" || selected.kind === "split") && source.name === "children") {
    for (const node of all) {
      if (node.kind !== "split" || node.key === selected.parentKey || isAncestorOrSelf(selected, node)) continue;
      const destination = [...node.targetPath, "children"];
      targets.push({
        key: node.key,
        label: `${node.label} at ${node.key}`,
        edit: { op: "move_node", node: selected.targetPath, destination, index: lengthOf(raw, destination) },
      });
    }
  }
  return targets;
}

function hasVisiblePanel(node: LayoutNode): boolean {
  if (node.node_type === "tabs") return node.panels.length > 0;
  if (node.node_type === "split") return node.children.some((child) => hasVisiblePanel(child.node));
  return true;
}

export type DeviceSplitWeights = Record<string, Record<string, number>>;

/**
 * "Save current sizes to the layout": one `resize_split` per split that has device-local sizes.
 * The core normalizes each list to sum 1 and rounds to three decimals; a split whose sizes already
 * match the file changes nothing. A child that is not drawn (no panels) takes the mean of the others.
 */
export function saveSizeEdits(document: LayoutDocument, overrides: Readonly<DeviceSplitWeights>): LayoutEdit[] {
  const edits: LayoutEdit[] = [];
  const walk = (node: LayoutNode, path: Array<string | number>) => {
    if (node.node_type !== "split") return;
    const own = overrides[node.id];
    if (own) {
      const known = node.children.map((child) => hasVisiblePanel(child.node) ? own[child.node.id ?? ""] : undefined);
      const present = known.filter((weight): weight is number => typeof weight === "number" && Number.isFinite(weight) && weight > 0);
      if (present.length > 0) {
        const mean = present.reduce((sum, weight) => sum + weight, 0) / present.length;
        const weights = known.map((weight) => typeof weight === "number" && weight > 0 ? weight : mean);
        edits.push({ op: "resize_split", node: path, weights });
      }
    }
    node.children.forEach((child, index) => walk(child.node, [...path, "children", index]));
  };
  walk(document.spec.root, ["root"]);
  return edits;
}
