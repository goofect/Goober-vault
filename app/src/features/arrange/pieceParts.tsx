// Small questions about what a space or a piece holds.

import type { LayoutLine, LayoutOrnament } from "../../host";
import { LinePiece, OrnamentPiece, PicturePiece } from "../workspace/Pieces";
import type { Float, Item, Space } from "./arrangeTree";
import { labelOf, titleOf } from "./contents";

/** A piece that is only a picture, a line or a shape shows as itself before the window has it. */
export function drawn({ items: [item, more] }: Float) {
  if (!item || more) return null;
  const { kind, image, fit, line, ornament, color } = item.panel;
  if (kind === "line") return <LinePiece line={line as LayoutLine | undefined} />;
  if (kind === "ornament") return <OrnamentPiece ornament={ornament as LayoutOrnament} color={color as string | undefined} />;
  return kind === "picture" && image ? <PicturePiece image={String(image)} cover={fit === "cover"} /> : null;
}

export const WORDS = new Set(["heading", "text", "label"]);
/** The first thing in a space that can move. */
export const movesIn = (what: { items: readonly Item[] }) => what.items.find(({ panel }) => WORDS.has(String(panel.kind)) || ["picture", "line", "ornament"].includes(String(panel.kind)));
export const holds = (what: { items: readonly Item[] }) => what.items.length > 0;

export function joinedMessage(gone: Space, into: Space): string {
  if (gone.items.length === 0 || into.items.length === 0) return "Rubbed out.";
  return `${gone.items.map(labelOf).join(" + ")} joined ${titleOf(into)} as ${gone.items.length === 1 ? "a tab" : "tabs"}.`;
}
