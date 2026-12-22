// Shares out a window among spaces, some of which keep their width or height (REQ-WRK-29).
// The workbench and Arrange both use it, so that what is drawn is what is shown.

export interface Keep { width?: number; height?: number }
export type Direction = "row" | "column";
export interface Row { dir: Direction; children: Part[]; shares: number[] }
export interface Leaf { keep?: Keep }
export type Part = Row | Leaf;
export interface Fitted { w: number; h: number; children: Fitted[] }

/** The least a space that stretches may measure. */
const LEAST = 100;

const isRow = (part: Part): part is Row => "dir" in part;

interface Measure {
  /** Pixels that spaces in it keep, along the direction asked about. */
  fixed: number;
  /** How much of its share is left to stretch, from 0 to 1. */
  flex: number;
  /** The least it needs to stretch into. */
  least: number;
}

function measure(part: Part, dir: Direction): Measure {
  if (!isRow(part)) {
    const kept = dir === "row" ? part.keep?.width : part.keep?.height;
    return kept === undefined ? { fixed: 0, flex: 1, least: LEAST } : { fixed: kept, flex: 0, least: 0 };
  }
  const inside = part.children.map((child) => measure(child, dir));
  if (part.dir !== dir) {
    // Side by side with the direction, so one that keeps its size speaks for them all.
    const kept = inside.filter((child) => child.flex === 0).map((child) => child.fixed);
    return kept.length
      ? { fixed: Math.max(...kept), flex: 0, least: 0 }
      : { fixed: 0, flex: 1, least: Math.max(...inside.map((child) => child.least)) };
  }
  const whole = part.shares.reduce((sum, share) => sum + share, 0) || 1;
  return {
    fixed: inside.reduce((sum, child) => sum + child.fixed, 0),
    flex: inside.reduce((sum, child, index) => sum + child.flex * part.shares[index] / whole, 0),
    least: inside.reduce((sum, child) => sum + child.least, 0),
  };
}

/** Gives every part its size. Spaces that keep theirs give way only when the others would get too small. */
export function fit(part: Part, w: number, h: number): Fitted {
  if (!isRow(part)) return { w, h, children: [] };
  const total = part.dir === "row" ? w : h;
  const inside = part.children.map((child) => measure(child, part.dir));
  const fixed = inside.reduce((sum, child) => sum + child.fixed, 0);
  const weights = inside.map((child, index) => child.flex * part.shares[index]);
  const flex = weights.reduce((sum, weight) => sum + weight, 0);
  const least = Math.min(total, inside.reduce((sum, child) => sum + child.least, 0));
  const scale = fixed === 0 ? 1 : flex === 0 ? total / fixed : Math.min(1, (total - least) / fixed);
  const room = total - fixed * scale;
  let end = 0;
  let given = 0;
  return {
    w,
    h,
    children: part.children.map((child, index) => {
      end += inside[index].fixed * scale + (flex > 0 ? room * weights[index] / flex : 0);
      const size = (index === part.children.length - 1 ? total : Math.round(end)) - given;
      given += size;
      return part.dir === "row" ? fit(child, size, h) : fit(child, w, size);
    }),
  };
}
