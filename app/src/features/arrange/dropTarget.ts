// Where a piece that is dragged would go (REQ-WRK-26): along a whole side of the window, beside another
// piece, or onto it.

import type { Component } from "solid-js";
import { ToBottomIcon, ToLeftIcon, ToRightIcon, ToTopIcon } from "../icons";
import type { PlacedSpace, Space, WindowSide } from "./arrangeTree";
import type { Point } from "./stroke";

export type Target = { beside: number | null; side: WindowSide } | { onto: number };

export const SIDES: readonly { side: WindowSide; label: string; icon: Component<{ "aria-hidden"?: "true" }>; whole: string; beside: string }[] = [
  { side: "left", label: "Left", icon: ToLeftIcon, whole: "on the left", beside: "left of" },
  { side: "right", label: "Right", icon: ToRightIcon, whole: "on the right", beside: "right of" },
  { side: "top", label: "Top", icon: ToTopIcon, whole: "along the top", beside: "above" },
  { side: "bottom", label: "Bottom", icon: ToBottomIcon, whole: "along the bottom", beside: "below" },
];

/** This close to the edge of the window, a piece goes along that whole side. */
const RIM = 32;
/** Within this share of a space from one of its sides, a piece goes beside it, and otherwise onto it. */
const SIDE_SHARE = 0.28;

export const isEmpty = (part: Space) => part.items.length === 0 && !part.unknown;

const nearest = (to: readonly (readonly [WindowSide, number])[]) => to.reduce((near, each) => each[1] < near[1] ? each : near);

/** `spaces` are where they were when the drag began, so that the preview of the drop never moves the
 *  place being pointed at. `own` is the space in the hand. */
export function dropTarget([x, y]: Point, own: number | null, spaces: readonly PlacedSpace[], { w, h }: { w: number; h: number }): Target | null {
  const rim = nearest([["left", x], ["right", w - x], ["top", y], ["bottom", h - y]]);
  if (rim[1] < RIM) return { beside: null, side: rim[0] };
  const over = spaces.find((part) => x >= part.x && x < part.x + part.w && y >= part.y && y < part.y + part.h);
  if (!over || over.space.id === own) return null;
  const across = (x - over.x) / over.w;
  const down = (y - over.y) / over.h;
  const side = nearest([["left", across], ["right", 1 - across], ["top", down], ["bottom", 1 - down]]);
  return side[1] < SIDE_SHARE && !isEmpty(over.space) ? { beside: over.space.id, side: side[0] } : { onto: over.space.id };
}
