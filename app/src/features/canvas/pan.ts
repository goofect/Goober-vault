// Dragging the canvas background scrolls it. Touch scrolls by itself.

export function startCanvasPan(viewport: HTMLElement, event: PointerEvent) {
  if (event.button !== 0 || event.pointerType === "touch") return;
  const target = event.target as Element;
  if (target.closest("[data-canvas-node-id], button, input, textarea, select, a, .spatial-canvas-minimap")) return;
  // A press on a scrollbar lands on the viewport past its content box.
  if (target === viewport && viewport.clientWidth > 0
    && (event.offsetX >= viewport.clientWidth || event.offsetY >= viewport.clientHeight)) return;
  event.preventDefault();
  viewport.focus({ preventScroll: true });
  const start = { x: event.clientX, y: event.clientY, left: viewport.scrollLeft, top: viewport.scrollTop };
  viewport.dataset.panning = "";
  const move = (next: PointerEvent) => {
    if (next.pointerId !== event.pointerId) return;
    viewport.scrollLeft = start.left - (next.clientX - start.x);
    viewport.scrollTop = start.top - (next.clientY - start.y);
  };
  const end = (next: PointerEvent) => {
    if (next.pointerId !== event.pointerId) return;
    delete viewport.dataset.panning;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", end);
    window.removeEventListener("pointercancel", end);
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", end);
  window.addEventListener("pointercancel", end);
}
