import { describe, expect, it } from "vitest";
import { startCanvasPan } from "./pan";

const pointer = (type: string, x: number, y: number) =>
  Object.assign(new MouseEvent(type, { clientX: x, clientY: y, button: 0, bubbles: true, cancelable: true }), { pointerId: 1, pointerType: "mouse" });

describe("dragging the canvas background", () => {
  it("scrolls the viewport until the button is let go", () => {
    const viewport = document.createElement("div");
    const background = viewport.appendChild(document.createElement("div"));
    document.body.append(viewport);
    viewport.addEventListener("pointerdown", (event) => startCanvasPan(viewport, event as PointerEvent));
    viewport.scrollLeft = 100;
    viewport.scrollTop = 100;
    background.dispatchEvent(pointer("pointerdown", 50, 50));
    window.dispatchEvent(pointer("pointermove", 30, 80));
    expect([viewport.scrollLeft, viewport.scrollTop]).toEqual([120, 70]);
    window.dispatchEvent(pointer("pointerup", 30, 80));
    window.dispatchEvent(pointer("pointermove", 0, 0));
    expect(viewport.scrollLeft).toBe(120);
    viewport.remove();
  });

  it("leaves a press on a card alone", () => {
    const viewport = document.createElement("div");
    const card = viewport.appendChild(document.createElement("div"));
    card.dataset.canvasNodeId = "item";
    const event = pointer("pointerdown", 0, 0);
    card.addEventListener("pointerdown", (next) => startCanvasPan(viewport, next as PointerEvent));
    card.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
  });
});
