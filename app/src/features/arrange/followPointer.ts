// Follows the pointer from a press until it lets go, and tells a drag from a tap.

import type { Point } from "./stroke";

export function followPointer(board: () => HTMLElement, enabled: () => boolean, done: () => void) {
  let release: (() => void) | undefined;
  const point = (event: PointerEvent): Point => {
    const box = board().getBoundingClientRect();
    return [event.clientX - box.left, event.clientY - box.top];
  };
  /** A drag begins once the pointer has moved by `least`. */
  const hold = (event: PointerEvent, least: number, move: (at: Point, event: PointerEvent) => void, drop: () => void, tap: () => void) => {
    if (event.button !== 0 || !enabled()) return;
    event.stopPropagation();
    release?.();
    const from = point(event);
    let moved = false;
    const onMove = (next: PointerEvent) => {
      const at = point(next);
      if (!moved && Math.hypot(at[0] - from[0], at[1] - from[1]) < least) return;
      moved = true;
      move(at, next);
    };
    const end = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", cancel);
      release = undefined;
    };
    const onUp = () => {
      end();
      if (moved) drop();
      else tap();
      done();
    };
    const cancel = () => {
      end();
      done();
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", cancel);
    release = cancel;
  };
  return { point, hold, cancel: () => release?.() };
}
