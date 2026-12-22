// Which side docks fold by themselves so that the middle stays wide enough to read (REQ-WRK-28).

/** The least width that is comfortable for a note, in pixels. */
export const READABLE_WIDTH = 360;

export interface SideDock { id: string; width: number; folded: boolean }

/** The docks to fold, in the order given, until the middle has room. None when the window has no size. */
export function docksToFold(total: number, docks: readonly SideDock[], strip: number): string[] {
  if (total <= 0) return [];
  let middle = total - docks.reduce((sum, dock) => sum + (dock.folded ? strip : dock.width), 0);
  const folding: string[] = [];
  for (const dock of docks) {
    if (middle >= READABLE_WIDTH) break;
    if (dock.folded || dock.width <= strip) continue;
    middle += dock.width - strip;
    folding.push(dock.id);
  }
  return folding;
}
