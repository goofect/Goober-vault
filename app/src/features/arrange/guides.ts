// Guides that show when a hand is close to a half, a third, a line-up or an equal gap (REQ-WRK-74).
// They only show. The hand goes where it goes, unless Shift is held.

import type { Direction, Rect } from "./arrangeTree";

/** A guide shows this close to where the hand is. */
const NEAR = 6;

export interface Guide {
  /** `row` is an upright guide, as a line between spaces side by side is. */
  dir: Direction;
  at: number;
  from: number;
  to: number;
  label?: string;
}

const SHARES: ReadonlyArray<readonly [number, string]> = [[1 / 4, "A quarter"], [1 / 3, "A third"], [1 / 2, "Half"], [2 / 3, "Two thirds"], [3 / 4, "Three quarters"]];

/** The share of a space that a line is close to. */
export function shareNear(at: number, start: number, size: number): { at: number; label: string } | null {
  const near = SHARES.map(([share, label]) => ({ at: start + size * share, label })).find((mark) => Math.abs(mark.at - at) <= NEAR);
  return near ?? null;
}

interface Span { start: number; end: number; low: number; high: number }
const across = (rect: Rect): Span => ({ start: rect.left, end: rect.left + rect.width, low: rect.top, high: rect.top + rect.height });
const down = (rect: Rect): Span => ({ start: rect.top, end: rect.top + rect.height, low: rect.left, high: rect.left + rect.width });

/** The best guide one way, and how far the piece is from it. */
function along(dir: Direction, own: Span, others: readonly Span[], window: number, breadth: number): { by: number; guide: Guide } | null {
  const middle = (span: Span) => (span.start + span.end) / 2;
  const found: { by: number; guide: Guide }[] = [];
  const add = (by: number, at: number, from: number, to: number, label?: string) => {
    if (Math.abs(by) <= NEAR) found.push({ by, guide: { dir, at, from, to, label } });
  };
  add(window / 2 - middle(own), window / 2, 0, breadth, "Middle");
  for (const other of others) {
    const [from, to] = [Math.min(own.low, other.low), Math.max(own.high, other.high)];
    for (const mark of [other.start, other.end]) {
      add(mark - own.start, mark, from, to);
      add(mark - own.end, mark, from, to);
    }
    add(middle(other) - middle(own), middle(other), from, to);
  }
  // Between the nearest two beside it, with as much room on either side.
  const beside = others.filter((other) => other.low < own.high && other.high > own.low);
  const before = beside.filter((other) => other.end <= own.start + NEAR).sort((a, b) => b.end - a.end)[0];
  const after = beside.filter((other) => other.start >= own.end - NEAR).sort((a, b) => a.start - b.start)[0];
  if (before && after) {
    const at = (before.end + after.start) / 2;
    add(at - middle(own), at, Math.min(own.low, before.low, after.low), Math.max(own.high, before.high, after.high), "Equal gaps");
  }
  return found.sort((a, b) => Math.abs(a.by) - Math.abs(b.by))[0] ?? null;
}

/** What a piece is close to lining up with, and how far it would go to do so. */
export function lineUps(own: Rect, others: readonly Rect[], window: { w: number; h: number }): { guides: Guide[]; dx: number; dy: number } {
  const x = along("row", across(own), others.map(across), window.w, window.h);
  const y = along("column", down(own), others.map(down), window.h, window.w);
  return { guides: [x, y].flatMap((each) => each ? [each.guide] : []), dx: x?.by ?? 0, dy: y?.by ?? 0 };
}
