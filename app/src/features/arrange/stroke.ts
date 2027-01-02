// What a hand drew: a line, a box (or a corner or U that ends at the walls), or a scribble.

import type { Box, Direction } from "./arrangeTree";

export type Point = readonly [x: number, y: number];
export type Stroke =
  | ({ kind: "line"; dir: Direction } & Box)
  /** `closed` is a whole ring, and not a corner that carries on to a wall. */
  | ({ kind: "box"; closed: boolean } & Box)
  | ({ kind: "scribble" } & Box);

const BEYOND = 1e6;

function turns(values: readonly number[]): number {
  let far = values[0];
  let direction = 0;
  let count = 0;
  for (const value of values) {
    if (direction >= 0 && value < far - 12) {
      if (direction) count += 1;
      direction = -1;
      far = value;
    } else if (direction <= 0 && value > far + 12) {
      if (direction) count += 1;
      direction = 1;
      far = value;
    } else if (direction > 0 ? value > far : value < far) far = value;
  }
  return count;
}

export function readStroke(points: readonly Point[]): Stroke {
  const xs = points.map(([x]) => x);
  const ys = points.map(([, y]) => y);
  const box: Box = { l: Math.min(...xs), r: Math.max(...xs), t: Math.min(...ys), b: Math.max(...ys) };
  const w = box.r - box.l;
  const h = box.b - box.t;
  if (Math.max(turns(xs), turns(ys)) >= 3) return { kind: "scribble", ...box };

  let length = 0;
  for (let index = 1; index < points.length; index += 1) {
    length += Math.hypot(points[index][0] - points[index - 1][0], points[index][1] - points[index - 1][1]);
  }
  const first = points[0];
  const last = points[points.length - 1];
  const chord = Math.hypot(last[0] - first[0], last[1] - first[1]);
  const small = Math.min(w, h);
  const large = Math.max(w, h);
  // A small ring is a box too, as a button is drawn: it comes back to where it began, with room inside.
  if (chord < 0.35 * large && small >= 18 && length > 1.6 * large) return { kind: "box", closed: true, ...box };
  if (small < 40 || small / large < 0.2 || (chord > 0 && length / chord < 1.12)) {
    return { kind: "line", dir: h >= w ? "row" : "column", ...box };
  }
  if (chord < 0.35 * large) return { kind: "box", closed: true, ...box };

  // An open stroke carries on to the wall at both of its ends.
  const near = Math.max(1, Math.floor(points.length * 0.2));
  const carryOn = (from: Point, to: Point) => {
    const dx = to[0] - from[0];
    const dy = to[1] - from[1];
    if (Math.abs(dx) > Math.abs(dy)) {
      if (dx > 0) box.r = BEYOND;
      else box.l = -BEYOND;
    } else if (dy > 0) box.b = BEYOND;
    else box.t = -BEYOND;
  };
  carryOn(points[Math.min(near, points.length - 1)], first);
  carryOn(points[Math.max(0, points.length - 1 - near)], last);
  return { kind: "box", closed: false, ...box };
}
