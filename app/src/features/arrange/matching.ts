// Which pieces are closest in shape to a box that was drawn (REQ-WRK-74).

import type { Piece } from "./contents";

/** About how large a piece is where it is at home, for those that take whatever space they get. */
const AT_HOME: Readonly<Record<string, readonly [number, number]>> = {
  editor: [680, 640],
  canvas: [640, 480],
  table: [640, 360],
  board: [640, 400],
  file_tree: [260, 520],
  outline: [260, 400],
  search: [300, 440],
  tags: [260, 240],
  links: [320, 260],
  relations: [320, 260],
  record: [300, 340],
  diagnostics: [480, 180],
  trash: [320, 320],
};

/** How far apart two shapes are: twice as wide counts as much as half as wide. */
const apart = (width: number, height: number, [w, h]: readonly [number, number]) => Math.abs(Math.log(width / w)) + Math.abs(Math.log(height / h));

/** The closest pieces, the closest first. Two that are as close stay in their own order. */
export function closest(width: number, height: number, pieces: readonly Piece[], count: number): Piece[] {
  const size = (piece: Piece) => piece.size ? [piece.size.width, piece.size.height] as const : AT_HOME[String(piece.panel.kind)] ?? [320, 360] as const;
  return pieces.map((piece) => ({ piece, far: apart(Math.max(1, width), Math.max(1, height), size(piece)) }))
    .sort((a, b) => a.far - b.far).slice(0, count).map(({ piece }) => piece);
}
