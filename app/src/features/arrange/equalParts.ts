// What a drawn line divided, made into equal parts or a grid instead (REQ-WRK-74).

import { divide, LEAST, place, remove, spacesOf, type Direction, type Tree } from "./arrangeTree";

export interface Cuts {
  /** The space that was divided, which still holds what it held. */
  keeps: number;
  /** The spaces that dividing it made. */
  made: readonly number[];
  dir: Direction;
}

export function equalParts(tree: Tree, size: { w: number; h: number }, { keeps, made, dir }: Cuts, count: number, grid: boolean): { tree: Tree; cuts: Cuts } | null {
  const whole = made.reduce(remove, tree);
  const part = place(whole, size.w, size.h).spaces.find(({ space }) => space.id === keeps);
  if (!part) return null;
  const known = new Set(spacesOf(whole).map(({ id }) => id));
  const fresh = (next: Tree) => spacesOf(next).filter(({ id }) => !known.has(id)).map(({ id }) => id);
  const other: Direction = dir === "row" ? "column" : "row";
  const [length, width] = dir === "row" ? [part.w, part.h] : [part.h, part.w];
  if (length < count * LEAST || (grid && width < 2 * LEAST)) return null;
  let next = divide(whole, keeps, dir, count, length);
  if (grid) for (const id of [keeps, ...fresh(next)]) next = divide(next, id, other, 2, width);
  return { tree: next, cuts: { keeps, made: fresh(next), dir } };
}
