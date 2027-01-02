// A still copy of the window, as the Layout editor takes, cannot move by itself. Each moving piece
// says here how to draw it again in such a copy.

export const MOVING = "data-moving";
/** Draws a piece again in an element, and returns what takes it away. */
export const live = new WeakMap<Element, (into: HTMLElement) => () => void>();
