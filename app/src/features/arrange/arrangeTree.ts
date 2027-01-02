// The tree that Arrange draws on: lines divide the window, spaces hold panels. Sizes are pixels of
// the window being arranged. The core writes the file; this only works out where things go and says
// it as one `arrange` edit (REQ-WRK-26). Nothing here names a panel, view or layout (INV-OPEN-01).

import type { LayoutArrangedDock, LayoutArrangedPanel, LayoutArrangement, LayoutEdit, LayoutFloatingPlace, LayoutLine, LayoutPathSegment } from "../../host";
import { fit, type Fitted, type Keep, type Part } from "../workspace/fitSizes";
import { resolveSplitWeights } from "../workspace/splitWeights";

export type Direction = "row" | "column";
export type DockSide = "left" | "right" | "bottom";
export type Path = LayoutPathSegment[];

/** A panel in a space. One without `from` is not in the file yet. */
export interface Item {
  uid: number;
  from?: Path;
  panel: Record<string, unknown>;
}

export interface Space {
  id: number;
  items: readonly Item[];
  from?: Path;
  /** A node this version does not understand. It moves as it is. */
  unknown?: boolean;
  /** Still a dock, as long as it stays at that edge of the window. */
  dock?: DockSide;
  /** The width or height it keeps when the window changes, in pixels of this window (REQ-WRK-29). */
  keep?: Keep;
}

export interface Split {
  id: number;
  dir: Direction;
  a: Tree;
  b: Tree;
  sa: number;
  sb: number;
  from?: Path;
  /** How the line is drawn, where that is not the app's own way (REQ-WRK-31). */
  line?: LayoutLine;
}

export type Tree = Space | Split;

export interface PlacedSpace { space: Space; x: number; y: number; w: number; h: number }
export interface PlacedLine { split: Split; x: number; y: number; length: number; start: number; a: number; b: number }
export interface Placed { spaces: PlacedSpace[]; lines: PlacedLine[] }

/** The least a space may be drawn. */
export const LEAST = 40;
/** The workbench gives a space that stretches no less than this, so a smaller one keeps its size. */
export const LEAST_STRETCHING = 100;

let serial = 1;
export const isSplit = (tree: Tree): tree is Split => "dir" in tree;
export const space = (items: readonly Item[] = [], more: Partial<Space> = {}): Space => ({ id: serial++, items, ...more });
export const split = (dir: Direction, a: Tree, b: Tree, sa: number, sb: number, from?: Path): Split =>
  ({ id: serial++, dir, a, b, sa, sb, ...(from ? { from } : {}) });
export const newItem = (panel: Record<string, unknown>): Item => ({ uid: serial++, panel });

const clamp = (value: number, low: number, high: number) => Math.max(low, Math.min(high, value));

export const spacesOf = (tree: Tree): Space[] => isSplit(tree) ? [...spacesOf(tree.a), ...spacesOf(tree.b)] : [tree];

export function find(tree: Tree, id: number): Tree | null {
  if (tree.id === id) return tree;
  return isSplit(tree) ? find(tree.a, id) ?? find(tree.b, id) : null;
}

export function findSplit(tree: Tree, id: number): Split | null {
  const found = find(tree, id);
  return found && isSplit(found) ? found : null;
}

export function findSpace(tree: Tree, id: number): Space | null {
  const found = find(tree, id);
  return found && !isSplit(found) ? found : null;
}

function replace(tree: Tree, id: number, by: (node: Tree) => Tree): Tree {
  if (tree.id === id) return by(tree);
  if (!isSplit(tree)) return tree;
  const a = replace(tree.a, id, by);
  const b = replace(tree.b, id, by);
  return a === tree.a && b === tree.b ? tree : { ...tree, a, b };
}

export const changeSpace = (tree: Tree, id: number, by: (space: Space) => Tree): Tree =>
  replace(tree, id, (node) => isSplit(node) ? node : by(node));

export function place(tree: Tree, w: number, h: number, x = 0, y = 0, out: Placed = { spaces: [], lines: [] }): Placed {
  if (!isSplit(tree)) {
    out.spaces.push({ space: tree, x, y, w, h });
    return out;
  }
  const row = tree.dir === "row";
  const [a, b] = share(tree, row ? w : h);
  out.lines.push({ split: tree, x: row ? x + a : x, y: row ? y : y + a, length: row ? h : w, start: row ? x : y, a, b });
  place(tree.a, row ? a : w, row ? h : a, x, y, out);
  return place(tree.b, row ? b : w, row ? h : b, row ? x + a : x, row ? y : y + a, out);
}

function share(node: Split, total: number): [number, number] {
  const sum = node.sa + node.sb;
  if (sum === total) return [node.sa, node.sb];
  const a = Math.round(sum > 0 ? total * node.sa / sum : total / 2);
  return [a, total - a];
}

const partOf = (tree: Tree): Part => isSplit(tree)
  ? { dir: tree.dir, children: [partOf(tree.a), partOf(tree.b)], shares: [tree.sa, tree.sb] }
  : { keep: tree.keep };

/** Whole pixels that add up. Shares read from a file can add up and still not be whole. */
const fills = (tree: Tree, w: number, h: number): boolean => !isSplit(tree) || (!Number.isInteger(tree.sa) ? false : tree.dir === "row"
  ? tree.sa + tree.sb === w && fills(tree.a, tree.sa, h) && fills(tree.b, tree.sb, h)
  : tree.sa + tree.sb === h && fills(tree.a, w, tree.sa) && fills(tree.b, w, tree.sb));

/** Fits the tree to a window, so that an edit starts from the sizes on screen. */
export function settle(tree: Tree, w: number, h: number): Tree {
  if (fills(tree, w, h)) return tree;
  const put = (node: Tree, { children: [a, b] }: Fitted): Tree => {
    if (!isSplit(node)) return node;
    const row = node.dir === "row";
    return { ...node, sa: row ? a.w : a.h, sb: row ? b.w : b.h, a: put(node.a, a), b: put(node.b, b) };
  };
  return put(tree, fit(partOf(tree), w, h));
}

/** After an edit, a space that keeps its size keeps the one it has now. One too small to stretch keeps its size too. */
export function keepAsDrawn(tree: Tree, w: number, h: number): Tree {
  let next = tree;
  for (const part of place(tree, w, h).spaces) {
    if (part.space.unknown) continue;
    const { keep = {} } = part.space;
    const now = {
      ...(keep.width === undefined && (part.w >= LEAST_STRETCHING || part.w === w) ? {} : { width: part.w }),
      ...(keep.height === undefined && (part.h >= LEAST_STRETCHING || part.h === h) ? {} : { height: part.h }),
    };
    if (now.width !== keep.width || now.height !== keep.height) next = changeSpace(next, part.space.id, (space) => ({ ...space, keep: now }));
  }
  return next;
}

/** Draws a line in its own way, or in the app's again. */
export function styleLine(tree: Tree, id: number, change: Partial<LayoutLine>): Tree {
  return replace(tree, id, (node) => {
    if (!isSplit(node)) return node;
    const { line: before, ...rest } = node;
    const line = Object.fromEntries(Object.entries({ ...before, ...change }).filter(([, value]) => value !== undefined)) as LayoutLine;
    return Object.keys(line).length ? { ...rest, line } : rest;
  });
}

/** Has a space keep its width or height as it is now, or stretch again. */
export function toggleKeep(tree: Tree, id: number, axis: keyof Keep, size: number): Tree {
  return changeSpace(tree, id, ({ keep = {}, ...space }) => {
    const { [axis]: was, ...rest } = keep;
    const next: Keep = was === undefined ? { ...rest, [axis]: size } : rest;
    return Object.keys(next).length ? { ...space, keep: next } : space;
  });
}

type Side = "start" | "end";

/** Adds `by` at one side. Only the space that touches that side changes size. */
function grow(tree: Tree, dir: Direction, by: number, side: Side): Tree {
  if (!isSplit(tree)) return tree;
  if (tree.dir !== dir) return { ...tree, a: grow(tree.a, dir, by, side), b: grow(tree.b, dir, by, side) };
  return side === "start"
    ? { ...tree, sa: tree.sa + by, a: grow(tree.a, dir, by, side) }
    : { ...tree, sb: tree.sb + by, b: grow(tree.b, dir, by, side) };
}

/** How much the spaces at one side can give up. */
function spare(tree: Tree, dir: Direction, size: number, side: Side): number {
  if (!isSplit(tree)) return Math.max(0, size - LEAST);
  if (tree.dir !== dir) return Math.min(spare(tree.a, dir, size, side), spare(tree.b, dir, size, side));
  return side === "start" ? spare(tree.a, dir, tree.sa, side) : spare(tree.b, dir, tree.sb, side);
}

/** Moves a line so that its first side measures `to`. */
export function slide(tree: Tree, id: number, to: number): Tree {
  return replace(tree, id, (node) => {
    if (!isSplit(node)) return node;
    const by = clamp(Math.round(to) - node.sa, -spare(node.a, node.dir, node.sa, "end"), spare(node.b, node.dir, node.sb, "start"));
    return by === 0 ? node : {
      ...node,
      sa: node.sa + by,
      sb: node.sb - by,
      a: grow(node.a, node.dir, by, "end"),
      b: grow(node.b, node.dir, -by, "start"),
    };
  });
}

/** Divides a space with one line. The larger part keeps what was there. */
export function cut(tree: Tree, id: number, dir: Direction, at: number, size: number): Tree {
  return replace(tree, id, (node) => {
    const a = Math.round(at);
    return a >= size - a ? split(dir, node, space(), a, size - a) : split(dir, space(), node, a, size - a);
  });
}

/** Divides a space into equal parts. */
export function divide(tree: Tree, id: number, dir: Direction, parts: number, size: number): Tree {
  const equal = (first: Tree, count: number, total: number): Tree => {
    if (count < 2) return first;
    const a = Math.round(total / count);
    return split(dir, first, equal(space(), count - 1, total - a), a, total - a);
  };
  return replace(tree, id, (node) => equal(node, parts, size));
}

/** What is left of a split when one side goes. It keeps the split's own place in the file. */
function survivor(node: Split, side: "a" | "b"): Tree {
  const rest = node[side];
  return isSplit(rest) && rest.dir === node.dir && !rest.from && node.from ? { ...rest, from: node.from } : rest;
}

/** Removes a space. Its neighbour takes the room. */
export function remove(tree: Tree, id: number): Tree {
  if (!isSplit(tree)) return tree;
  if (tree.a.id === id) return grow(survivor(tree, "b"), tree.dir, tree.sa, "start");
  if (tree.b.id === id) return grow(survivor(tree, "a"), tree.dir, tree.sb, "end");
  const a = remove(tree.a, id);
  const b = remove(tree.b, id);
  return a === tree.a && b === tree.b ? tree : { ...tree, a, b };
}

function edgeSpace(tree: Tree, dir: Direction, side: Side): Space {
  if (!isSplit(tree)) return tree;
  return edgeSpace(tree.dir === dir && side === "end" ? tree.b : tree.a, dir, side);
}

export interface Joined { tree: Tree; gone: Space; into: Space }

/** Rubs out a line. What was on both sides ends up in one space, as tabs. Null when both sides are divided. */
export function join(tree: Tree, id: number): Joined | null {
  const node = findSplit(tree, id);
  if (!node) return null;
  const a = isSplit(node.a) ? null : node.a;
  const b = isSplit(node.b) ? null : node.b;
  const empty = (part: Space) => part.items.length === 0 && !part.unknown;
  const firstGoes = a !== null
    && (b === null || (empty(a) && !empty(b)) || (empty(a) === empty(b) && node.sa < node.sb));
  const gone = firstGoes ? a : b;
  if (!gone) return null;
  const into = edgeSpace(firstGoes ? node.b : node.a, node.dir, firstGoes ? "start" : "end");
  if (gone.unknown || (into.unknown && gone.items.length > 0)) return null;
  return {
    gone,
    into,
    tree: changeSpace(remove(tree, gone.id), into.id, (kept) => ({ ...kept, items: [...kept.items, ...gone.items] })),
  };
}

/** Two spaces trade what they hold. No size changes. */
export function trade(tree: Tree, first: number, second: number): Tree {
  const a = findSpace(tree, first);
  const b = findSpace(tree, second);
  if (!a || !b || a === b) return tree;
  // Each keeps its number, so that what shows it goes where it goes. A node this version does not
  // understand moves whole, and cannot be a dock.
  const put = (at: Space, what: Space): Space => {
    if (!a.unknown && !b.unknown) return { ...at, id: what.id, items: what.items };
    const { dock: _dock, ...whole } = what;
    return whole;
  };
  const visit = (node: Tree): Tree => isSplit(node) ? { ...node, a: visit(node.a), b: visit(node.b) }
    : node === a ? put(a, b) : node === b ? put(b, a) : node;
  return visit(tree);
}

export type WindowSide = "left" | "right" | "top" | "bottom";

/** Puts a new space beside another one, or along a whole side of the window when `beside` is null.
 *  It gets `size` where that leaves the rest as much. */
export function putBeside(tree: Tree, part: Space, size: number, beside: number | null, side: WindowSide, w: number, h: number): Tree {
  const base = settle(tree, w, h);
  const dir: Direction = side === "left" || side === "right" ? "row" : "column";
  const target = beside === null ? { space: base, w, h } : place(base, w, h).spaces.find(({ space: each }) => each.id === beside);
  if (!target) return tree;
  const total = dir === "row" ? target.w : target.h;
  if (total < 2 * LEAST) return tree;
  const own = clamp(Math.round(size), LEAST, Math.floor(total / 2));
  return replace(base, target.space.id, (node) => side === "left" || side === "top"
    ? split(dir, part, node, own, total - own)
    : split(dir, node, part, total - own, own));
}

/** Puts a new space at the right of the window, inside the sides of it, which stay at their edges. */
export function addOnRight(tree: Tree, part: Space, size: number, w: number, h: number): Tree {
  const base = settle(tree, w, h);
  if (isSplit(base) && base.dir === "row") {
    if (!isSplit(base.a) && base.a.dock === "left") return { ...base, b: addOnRight(base.b, part, size, base.sb, h) };
    if (!isSplit(base.b) && base.b.dock === "right") return { ...base, a: addOnRight(base.a, part, size, base.sa, h) };
  }
  return putBeside(base, part, size, null, "right", w, h);
}

/** Moves a space beside another one, or along a whole side of the window. Its neighbour takes the
 *  room it leaves, and it keeps its size. A side of the window stays one wherever it is put, so that
 *  the commands that show and hide the sides still find it. */
export function moveTo(tree: Tree, id: number, beside: number | null, side: WindowSide, w: number, h: number): Tree {
  const was = place(tree, w, h).spaces.find((part) => part.space.id === id);
  if (!was || beside === id || !isSplit(tree)) return tree;
  const rest = settle(remove(tree, id), w, h);
  const { dock, ...part } = was.space;
  const row = side === "left" || side === "right";
  const stays = dock !== undefined && beside === null && side !== "top" && !spacesOf(rest).some((each) => each.dock === side);
  // One that was as wide or as high as the window has no size of its own that way.
  const size = row ? (was.w === w ? w / 3 : was.w) : (was.h === h ? h / 3 : was.h);
  const next = putBeside(rest, stays ? { ...part, dock: side } : part, size, beside, side, w, h);
  return next === rest ? tree : next;
}

/** The same spaces the other way round: what was on the left is on the right. */
export function mirrored(tree: Tree): Tree {
  if (!isSplit(tree)) {
    return tree.dock === "left" ? { ...tree, dock: "right" } : tree.dock === "right" ? { ...tree, dock: "left" } : tree;
  }
  const [a, b] = [mirrored(tree.a), mirrored(tree.b)];
  return tree.dir === "row" ? { ...tree, a: b, b: a, sa: tree.sb, sb: tree.sa } : { ...tree, a, b };
}

/** Only the spaces for which `stays` holds. Null when that is none of them, or all. */
export function onlyWith(tree: Tree, stays: (part: Space) => boolean): Tree | null {
  const parts = spacesOf(tree);
  const gone = parts.filter((part) => !stays(part));
  if (!gone.length || gone.length === parts.length) return null;
  return gone.reduce((next, part) => remove(next, part.id), tree);
}

/** Leaves a side of the window where it is an ordinary space if the file already has something there
 *  that the app does not show, since that stays as it was written. */
export function withoutTakenSides(tree: Tree, raw: unknown): Tree {
  const docks = object(object(raw)?.docks);
  const taken = (side: DockSide) => {
    if (docks?.[side] === undefined) return false;
    const dock = object(docks[side]);
    return !dock || !Array.isArray(dock.tabs) || dock.hidden === true;
  };
  return spacesOf(tree).filter((part) => part.dock && taken(part.dock)).reduce<Tree>((next, { id }) =>
    changeSpace(next, id, ({ dock: _dock, ...part }) => part), tree);
}

export interface Box { l: number; r: number; t: number; b: number }

/** Cuts a box out of a space with straight lines. What was there moves to the largest part around it. */
export function carve(tree: Tree, id: number, w: number, h: number, box: Box): { tree: Tree; inner: number; x: number; y: number; w: number; h: number } | null {
  const low = (value: number) => value < LEAST_STRETCHING ? 0 : Math.round(value);
  const high = (value: number, total: number) => value > total - LEAST_STRETCHING ? total : Math.round(value);
  const [l, r, t, b] = [low(box.l), high(box.r, w), low(box.t), high(box.b, h)];
  if (r - l < LEAST || b - t < LEAST || (l === 0 && t === 0 && r === w && b === h)) return null;
  const inner = space();
  const around: Array<{ id: number; area: number }> = [];
  const piece = (width: number, height: number) => {
    const part = space();
    around.push({ id: part.id, area: width * height });
    return part;
  };
  const columnOf = (node: Tree, width: number) => {
    const lower = b < h ? split("column", node, piece(width, h - b), b - t, h - b) : node;
    return t ? split("column", piece(width, t), lower, t, h - t) : lower;
  };
  const rowOf = (node: Tree, height: number) => {
    const right = r < w ? split("row", node, piece(w - r, height), r - l, w - r) : node;
    return l ? split("row", piece(l, height), right, l, w - l) : right;
  };
  // The lines along the longer side run the whole way.
  const all = (b - t) / h >= (r - l) / w ? rowOf(columnOf(inner, r - l), h) : columnOf(rowOf(inner, b - t), w);
  const keep = around.reduce((best, part) => part.area > best.area ? part : best).id;
  return { tree: replace(tree, id, (node) => replace(all, keep, () => node)), inner: inner.id, x: l, y: t, w: r - l, h: b - t };
}

const object = (value: unknown): Record<string, unknown> | null =>
  value !== null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;

export interface DeviceSizes {
  splits: Readonly<Record<string, Readonly<Record<string, number>>>>;
  docks: Readonly<Record<string, number>>;
  /** Sizes in pixels of the workbench, for spaces that keep theirs. */
  kept?: Readonly<Record<string, Keep>>;
}

/** How many pixels of the plan make one of the workbench, which has a little more height. */
export interface Scale { x: number; y: number }
const SAME: Scale = { x: 1, y: 1 };

const scaled = (keep: Keep | undefined, x: number, y: number): Keep | undefined => keep && {
  ...(keep.width === undefined ? {} : { width: Math.round(keep.width * x) }),
  ...(keep.height === undefined ? {} : { height: Math.round(keep.height * y) }),
};

const LINE_STYLES = ["solid", "dashed", "dotted", "double"] as const;

/** How the line before a part of a layout is drawn, as far as the core can use it. */
function lineOf(node: unknown): { line?: LayoutLine } {
  const raw = object(object(node)?.line);
  const style = LINE_STYLES.find((each) => each === raw?.style);
  const line: LayoutLine = {
    ...(typeof raw?.width === "number" && raw.width >= 0 && raw.width <= 40 ? { width: raw.width } : {}),
    ...(style ? { style } : {}),
    ...(typeof raw?.color === "string" && /^#[0-9a-f]{6}$/i.test(raw.color) ? { color: raw.color } : {}),
  };
  return Object.keys(line).length ? { line } : {};
}

/** Reads a layout file's JSON as a tree of `w` by `h`, at the sizes this device shows. */
export function readTree(raw: unknown, layoutId: string, w: number, h: number, device: DeviceSizes = { splits: {}, docks: {} }, scale: Scale = SAME): Tree {
  const keepOf = (node: Record<string, unknown>, id: string): { keep?: Keep } => {
    const declared = object(node.keep);
    const keep: Keep = {};
    for (const axis of ["width", "height"] as const) {
      const size = declared?.[axis];
      if (typeof size === "number" && size >= 20 && size <= 10_000) keep[axis] = device.kept?.[id]?.[axis] ?? size;
    }
    return Object.keys(keep).length ? { keep: scaled(keep, scale.x, scale.y) } : {};
  };
  const items = (tabs: readonly unknown[], path: Path): Item[] =>
    tabs.map((panel, index) => ({ uid: serial++, from: [...path, "tabs", index], panel: object(panel) ?? {} }));
  const read = (value: unknown, path: Path): Tree => {
    const node = object(value);
    const dir = node?.type;
    if (node && (dir === "row" || dir === "column") && Array.isArray(node.children) && node.children.length > 0) {
      const id = `${layoutId}:/${path.join("/")}`;
      const declared = Array.isArray(node.weights) ? node.weights : [];
      const own = device.splits[id] ?? {};
      const weights = resolveSplitWeights(node.children.map((_, index) => {
        const weight: unknown = own[`${id}/children/${index}`] ?? declared[index];
        return typeof weight === "number" ? weight : null;
      }));
      const { children: written } = node;
      const children = node.children.map((child, index) => read(child, [...path, "children", index]));
      const nest = (index: number): Tree => {
        if (index === children.length - 1) return children[index];
        const rest = weights.slice(index + 1).reduce((sum, weight) => sum + weight, 0);
        // Fractions here; `settle` turns them into pixels.
        return { ...split(dir, children[index], nest(index + 1), weights[index], rest, index === 0 ? path : undefined), ...lineOf(written[index + 1]) };
      };
      return nest(0);
    }
    // As the core reads it: a type that is not a word is no type.
    if (node && typeof node.type !== "string" && Array.isArray(node.tabs)) return space(items(node.tabs, path), { from: path, ...keepOf(node, `${layoutId}:/${path.join("/")}`) });
    return space([], { from: path, unknown: true });
  };
  let tree = read(object(raw)?.root, ["root"]);
  const docks = object(object(raw)?.docks);
  // Two docks may each be nearly as wide as the window. Together they leave the middle a tenth.
  const across = dockShare(docks, "left", device) + dockShare(docks, "right", device);
  const narrow = across > 0.9 ? 0.9 / across : 1;
  for (const side of ["bottom", "right", "left"] as const) {
    const dock = object(docks?.[side]);
    if (!dock || !Array.isArray(dock.tabs) || dock.hidden === true) continue;
    const size = dockShare(docks, side, device) * (side === "bottom" ? 1 : narrow);
    const part = space(items(dock.tabs, ["docks", side]), { from: ["docks", side], dock: side, ...keepOf(dock, side) });
    // Left and right are shares of the whole window, so the second one is a larger share of the rest.
    if (side === "bottom") tree = split("column", tree, part, 1 - size, size);
    else if (side === "right") tree = split("row", tree, part, w - size * w - dockShare(docks, "left", device) * narrow * w, size * w);
    else tree = split("row", part, tree, size, 1 - size);
    tree = { ...tree, ...lineOf(dock) };
  }
  return settle(tree, w, h);
}

/** The share of the window a dock takes on this device; none when it is not shown. */
function dockShare(docks: Record<string, unknown> | null, side: DockSide, device: DeviceSizes): number {
  const dock = object(docks?.[side]);
  if (!dock || !Array.isArray(dock.tabs) || dock.hidden === true) return 0;
  return device.docks[side] ?? (typeof dock.size === "number" && dock.size >= 0.02 && dock.size <= 0.9 ? dock.size : 0.2);
}

/** A piece over the window (REQ-WRK-43). Its place is in pixels of the workbench, not of the plan. */
export interface Float {
  id: number;
  from?: Path;
  items: readonly Item[];
  place: LayoutFloatingPlace;
  /** The name of its look, so that a copy can have the same. */
  look?: string;
}

export interface Rect { left: number; top: number; width: number; height: number }

/** The smallest a floating piece may be, as the core says it. */
export const FLOAT_LEAST = { width: 40, height: 16 };
const FAR = 10_000;
const ANCHORS = ["top-left", "top-right", "bottom-left", "bottom-right"] as const;

export const newFloat = (items: readonly Item[], place: LayoutFloatingPlace): Float => ({ id: serial++, items, place });

/** Where a piece shows in a window of `w` by `h`. It is never pushed past a side. */
export function rectOf({ x, y, width, height, anchor }: LayoutFloatingPlace, w: number, h: number): Rect {
  const shown = { width: Math.min(width, w), height: Math.min(height, h) };
  const fromLeft = clamp(x, 0, w - shown.width);
  const fromTop = clamp(y, 0, h - shown.height);
  return {
    ...shown,
    left: anchor.endsWith("right") ? w - shown.width - fromLeft : fromLeft,
    top: anchor.startsWith("bottom") ? h - shown.height - fromTop : fromTop,
  };
}

/** A side or a corner of a piece, by the points of the compass. */
export type Edge = "n" | "e" | "s" | "w" | "ne" | "se" | "sw" | "nw";
export const EDGES: readonly Edge[] = ["n", "e", "s", "w", "ne", "se", "sw", "nw"];

/** A rectangle with one side or corner pulled by so much. What lies across from it stays where it is,
 *  and neither goes past a side of the window. */
export function resized(rect: Rect, edge: Edge, dx: number, dy: number, w: number, h: number): Rect {
  const right = rect.left + rect.width;
  const bottom = rect.top + rect.height;
  const left = edge.includes("w") ? clamp(rect.left + dx, 0, right - FLOAT_LEAST.width) : rect.left;
  const top = edge.startsWith("n") ? clamp(rect.top + dy, 0, bottom - FLOAT_LEAST.height) : rect.top;
  return {
    left,
    top,
    width: edge.includes("e") ? clamp(rect.width + dx, FLOAT_LEAST.width, w - left) : right - left,
    height: edge.startsWith("s") ? clamp(rect.height + dy, FLOAT_LEAST.height, h - top) : bottom - top,
  };
}

/** Says a rectangle from the corner nearest to it, so that it stays with that corner when the window changes. */
export function placeFrom(rect: Rect, w: number, h: number, bare: boolean): LayoutFloatingPlace {
  const width = clamp(Math.round(rect.width), FLOAT_LEAST.width, FAR);
  const height = clamp(Math.round(rect.height), FLOAT_LEAST.height, FAR);
  const right = rect.left + width / 2 > w / 2;
  const bottom = rect.top + height / 2 > h / 2;
  return {
    x: clamp(Math.round(right ? w - rect.left - width : rect.left), 0, FAR),
    y: clamp(Math.round(bottom ? h - rect.top - height : rect.top), 0, FAR),
    width,
    height,
    anchor: `${bottom ? "bottom" : "top"}-${right ? "right" : "left"}`,
    bare,
  };
}

const ASIDE = 24;

/** Where a new piece starts: the rectangle given, or a step aside from the pieces already lying
 *  there, so that none hides another. Down and to the right first, then up and to the left. */
export function aside(rect: Rect, taken: readonly Rect[], w: number, h: number): Rect {
  const clear = (at: Rect) => taken.every((each) => Math.abs(each.left - at.left) >= ASIDE || Math.abs(each.top - at.top) >= ASIDE);
  for (const step of [ASIDE, -ASIDE]) {
    for (let at = rect; at.left >= 0 && at.top >= 0 && at.left + at.width <= w && at.top + at.height <= h; at = { ...at, left: at.left + step, top: at.top + step }) {
      if (clear(at)) return at;
    }
  }
  return rect;
}

/** The pieces over the window that the app can show, as the core reads them. The rest stay in the file. */
export function readFloats(raw: unknown): Float[] {
  const written = object(raw)?.floating;
  if (!Array.isArray(written)) return [];
  const whole = (value: unknown, low: number): value is number => Number.isInteger(value) && (value as number) >= low && (value as number) <= FAR;
  return written.flatMap((value, index) => {
    const piece = object(value);
    if (!piece || !Array.isArray(piece.tabs)) return [];
    const { x, y, width, height, anchor = "top-left", bare = false, locked = false, hidden = false, group, look } = piece;
    if (!whole(x, 0) || !whole(y, 0) || !whole(width, FLOAT_LEAST.width) || !whole(height, FLOAT_LEAST.height) || typeof bare !== "boolean" || typeof locked !== "boolean" || typeof hidden !== "boolean" || (group !== undefined && !whole(group, 1))) return [];
    const corner = ANCHORS.find((each) => each === anchor);
    if (!corner) return [];
    const path: Path = ["floating", index];
    return [{
      id: serial++,
      from: path,
      items: piece.tabs.map((panel, tab) => ({ uid: serial++, from: [...path, "tabs", tab], panel: object(panel) ?? {} })),
      place: { x, y, width, height, anchor: corner, bare, ...(group === undefined ? {} : { group }), ...(locked ? { locked } : {}), ...(hidden ? { hidden } : {}) },
      ...(typeof look === "string" ? { look } : {}),
    }];
  });
}

/** Where every node and panel of a tree is once the edit is written. */
export type Places = ReadonlyMap<number, Path>;

function takeDock(tree: Tree, side: DockSide): { dock: Space; size: number; line?: LayoutLine; rest: Tree } | null {
  const dir: Direction = side === "bottom" ? "column" : "row";
  if (!isSplit(tree) || tree.dir !== dir) return null;
  const [near, far] = side === "left" ? ["a", "b"] as const : ["b", "a"] as const;
  const child = tree[near];
  const size = side === "left" ? tree.sa : tree.sb;
  if (!isSplit(child)) return child.dock === side && !child.unknown ? { dock: child, size, line: tree.line, rest: survivor(tree, far) } : null;
  const taken = takeDock(child, side);
  if (!taken) return null;
  const rest = side === "left"
    ? { ...tree, a: taken.rest, sa: tree.sa - taken.size }
    : { ...tree, b: taken.rest, sb: tree.sb - taken.size };
  return { ...taken, rest };
}

/** Says a tree of `w` by `h` as one edit, and where each part of it lands in the file. */
export function arrangeEdit(tree: Tree, w: number, h: number, scale: Scale = SAME, floats: readonly Float[] = []): { edit: LayoutEdit; places: Places } {
  const places = new Map<number, Path>();
  const docks: LayoutArrangedDock[] = [];
  const keepOf = ({ keep }: Space) => keep ? { keep: scaled(keep, 1 / scale.x, 1 / scale.y) } : {};
  const panelsOf = (items: readonly Item[], path: Path): LayoutArrangedPanel[] => items.map((item, index) => {
    places.set(item.uid, [...path, "tabs", index]);
    return item.from ? { panel: "keep", from: item.from } : { panel: "add", value: item.panel };
  });
  let rest = settle(tree, w, h);
  for (const side of ["left", "right", "bottom"] as const) {
    const taken = takeDock(rest, side);
    const share = taken ? taken.size / (side === "bottom" ? h : w) : 0;
    if (!taken || share < 0.02 || share > 0.9) continue;
    const path: Path = ["docks", side];
    places.set(taken.dock.id, path);
    const moved = taken.dock.from?.[0] === "docks" && taken.dock.from[1] !== side ? { from: taken.dock.from[1] as DockSide } : {};
    docks.push({ side, ...moved, size: share, panels: panelsOf(taken.dock.items, path), ...keepOf(taken.dock), ...(taken.line ? { line: taken.line } : {}) });
    rest = taken.rest;
  }
  const write = (node: Tree, path: Path): LayoutArrangement => {
    places.set(node.id, path);
    if (!isSplit(node)) {
      if (node.unknown && node.from) return { node: "unknown", from: node.from };
      return { node: "tabs", from: node.from ?? null, panels: panelsOf(node.items, path), ...keepOf(node) };
    }
    // Lines drawn beside each other are one split in the file.
    const parts: Array<{ tree: Tree; size: number }> = [];
    const lines: Array<LayoutLine | null> = [];
    const collect = (part: Tree, size: number) => {
      if (isSplit(part) && part.dir === node.dir && !part.from) {
        collect(part.a, part.sa);
        lines.push(part.line ?? null);
        collect(part.b, part.sb);
      } else parts.push({ tree: part, size });
    };
    collect(node.a, node.sa);
    lines.push(node.line ?? null);
    collect(node.b, node.sb);
    return {
      node: "split",
      from: node.from ?? null,
      direction: node.dir,
      weights: parts.map((part) => Math.max(part.size, 1)),
      children: parts.map((part, index) => write(part.tree, [...path, "children", index])),
      ...(lines.some((line) => line !== null) ? { lines } : {}),
    };
  };
  const root = write(rest, ["root"]);
  const floating = floats.map((piece, index) => {
    const path: Path = ["floating", index];
    places.set(piece.id, path);
    const look = piece.from || !piece.look ? {} : { look: piece.look };
    return { from: piece.from ?? null, panels: panelsOf(piece.items, path), place: piece.place, ...look };
  });
  return { edit: { op: "arrange", root, docks, ...(floating.length ? { floating } : {}) }, places };
}

/** Where the save put each panel it wrote. One that was rewritten since is not in the file yet. */
const savedItems = (items: readonly Item[], places: Places, saved: readonly Item[]): Item[] => {
  const panels = new Map(saved.map((item) => [item.uid, item.panel]));
  return items.map(({ uid, panel }) => {
    const from = panels.get(uid) === panel ? places.get(uid) : undefined;
    return from ? { uid, from, panel } : { uid, panel };
  });
};

const heldBy = ({ items }: { items: readonly Item[] }) => items.length ? JSON.stringify(items.map((item) => item.panel)) : "";

/** Gives what is read again the numbers of what held the same before, so that it is seen to go from
 *  where it was to where it is. */
export function sameNumbers(before: { tree: Tree; floats: readonly Float[] }, next: { tree: Tree; floats: Float[] }): { tree: Tree; floats: Float[] } {
  const free = [...spacesOf(before.tree), ...before.floats];
  const number = <T extends { id: number; items: readonly Item[] }>(part: T): T => {
    const at = heldBy(part) ? free.findIndex((each) => heldBy(each) === heldBy(part)) : -1;
    return at === -1 ? part : { ...part, id: free.splice(at, 1)[0].id };
  };
  const visit = (node: Tree): Tree => isSplit(node) ? { ...node, a: visit(node.a), b: visit(node.b) } : number(node);
  return { tree: visit(next.tree), floats: next.floats.map(number) };
}

/** After a save, points the floating pieces at the file as it is now. */
export const rebaseFloats = (floats: readonly Float[], places: Places, saved: readonly Float[]): Float[] => floats.map((piece) => {
  const at = <T extends { from?: Path }>(node: T, id: number): T => {
    const { from: _from, ...rest } = node;
    const path = places.get(id);
    return (path ? { ...rest, from: path } : rest) as T;
  };
  return { ...at(piece, piece.id), items: savedItems(piece.items, places, saved.flatMap((each) => each.items)) };
});

/** After a save, points a tree at the file as it is now. The tree may have been edited since. */
export function rebase(tree: Tree, places: Places, saved: Tree): Tree {
  const held = spacesOf(saved).flatMap((part) => part.items);
  const dockIds = new Set(spacesOf(saved).filter((part) => part.dock && places.get(part.id)?.[0] === "docks").map((part) => part.id));
  const at = <T extends { from?: Path }>(node: T, id: number): T => {
    const { from: _from, ...rest } = node;
    const path = places.get(id);
    return (path ? { ...rest, from: path } : rest) as T;
  };
  const visit = (node: Tree): Tree => {
    if (isSplit(node)) return { ...at(node, node.id), a: visit(node.a), b: visit(node.b) };
    const { dock, ...rest } = at(node, node.id);
    return {
      ...rest,
      ...(dock && dockIds.has(node.id) ? { dock } : {}),
      items: savedItems(node.items, places, held),
    };
  };
  return visit(tree);
}
