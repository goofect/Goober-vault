// Sizes the spaces inside a workbench area where shares are not enough: a folded space is a strip
// (REQ-WRK-28), and a space can keep its width or height while the others stretch (REQ-WRK-29).
// An area with neither is left to Dockview. Docks fold and keep their size on their own.

import type { DockviewApi, SerializedDockview } from "dockview";
import { fit, type Fitted, type Keep, type Part } from "./fitSizes";

type Node = { type: string; size?: number; data: unknown };
type Leaf = { id: string; views: string[] };
type Size = { w: number; h: number };

export const FOLDED_CLASS = "workspace-space-folded";
/** The least Dockview gives a group. */
const LEAST = 100;
const FREE = { minimumWidth: LEAST, minimumHeight: LEAST, maximumWidth: Number.MAX_SAFE_INTEGER, maximumHeight: Number.MAX_SAFE_INTEGER };

/** Dockview types a group without its element, which every group has. */
const elementOf = (group: unknown) => (group as { element: HTMLElement }).element;
const leafId = (node: Node) => node.type === "leaf" ? (node.data as Leaf).id : null;
const childrenOf = (node: Node) => node.type === "branch" ? node.data as Node[] : [];
/** A part of the picture by the spaces in it, whatever else moved. */
const keyOf = (node: Node): string => leafId(node) ?? childrenOf(node).map(keyOf).join("\n");
const runsAcross = (layout: SerializedDockview) => String(layout.grid.orientation) === "HORIZONTAL";

function eachRow(layout: SerializedDockview, visit: (children: Node[], across: boolean) => void) {
  const walk = (node: Node, across: boolean) => {
    if (node.type !== "branch") return;
    visit(childrenOf(node), across);
    childrenOf(node).forEach((child) => walk(child, !across));
  };
  walk(layout.grid.root as Node, runsAcross(layout));
}

/** The row or column a space sits in, and whether that runs across the window. */
function seatOf(layout: SerializedDockview, groupId: string) {
  let seat: { siblings: Node[]; across: boolean } | null = null;
  eachRow(layout, (siblings, across) => {
    if (siblings.some((node) => leafId(node) === groupId)) seat = { siblings, across };
  });
  return seat as { siblings: Node[]; across: boolean } | null;
}

/** The spaces that can be folded together: every row and column keeps one that stays open. */
export function foldable(layout: SerializedDockview, wanted: readonly string[]): string[] {
  const kept: string[] = [];
  for (const id of wanted) {
    const open = seatOf(layout, id)?.siblings.filter((node) => {
      const leaf = leafId(node);
      return leaf === null || (leaf !== id && !kept.includes(leaf));
    });
    if (open?.length) kept.push(id);
  }
  return kept;
}

/** What each space measures. */
function measured(layout: SerializedDockview): Map<string, Size> {
  const sizes = new Map<string, Size>();
  const walk = (node: Node, across: boolean, w: number, h: number) => {
    const id = leafId(node);
    if (id !== null) sizes.set(id, { w, h });
    for (const child of childrenOf(node)) walk(child, !across, across ? child.size ?? 0 : w, across ? h : child.size ?? 0);
  };
  walk(layout.grid.root as Node, runsAcross(layout), layout.grid.width, layout.grid.height);
  return sizes;
}

export interface SizeRules {
  /** A strip's width in a row, and its height in a column. */
  strip: () => { width: number; height: number };
  /** Spaces that keep a width or height, by ID. */
  keeps: () => Readonly<Record<string, Keep>>;
  /** Somebody dragged a space that keeps its size to another one. */
  onKept: (groupId: string, keep: Keep) => void;
}

export class SpaceSizes {
  readonly folded = new Set<string>();
  /** The share of its row or column that each part was given by hand or by the file. */
  private shares = new Map<string, number>();
  /** What each space measured when this last set the sizes. Anything else was dragged. */
  private set: Map<string, Size> | null = null;
  /** The area's own size at that time. */
  private area: Size = { w: 0, h: 0 };

  constructor(private api: DockviewApi, private rules: SizeRules) {}

  private keepOf(id: string): Keep | undefined {
    return Object.hasOwn(this.rules.keeps(), id) ? this.rules.keeps()[id] : undefined;
  }

  /** The area at the shares it was given, so that neither a strip nor a kept size is saved as one. */
  picture(): SerializedDockview {
    if (!this.set) return this.api.toJSON();
    this.absorb();
    const picture = structuredClone(this.api.toJSON());
    eachRow(picture, (children) => {
      const whole = children.reduce((sum, child) => sum + (child.size ?? 0), 0);
      const shares = children.map((child) => this.shares.get(keyOf(child)));
      if (shares.some((share) => share === undefined)) return;
      const all = shares.reduce<number>((sum, share) => sum + share!, 0);
      children.forEach((child, index) => { child.size = whole * shares[index]! / all; });
    });
    return picture;
  }

  /** Sizes the area to its place in the window. */
  layout(width: number, height: number) {
    if (this.set) this.absorb();
    this.api.layout(width, height);
    if (this.set) this.settle([...this.folded]);
  }

  /** Takes over the sizes somebody dragged since the last time. */
  private absorb() {
    if (!this.set || this.api.hasMaximizedGroup()) return;
    const live = this.api.toJSON();
    // Dockview follows the window by itself. That is not somebody dragging.
    if (live.grid.width !== this.area.w || live.grid.height !== this.area.h) return;
    const now = measured(live);
    const before = this.set;
    const moved = (id: string, axis: "w" | "h") => {
      const was = before.get(id);
      return was !== undefined && Math.abs(was[axis] - now.get(id)![axis]) > 1;
    };
    if (![...now.keys()].some((id) => moved(id, "w") || moved(id, "h"))) return;
    eachRow(live, (children, across) => {
      const free = children.filter((child) => !this.isSet(child, across));
      const known = free.map((child) => this.shares.get(keyOf(child)));
      const share = known.some((value) => value === undefined) ? 1 : known.reduce<number>((sum, value) => sum + value!, 0);
      const room = free.reduce((sum, child) => sum + (child.size ?? 0), 0) || 1;
      for (const child of free) this.shares.set(keyOf(child), share * (child.size ?? 0) / room);
    });
    this.set = now;
    for (const [id, size] of now) {
      const keep = this.keepOf(id);
      if (!keep || this.folded.has(id)) continue;
      const next = { ...keep };
      if (keep.width !== undefined && moved(id, "w")) next.width = Math.round(size.w);
      if (keep.height !== undefined && moved(id, "h")) next.height = Math.round(size.h);
      if (next.width !== keep.width || next.height !== keep.height) this.rules.onKept(id, next);
    }
  }

  /** Whether a part of a row or column has its size set, and does not stretch. */
  private isSet(node: Node, across: boolean): boolean {
    const id = leafId(node);
    if (id === null) return childrenOf(node).some((child) => this.isSet(child, across));
    return this.folded.has(id) || (across ? this.keepOf(id)?.width : this.keepOf(id)?.height) !== undefined;
  }

  /** Folds exactly these spaces, and gives every space its size. `rebuilt` when the area was just made again. */
  apply(wanted: readonly string[], rebuilt = false) {
    if (rebuilt) {
      this.set = null;
      this.folded.clear();
    }
    const here = (id: string) => this.api.getGroup(id) !== undefined;
    const special = wanted.some(here) || Object.keys(this.rules.keeps()).some(here);
    if ((!special && !this.set) || this.api.hasMaximizedGroup()) return;
    this.absorb();
    this.settle(wanted.filter(here), special);
  }

  private settle(wanted: readonly string[], special = true) {
    if (this.api.hasMaximizedGroup()) return;
    const live = this.api.toJSON();
    // A row that is new, or holds other spaces than before, starts from what it shows.
    eachRow(live, (children) => {
      if (this.set && children.every((child) => this.shares.has(keyOf(child)))) return;
      const whole = children.reduce((sum, child) => sum + (child.size ?? 0), 0) || 1;
      for (const child of children) this.shares.set(keyOf(child), (child.size ?? 0) / whole);
    });

    const folding = new Set(foldable(live, wanted));
    for (const id of this.folded) {
      const group = folding.has(id) ? undefined : this.api.getGroup(id);
      if (!group) continue;
      elementOf(group).classList.remove(FOLDED_CLASS);
      group.api.setHeaderPosition("top");
    }
    this.folded.clear();
    for (const id of folding) {
      const group = this.api.getGroup(id)!;
      this.folded.add(id);
      elementOf(group).classList.add(FOLDED_CLASS);
      group.api.setHeaderPosition(seatOf(live, id)!.across ? "left" : "top");
    }

    const strip = this.rules.strip();
    const partOf = (node: Node, across: boolean): Part => {
      const id = leafId(node);
      if (id === null) {
        const children = childrenOf(node);
        return { dir: across ? "row" : "column", children: children.map((child) => partOf(child, !across)), shares: children.map((child) => this.shares.get(keyOf(child)) ?? 0) };
      }
      const keep = this.keepOf(id);
      if (!folding.has(id)) return { keep };
      return { keep: across ? { ...keep, height: strip.height } : { ...keep, width: strip.width } };
    };
    const { width, height } = live.grid;
    const sizes = new Map<string, Size>();
    const collect = (node: Node, fitted: Fitted) => {
      const id = leafId(node);
      if (id !== null) sizes.set(id, { w: fitted.w, h: fitted.h });
      childrenOf(node).forEach((child, index) => collect(child, fitted.children[index]));
    };
    collect(live.grid.root as Node, fit(partOf(live.grid.root as Node, runsAcross(live)), width, height));

    // Dockview has no way to set all sizes at once, so each is held to its own and then let go.
    for (const [id, { w, h }] of sizes) {
      this.api.getGroup(id)?.api.setConstraints({ minimumWidth: w, maximumWidth: w, minimumHeight: h, maximumHeight: h });
    }
    this.api.layout(width, height, true);
    for (const [id, { w, h }] of sizes) {
      const seat = seatOf(live, id);
      this.api.getGroup(id)?.api.setConstraints({
        ...FREE,
        minimumWidth: Math.min(LEAST, w),
        minimumHeight: Math.min(LEAST, h),
        ...(folding.has(id) ? seat?.across ? { minimumWidth: w, maximumWidth: w } : { minimumHeight: h, maximumHeight: h } : {}),
      });
    }
    this.set = special ? measured(this.api.toJSON()) : null;
    this.area = { w: width, h: height };
  }
}
