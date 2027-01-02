// Where a part stands on a path (REQ-WRK-72). Lengths are in pixels, and places are from the middle
// of the piece. Only numbers: nothing here knows about the page.

import type { LayoutMotionPathShape } from "../../host";

type Spot = readonly [x: number, y: number];

const shapes: Record<LayoutMotionPathShape, (share: number, w: number, h: number) => Spot> = {
  row: (share, w) => [(share - 0.5) * w, 0],
  column: (share, _w, h) => [0, (share - 0.5) * h],
  // From the top, the way a clock goes.
  circle: (share, w, h) => [Math.sin(share * 2 * Math.PI) * w / 2, -Math.cos(share * 2 * Math.PI) * h / 2],
  arch: (share, w, h) => [-Math.cos(share * Math.PI) * w / 2, h / 2 - Math.sin(share * Math.PI) * h],
  wave: (share, w, h) => [(share - 0.5) * w, -Math.sin(share * 4 * Math.PI) * h / 2],
  box: (share, w, h) => {
    const at = share * 2 * (w + h);
    if (at < w) return [at - w / 2, -h / 2];
    if (at < w + h) return [w / 2, at - w - h / 2];
    if (at < 2 * w + h) return [w * 1.5 + h - at, h / 2];
    return [-w / 2, 1.5 * h + 2 * w - at];
  },
};
/** The end of these is their start. */
const ROUND = new Set<LayoutMotionPathShape>(["circle", "box"]);

export interface Path {
  length: number;
  /** The place at so many pixels along, and which way the path goes there, in degrees. Past the end it starts again. */
  at: (along: number) => { x: number; y: number; turn: number };
}

const PIECES = 240;

/** `least` is how long a straight path is made, so that what goes round on it has left before it is back. */
export function pathOf(shape: LayoutMotionPathShape, width: number, height: number, least = 0): Path {
  const spot = shapes[shape];
  const [w, h] = [shape === "row" ? Math.max(width, least) : width, shape === "column" ? Math.max(height, least) : height];
  const spots = Array.from({ length: PIECES + 1 }, (_, index) => spot(index / PIECES, w, h));
  const reached = [0];
  for (let index = 1; index <= PIECES; index++) reached.push(reached[index - 1]! + Math.hypot(spots[index]![0] - spots[index - 1]![0], spots[index]![1] - spots[index - 1]![1]));
  const length = reached[PIECES]!;
  return {
    length,
    at: (along) => {
      const to = length ? ((along % length) + length) % length : 0;
      let low = 0;
      let high = PIECES;
      while (high - low > 1) { const middle = (low + high) >> 1; if (reached[middle]! <= to) low = middle; else high = middle; }
      const [from, next] = [spots[low]!, spots[high]!];
      const share = reached[high]! > reached[low]! ? (to - reached[low]!) / (reached[high]! - reached[low]!) : 0;
      return {
        x: from[0] + (next[0] - from[0]) * share,
        y: from[1] + (next[1] - from[1]) * share,
        turn: Math.atan2(next[1] - from[1], next[0] - from[0]) * 180 / Math.PI,
      };
    },
  };
}

/** Where the middle of each part starts, in pixels along: evenly round a closed path and for copies, or
 *  one after another as they are wide, in the middle of an open path. */
export function starts(widths: readonly number[], shape: LayoutMotionPathShape, length: number, gap: number, evenly: boolean): number[] {
  if (evenly) return widths.map((_, index) => (index + (ROUND.has(shape) ? 0 : 0.5)) * length / widths.length);
  const total = widths.reduce((sum, width) => sum + width + gap, -gap);
  // On a closed path the middle of the words is at its start, which is the top.
  let at = ROUND.has(shape) ? -total / 2 : (length - total) / 2;
  return widths.map((width) => { const middle = at + width / 2; at += width + gap; return middle; });
}
