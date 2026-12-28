// Which side docks fold by themselves so that the middle stays wide enough to read (REQ-WRK-28).
import type { LayoutNode } from "../../host/bindings/LayoutNode";

/** The least width that is comfortable for a note, in pixels. */
export const READABLE_WIDTH = 360;
/** The least width for each space that stands beside another, in pixels. */
export const SPACE_WIDTH = 230;

const columns = (node: LayoutNode): number => {
  if (node.node_type !== "split") return 1;
  const counts = node.children.map((child) => columns(child.node));
  return node.direction === "row" ? counts.reduce((sum, count) => sum + count, 0) : Math.max(1, ...counts);
};

/** How wide the middle has to be for the spaces of this layout. */
export const middleNeeded = (root: LayoutNode | null | undefined): number =>
  Math.max(READABLE_WIDTH, root ? columns(root) * SPACE_WIDTH : 0);

export interface SideDock { id: string; width: number; folded: boolean }

/** The docks to fold, in the order given, until the middle has room. None when the window has no size. */
export function docksToFold(total: number, docks: readonly SideDock[], strip: number, needed = READABLE_WIDTH): string[] {
  if (total <= 0) return [];
  let middle = total - docks.reduce((sum, dock) => sum + (dock.folded ? strip : dock.width), 0);
  const folding: string[] = [];
  for (const dock of docks) {
    if (middle >= needed) break;
    if (dock.folded || dock.width <= strip) continue;
    middle += dock.width - strip;
    folding.push(dock.id);
  }
  return folding;
}
