// Folds a space inside the workbench down to a strip, on this device only (REQ-WRK-28).
// Docks fold on their own: see DockArea.

import type { DockviewApi, SerializedDockview } from "dockview";

type Node = { type: string; size?: number; data: unknown };
type Leaf = { id: string; views: string[] };
type Seat = { siblings: Node[]; index: number; across: boolean };

export const FOLDED_CLASS = "workspace-space-folded";

const FREE = { minimumWidth: 100, minimumHeight: 100, maximumWidth: Number.MAX_SAFE_INTEGER, maximumHeight: Number.MAX_SAFE_INTEGER };

/** Dockview types a group without its element, which every group has. */
const elementOf = (group: unknown) => (group as { element: HTMLElement }).element;

const leafId = (node: Node) => node.type === "leaf" ? (node.data as Leaf).id : null;

/** Where a space sits: its row or column, and whether that runs across the window. */
function seatOf(layout: SerializedDockview, groupId: string): Seat | null {
  const visit = (node: Node, across: boolean): Seat | null => {
    if (node.type !== "branch") return null;
    const siblings = node.data as Node[];
    const index = siblings.findIndex((child) => leafId(child) === groupId);
    if (index >= 0) return { siblings, index, across };
    for (const child of siblings) {
      const found = visit(child, !across);
      if (found) return found;
    }
    return null;
  };
  return visit(layout.grid.root as Node, String(layout.grid.orientation) === "HORIZONTAL");
}

/** The spaces that can be folded together: every row and column keeps one that stays open. */
export function foldable(layout: SerializedDockview, wanted: readonly string[]): string[] {
  const kept: string[] = [];
  for (const id of wanted) {
    const seat = seatOf(layout, id);
    const open = seat?.siblings.filter((node) => { const leaf = leafId(node); return leaf === null || (leaf !== id && !kept.includes(leaf)); });
    if (open?.length) kept.push(id);
  }
  return kept;
}

const total = (nodes: readonly Node[]) => nodes.reduce((sum, node) => sum + (node.size ?? 0), 0);

/** The share of its row or column that a space has. */
export function shareOf(layout: SerializedDockview, groupId: string): number | null {
  const seat = seatOf(layout, groupId);
  const all = seat ? total(seat.siblings) : 0;
  return seat && all > 0 ? (seat.siblings[seat.index].size ?? 0) / all : null;
}

/** The same picture with every folded space back at its own share, so a strip is never saved as a size. */
export function withoutFolds(layout: SerializedDockview, shares: ReadonlyMap<string, number>): SerializedDockview {
  if (shares.size === 0) return layout;
  const next = structuredClone(layout);
  const visit = (node: Node) => {
    if (node.type !== "branch") return;
    const children = node.data as Node[];
    const shareFor = (child: Node) => { const id = leafId(child); return id === null ? undefined : shares.get(id); };
    const foldedShare = children.reduce((sum, child) => sum + (shareFor(child) ?? 0), 0);
    if (foldedShare > 0 && foldedShare < 1) {
      const whole = total(children.filter((child) => shareFor(child) === undefined)) / (1 - foldedShare);
      for (const child of children) {
        const share = shareFor(child);
        if (share !== undefined) child.size = whole * share;
      }
    }
    children.forEach(visit);
  };
  visit(next.grid.root as Node);
  return next;
}

/** Keeps one workbench area's folded spaces as strips. */
export class SpaceFolds {
  /** The folded spaces, and the share each goes back to. */
  readonly shares = new Map<string, number>();
  constructor(private api: DockviewApi, private strip: () => { width: number; height: number }) {}

  /** The area as if nothing were folded. */
  picture(): SerializedDockview {
    return withoutFolds(this.api.toJSON(), this.shares);
  }

  /** Folds exactly these spaces, and opens the others. `rebuilt` when the area was just made again. */
  apply(wanted: readonly string[], rebuilt = false) {
    if (rebuilt) this.shares.clear();
    if (wanted.length === 0 && this.shares.size === 0) return;
    const picture = this.picture();
    const folding = foldable(picture, wanted.filter((id) => this.api.getGroup(id)));
    const opening = [...this.shares.keys()].filter((id) => !folding.includes(id));
    for (const id of opening) {
      this.shares.delete(id);
      const group = this.api.getGroup(id);
      if (!group) continue;
      elementOf(group).classList.remove(FOLDED_CLASS);
      group.api.setHeaderPosition("top");
      group.api.setConstraints(FREE);
    }
    const { width, height } = this.strip();
    for (const id of folding) {
      const group = this.api.getGroup(id)!;
      const { across } = seatOf(picture, id)!;
      if (!this.shares.has(id)) this.shares.set(id, shareOf(picture, id) ?? 0);
      elementOf(group).classList.add(FOLDED_CLASS);
      group.api.setHeaderPosition(across ? "left" : "top");
      group.api.setConstraints(across
        ? { ...FREE, minimumWidth: width, maximumWidth: width }
        : { ...FREE, minimumHeight: height, maximumHeight: height });
      group.api.setSize(across ? { width } : { height });
    }
    for (const id of opening) {
      const group = this.api.getGroup(id);
      const seat = group && seatOf(picture, id);
      if (!group || !seat) continue;
      // The room there is now, less the strips still beside it, shared as before.
      const strips = seat.siblings.filter((node) => this.shares.has(leafId(node) ?? ""));
      const live = seatOf(this.api.toJSON(), id)!;
      const room = total(live.siblings) - strips.length * (seat.across ? width : height);
      const size = Math.round(room * (seat.siblings[seat.index].size ?? 0) / Math.max(1, total(seat.siblings) - total(strips)));
      group.api.setSize(seat.across ? { width: size } : { height: size });
    }
  }
}
