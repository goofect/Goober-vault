// Where the actions and the panels stand: beside what they are about, and inside the window.

import type { JSX } from "solid-js";
import type { Float, PlacedSpace } from "./arrangeTree";

export const PANEL_WIDTH = 300;
const clamp = (value: number, low: number, high: number) => Math.max(low, Math.min(high, value));
const px = (value: number) => `${value}px`;

/** `boxOf` is where a piece is on the plan, and `picked` the pieces that are picked. */
export function createPlaces(size: () => { w: number; h: number }, boxOf: (piece: Float) => { x: number; y: number; w: number; h: number }, picked: () => readonly Float[]) {
  const panelPlace = (x: number, y: number, height: number) => {
    const top = clamp(y, 8, Math.max(8, size().h - height - 8));
    return { left: px(clamp(x, 8, Math.max(8, size().w - PANEL_WIDTH - 8))), top: px(top), "max-height": px(size().h - top - 8) };
  };
  /** Beside what is picked: inside the top of a space, and over a piece or under it. */
  const barPlace = (x: number, y: number) => ({ left: px(clamp(x, Math.min(200, size().w / 2), Math.max(size().w - 200, size().w / 2))), top: px(clamp(y, 8, Math.max(8, size().h - 64))) });
  const spaceBar = (part: PlacedSpace) => barPlace(part.x + part.w / 2, part.y + 14);
  const floatBar = (piece: Float) => {
    const box = boxOf(piece);
    return barPlace(box.x + box.w / 2, box.y >= 76 ? box.y - 70 : box.y + box.h + 14);
  };
  const several = () => picked().map((piece) => boxOf(piece));
  const severalBar = () => {
    const boxes = several();
    const top = Math.min(...boxes.map((box) => box.y));
    const left = Math.min(...boxes.map((box) => box.x));
    const right = Math.max(...boxes.map((box) => box.x + box.w));
    return barPlace((left + right) / 2, top >= 76 ? top - 70 : Math.max(...boxes.map((box) => box.y + box.h)) + 14);
  };
  /** A panel beside a piece, so that what is changed stays in sight. */
  const floatPanel = (piece: Float) => {
    const box = boxOf(piece);
    return panelPlace(box.x + box.w + 12 + PANEL_WIDTH > size().w ? box.x - PANEL_WIDTH - 12 : box.x + box.w + 12, box.y, 440);
  };
  /** A panel under its bar. */
  const underBar = (bar: { left: string; top: string }, height: number) =>
    panelPlace(Number.parseFloat(bar.left) - PANEL_WIDTH / 2, Number.parseFloat(bar.top) + 70, Math.min(height, size().h - Number.parseFloat(bar.top) - 86));
  /** Under the piece where there is room, or else over it. */
  const motionPlace = (box: { x: number; y: number; w: number; h: number }): JSX.CSSProperties => {
    const width = Math.min(640, size().w - 16);
    const left = px(clamp(box.x + box.w / 2, width / 2 + 8, size().w - width / 2 - 8));
    const below = box.y + box.h + 12;
    // The bar with the actions is over the piece, or under it where there is no room over it.
    const top = box.y < 76 ? below + 72 : below;
    return top + 220 < size().h || box.y < 300
      ? { left, top: px(Math.min(top, size().h - 200)), "max-height": px(size().h - Math.min(top, size().h - 200) - 8) }
      : { left, bottom: px(size().h - box.y + 84), "max-height": px(box.y - 92) };
  };
  return { panelPlace, barPlace, spaceBar, floatBar, several, severalBar, floatPanel, underBar, motionPlace };
}
