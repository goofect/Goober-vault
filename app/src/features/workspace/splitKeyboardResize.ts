const sashSelector = ".dv-sash";
const splitSelector = ".dv-split-view-container";

function isHorizontalSplit(sash: HTMLElement): boolean {
  return sash.closest(splitSelector)?.classList.contains("dv-horizontal") ?? false;
}

function updateValue(sash: HTMLElement) {
  const split = sash.closest<HTMLElement>(splitSelector);
  if (!split) return;

  const horizontal = split.classList.contains("dv-horizontal");
  const splitRect = split.getBoundingClientRect();
  const sashRect = sash.getBoundingClientRect();
  const extent = horizontal ? splitRect.width : splitRect.height;
  const position = horizontal
    ? sashRect.left + sashRect.width / 2 - splitRect.left
    : sashRect.top + sashRect.height / 2 - splitRect.top;
  const value = extent > 0 ? Math.round(position / extent * 100) : 50;
  sash.setAttribute("aria-valuenow", String(Math.max(0, Math.min(100, value))));
}

function addKeyboardResize(sash: HTMLElement, onResize: () => void): (event: KeyboardEvent) => void {
  const horizontal = isHorizontalSplit(sash);
  sash.setAttribute("role", "separator");
  sash.setAttribute("tabindex", "0");
  sash.setAttribute("aria-orientation", horizontal ? "vertical" : "horizontal");
  sash.setAttribute("aria-label", horizontal ? "Resize left and right panes" : "Resize top and bottom panes");
  sash.setAttribute("aria-valuemin", "0");
  sash.setAttribute("aria-valuemax", "100");
  updateValue(sash);

  return (event) => {
    const increaseKey = horizontal ? "ArrowRight" : "ArrowDown";
    const decreaseKey = horizontal ? "ArrowLeft" : "ArrowUp";
    if (event.key !== increaseKey && event.key !== decreaseKey) return;

    const document = sash.ownerDocument;
    const view = document.defaultView;
    if (!view) return;
    const step = Number.parseFloat(view.getComputedStyle(document.documentElement).getPropertyValue("--dock-resize-step"));
    if (!Number.isFinite(step) || step <= 0) return;

    event.preventDefault();
    const rect = sash.getBoundingClientRect();
    const start = horizontal ? rect.left + rect.width / 2 : rect.top + rect.height / 2;
    const delta = event.key === increaseKey ? step : -step;
    const pointer = (type: string, coordinate: number) => new view.MouseEvent(type, {
      bubbles: true,
      clientX: horizontal ? coordinate : 0,
      clientY: horizontal ? 0 : coordinate,
    });

    // Reuse Dockview's pointer path so its constraints and proportional sizing stay authoritative.
    sash.dispatchEvent(pointer("pointerdown", start));
    document.dispatchEvent(pointer("pointermove", start + delta));
    document.dispatchEvent(pointer("pointerup", start + delta));
    updateValue(sash);
    onResize();
  };
}

export function installSplitKeyboardResize(container: HTMLElement, onResize?: () => void): () => void {
  const handlers = new Map<HTMLElement, (event: KeyboardEvent) => void>();
  let resizing = false;
  const updateValues = () => {
    for (const sash of handlers.keys()) updateValue(sash);
  };
  const onPointerDown = (event: PointerEvent) => {
    const target = event.target;
    if (target instanceof Element && container.contains(target) && target.closest(sashSelector)) resizing = true;
  };
  const onPointerEnd = () => {
    updateValues();
    if (!resizing) return;
    resizing = false;
    onResize?.();
  };

  const sync = () => {
    for (const [sash, handler] of handlers) {
      if (container.contains(sash)) continue;
      sash.removeEventListener("keydown", handler);
      handlers.delete(sash);
    }

    for (const sash of container.querySelectorAll<HTMLElement>(sashSelector)) {
      if (!handlers.has(sash)) {
        const handler = addKeyboardResize(sash, updateValues);
        sash.addEventListener("keydown", handler);
        handlers.set(sash, handler);
      }
    }
    updateValues();
  };

  const mutationObserver = new MutationObserver(sync);
  mutationObserver.observe(container, { childList: true, subtree: true });
  const document = container.ownerDocument;
  const view = document.defaultView;
  container.addEventListener("pointerdown", onPointerDown);
  document.addEventListener("pointerup", onPointerEnd);
  document.addEventListener("pointercancel", onPointerEnd);
  view?.addEventListener("resize", updateValues);
  sync();

  return () => {
    mutationObserver.disconnect();
    container.removeEventListener("pointerdown", onPointerDown);
    document.removeEventListener("pointerup", onPointerEnd);
    document.removeEventListener("pointercancel", onPointerEnd);
    view?.removeEventListener("resize", updateValues);
    for (const [sash, handler] of handlers) sash.removeEventListener("keydown", handler);
    handlers.clear();
  };
}
