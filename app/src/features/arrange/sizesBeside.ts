// The sizes on both sides of the line in hand, in pixels and as a share of the window.

import type { PlacedLine, PlacedSpace } from "./arrangeTree";

export interface Tag { text: string; x: number; y: number; shift: string }

/** `spaces` are the ones that stand beside the line now. Without them, the line's own two sides are told. */
export function sizesBeside(line: PlacedLine, spaces: readonly PlacedSpace[], size: { w: number; h: number }): Tag[] {
  const row = line.split.dir === "row";
  const middle = line.length / 2;
  const beside = (offset: number, otherwise: number) => {
    const [x, y] = row ? [line.x + offset, line.y + middle] : [line.x + middle, line.y + offset];
    const part = spaces.find((each) => x >= each.x && x < each.x + each.w && y >= each.y && y < each.y + each.h);
    const length = (row ? part?.w : part?.h) ?? otherwise;
    return `${length} (${Math.round(100 * length / (row ? size.w : size.h))}%)`;
  };
  const [near, far] = [beside(-1, line.a), beside(1, line.b)];
  return row
    ? [{ text: near, x: line.x - 12, y: line.y + middle, shift: "-100% -50%" }, { text: far, x: line.x + 12, y: line.y + middle, shift: "0 -50%" }]
    : [{ text: near, x: line.x + middle, y: line.y - 10, shift: "-50% -100%" }, { text: far, x: line.x + middle, y: line.y + 10, shift: "-50% 0" }];
}
