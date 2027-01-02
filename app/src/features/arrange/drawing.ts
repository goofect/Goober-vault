// Turns a stroke on the window into the tree it would make, so that it can be shown before the hand
// lets go. Nothing snaps unless Shift is held.

import {
  carve, cut, findSpace, join, LEAST, place, type Direction, type Joined, type Placed, type PlacedLine, type PlacedSpace, type Tree,
} from "./arrangeTree";
import { readStroke, type Point } from "./stroke";

const SNAP_WITHIN = 16;
/** A ring smaller than this both ways is drawn for a small piece. */
const SMALL = { w: 360, h: 220 };
const clamp = (value: number, low: number, high: number) => Math.max(low, Math.min(high, value));

export interface Drawn {
  /** The tree this stroke makes, or null while it makes none. */
  next: Tree | null;
  /** The line a scribble would rub out. */
  rub?: { line: number; joined: Joined | null };
  /** The space a box would make. */
  box?: { id: number; x: number; y: number; w: number; h: number };
  /** A ring too small to be a space of its own: what goes in it lies over the window. */
  over?: { x: number; y: number; w: number; h: number };
}

/** Halves, thirds, quarters and the other lines, for a hand that holds Shift. */
export function snapped(at: number, start: number, size: number, dir: Direction, lines: readonly PlacedLine[]): number {
  const marks = [1 / 4, 1 / 3, 1 / 2, 2 / 3, 3 / 4].map((share) => start + size * share)
    .concat(lines.filter((line) => line.split.dir === dir).map((line) => dir === "row" ? line.x : line.y));
  const best = marks.reduce((near, mark) => Math.abs(mark - at) < Math.abs(near - at) ? mark : near);
  return Math.abs(best - at) <= SNAP_WITHIN ? best : at;
}

/** How often a stroke crosses a line. */
function crossings(points: readonly Point[], line: PlacedLine): number {
  const row = line.split.dir === "row";
  const [across, along] = row ? [0, 1] as const : [1, 0] as const;
  const at = row ? line.x : line.y;
  const from = row ? line.y : line.x;
  let count = 0;
  for (let index = 1; index < points.length; index += 1) {
    const last = points[index - 1];
    const next = points[index];
    if ((last[across] < at) !== (next[across] < at) && last[along] > from - 8 && last[along] < from + line.length + 8) count += 1;
  }
  return count;
}

export function draw(tree: Tree, placed: Placed, started: PlacedSpace, points: readonly Point[], snap: boolean): Drawn {
  const stroke = readStroke(points);
  if (stroke.kind === "scribble") {
    const [best] = placed.lines.map((line) => ({ line, count: crossings(points, line) })).sort((a, b) => b.count - a.count);
    if (!best || best.count < 2) return { next: null };
    const joined = join(tree, best.line.split.id);
    return { next: joined?.tree ?? null, rub: { line: best.line.split.id, joined } };
  }
  if (stroke.kind === "box") {
    const over = stroke.closed
      ? { next: null, over: { x: Math.round(stroke.l), y: Math.round(stroke.t), w: Math.round(stroke.r - stroke.l), h: Math.round(stroke.b - stroke.t) } }
      : { next: null };
    if (stroke.closed && stroke.r - stroke.l < SMALL.w && stroke.b - stroke.t < SMALL.h) return over;
    if (!findSpace(tree, started.space.id)) return over;
    const made = carve(tree, started.space.id, started.w, started.h, {
      l: stroke.l - started.x, r: stroke.r - started.x, t: stroke.t - started.y, b: stroke.b - started.y,
    });
    return made
      ? { next: made.tree, box: { id: made.inner, x: started.x + made.x, y: started.y + made.y, w: made.w, h: made.h } }
      : over;
  }

  const dir = stroke.dir;
  const row = dir === "row";
  const start = (part: PlacedSpace) => row ? part.x : part.y;
  const size = (part: PlacedSpace) => row ? part.w : part.h;
  const hand = points[points.length - 1][row ? 0 : 1];
  const at = Math.round(snap ? snapped(hand, start(started), size(started), dir, placed.lines) : hand);
  const covers = (part: PlacedSpace) => {
    const low = row ? part.y : part.x;
    const length = row ? part.h : part.w;
    return (Math.min(low + length, row ? stroke.b : stroke.r) - Math.max(low, row ? stroke.t : stroke.l)) / length;
  };
  const fits = (part: PlacedSpace) => at - start(part) >= LEAST && start(part) + size(part) - at >= LEAST;
  // A long line also divides the other spaces it runs through.
  const others = placed.spaces.filter((part) => part.space.id !== started.space.id && fits(part) && covers(part) >= 0.6);
  let next = tree;
  for (const part of others) next = cut(next, part.space.id, dir, at - start(part), size(part));
  if (size(started) >= 2 * LEAST && (others.length === 0 || covers(started) >= 0.25)) {
    next = cut(next, started.space.id, dir, clamp(at - start(started), LEAST, size(started) - LEAST), size(started));
  }
  return { next: next === tree ? null : next };
}

/** The lines a drawing adds. */
export function newLines(before: Placed, next: Tree, w: number, h: number): PlacedLine[] {
  const known = new Set(before.lines.map((line) => line.split.id));
  return place(next, w, h).lines.filter((line) => !known.has(line.split.id));
}
