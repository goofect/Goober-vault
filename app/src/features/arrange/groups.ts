// What can be done with several floating pieces at once (REQ-WRK-48): groups, lining them up, spacing
// them out, their order, and copies of them. Places are in pixels of the workbench.

import { createSignal } from "solid-js";
import { newFloat, newItem, placeFrom, rectOf, type Float, type Rect } from "./arrangeTree";

export interface Size { w: number; h: number }
export type Align = "left" | "centre" | "right" | "top" | "middle" | "bottom";
export type Order = "front" | "forward" | "backward" | "back";

/** How far a copy lies from what it is a copy of. */
const OFFSET = 16;

/** The piece and every other in its group. */
export function unitOf(floats: readonly Float[], id: number): number[] {
  const group = floats.find((piece) => piece.id === id)?.place.group;
  return group === undefined ? [id] : floats.filter((piece) => piece.place.group === group).map((piece) => piece.id);
}

/** The picked pieces as the things that move: a group is one, and so is a piece on its own. */
export function unitsOf(floats: readonly Float[], picked: ReadonlySet<number>): number[][] {
  const units = new Map<string, number[]>();
  for (const { id, place } of floats) {
    if (!picked.has(id)) continue;
    const key = place.group === undefined ? `piece ${id}` : `group ${place.group}`;
    units.set(key, [...units.get(key) ?? [], id]);
  }
  return [...units.values()];
}

export function boundsOf(rects: readonly Rect[]): Rect {
  const left = Math.min(...rects.map((rect) => rect.left));
  const top = Math.min(...rects.map((rect) => rect.top));
  return {
    left, top,
    width: Math.max(...rects.map((rect) => rect.left + rect.width)) - left,
    height: Math.max(...rects.map((rect) => rect.top + rect.height)) - top,
  };
}

/** Puts pieces where `rects` says, each held to the corner nearest to it. */
export function placed(floats: readonly Float[], rects: ReadonlyMap<number, Rect>, { w, h }: Size): Float[] {
  return floats.map((piece) => {
    const rect = rects.get(piece.id);
    return rect ? { ...piece, place: { ...piece.place, ...placeFrom(rect, w, h, piece.place.bare ?? false) } } : piece;
  });
}

const rectsOf = (floats: readonly Float[], ids: readonly number[], { w, h }: Size) =>
  ids.map((id) => rectOf(floats.find((piece) => piece.id === id)!.place, w, h));

/** Moves each unit by what `by` says for its bounds, keeping the pieces of a group as they are to each other. */
function shift(floats: readonly Float[], units: readonly number[][], size: Size, by: (box: Rect, index: number) => { x?: number; y?: number }): Float[] {
  const moved = new Map<number, Rect>();
  units.forEach((unit, index) => {
    const rects = rectsOf(floats, unit, size);
    const { x = 0, y = 0 } = by(boundsOf(rects), index);
    if (x || y) unit.forEach((id, at) => moved.set(id, { ...rects[at], left: rects[at].left + x, top: rects[at].top + y }));
  });
  return moved.size ? placed(floats, moved, size) : [...floats];
}

/** Lines up what is picked along one side or middle. One thing alone is lined up with the window. */
export function align(floats: readonly Float[], picked: ReadonlySet<number>, size: Size, how: Align): Float[] {
  const units = unitsOf(floats, picked);
  if (!units.length) return [...floats];
  const to = units.length === 1
    ? { left: 0, top: 0, width: size.w, height: size.h }
    : boundsOf(units.map((unit) => boundsOf(rectsOf(floats, unit, size))));
  return shift(floats, units, size, (box) => {
    if (how === "left") return { x: to.left - box.left };
    if (how === "right") return { x: to.left + to.width - box.left - box.width };
    if (how === "centre") return { x: to.left + (to.width - box.width) / 2 - box.left };
    if (how === "top") return { y: to.top - box.top };
    if (how === "bottom") return { y: to.top + to.height - box.top - box.height };
    return { y: to.top + (to.height - box.height) / 2 - box.top };
  });
}

/** Leaves the first and the last where they are, and puts equal gaps between all of them. */
export function spaceOut(floats: readonly Float[], picked: ReadonlySet<number>, size: Size, along: "across" | "down"): Float[] {
  const [start, length] = along === "across" ? ["left", "width"] as const : ["top", "height"] as const;
  const units = unitsOf(floats, picked)
    .map((unit) => ({ unit, box: boundsOf(rectsOf(floats, unit, size)) }))
    .sort((a, b) => a.box[start] - b.box[start]);
  if (units.length < 3) return [...floats];
  const all = boundsOf(units.map(({ box }) => box));
  const gap = (all[length] - units.reduce((sum, { box }) => sum + box[length], 0)) / (units.length - 1);
  const starts = units.reduce<number[]>((at, _unit, index) => [...at, index ? at[index - 1] + units[index - 1].box[length] + gap : all[start]], []);
  return shift(floats, units.map(({ unit }) => unit), size, (box, index) => along === "across" ? { x: starts[index] - box.left } : { y: starts[index] - box.top });
}

/** The pieces are listed from the one underneath to the one on top. */
export function reorder(floats: readonly Float[], picked: ReadonlySet<number>, to: Order): Float[] {
  const has = (piece: Float) => picked.has(piece.id);
  if (to === "front") return [...floats.filter((piece) => !has(piece)), ...floats.filter(has)];
  if (to === "back") return [...floats.filter(has), ...floats.filter((piece) => !has(piece))];
  const next = [...floats];
  const step = to === "forward" ? 1 : -1;
  for (let at = step > 0 ? next.length - 2 : 1; at >= 0 && at < next.length; at -= step) {
    if (has(next[at]) && !has(next[at + step])) [next[at], next[at + step]] = [next[at + step], next[at]];
  }
  return next;
}

const nextGroup = (floats: readonly Float[]) => Math.max(0, ...floats.map((piece) => piece.place.group ?? 0)) + 1;

const inGroup = (piece: Float, group: number | undefined): Float => {
  const { group: _group, ...place } = piece.place;
  return { ...piece, place: group === undefined ? place : { ...place, group } };
};

export function group(floats: readonly Float[], picked: ReadonlySet<number>): Float[] {
  const number = nextGroup(floats);
  return tidy(floats.map((piece) => picked.has(piece.id) ? inGroup(piece, number) : piece));
}

export function ungroup(floats: readonly Float[], picked: ReadonlySet<number>): Float[] {
  return tidy(floats.map((piece) => picked.has(piece.id) ? inGroup(piece, undefined) : piece));
}

/** A group of one piece is no group. */
export function tidy(floats: readonly Float[]): Float[] {
  const count = new Map<number, number>();
  for (const { place } of floats) if (place.group !== undefined) count.set(place.group, (count.get(place.group) ?? 0) + 1);
  return floats.map((piece) => piece.place.group !== undefined && count.get(piece.place.group) === 1 ? inGroup(piece, undefined) : piece);
}

/** New pieces like `source`, a little down and to the right. Groups among them stay groups of their own. */
export function copies(floats: readonly Float[], source: readonly Float[], size: Size): Float[] {
  let number = nextGroup(floats);
  const groups = new Map<number, number>();
  return tidy(source.map((piece) => {
    const rect = rectOf(piece.place, size.w, size.h);
    const items = piece.items.map((item) => {
      const { id: _id, ...panel } = item.panel;
      return newItem(panel);
    });
    const at = placeFrom({ ...rect, left: Math.min(rect.left + OFFSET, size.w - rect.width), top: Math.min(rect.top + OFFSET, size.h - rect.height) }, size.w, size.h, piece.place.bare ?? false);
    const was = piece.place.group;
    if (was !== undefined && !groups.has(was)) groups.set(was, number++);
    return inGroup({ ...newFloat(items, at), ...(piece.look ? { look: piece.look } : {}) }, was === undefined ? undefined : groups.get(was));
  }));
}

/** What Copy holds, until the app closes. It can be pasted into another layout. */
export const [copied, setCopied] = createSignal<readonly Float[]>([]);

/** The pieces that do not move: a locked one, and every other in its group. */
export function heldStill(floats: readonly Float[]): ReadonlySet<number> {
  const groups = new Set(floats.flatMap(({ place }) => place.locked && place.group !== undefined ? [place.group] : []));
  return new Set(floats.filter(({ place }) => place.locked || (place.group !== undefined && groups.has(place.group))).map((piece) => piece.id));
}

/** Locks or hides pieces, or takes that off them. */
export function flagged(floats: readonly Float[], picked: ReadonlySet<number>, flag: "locked" | "hidden", on: boolean): Float[] {
  return floats.map((piece) => {
    if (!picked.has(piece.id)) return piece;
    const { [flag]: _before, ...place } = piece.place;
    return { ...piece, place: on ? { ...place, [flag]: true } : place };
  });
}
