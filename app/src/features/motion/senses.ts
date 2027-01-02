// What moving pieces feel (REQ-WRK-71): one clock for all of them, where the pointer is, and how far
// the note is scrolled. Nothing runs while no piece has anything to do.

type Tick = (passed: number) => boolean;
const running = new Set<Tick>();
let frame = 0;
let last = 0;

function beat(now: number) {
  // After a pause, such as another window in front, it goes on from where it was.
  const passed = Math.min(0.1, (now - last) / 1000);
  last = now;
  for (const tick of [...running]) if (!tick(passed)) running.delete(tick);
  frame = running.size ? requestAnimationFrame(beat) : 0;
}

/** Calls this every frame until it says that it is done. */
export function wake(tick: Tick): void {
  running.add(tick);
  if (frame) return;
  last = performance.now();
  frame = requestAnimationFrame(beat);
}
export const rest = (tick: Tick): void => void running.delete(tick);

let pointer: readonly [number, number] | null = null;
let scrolled = 0;
export const pointerAt = () => pointer;
export const scrolledBy = () => scrolled;

const felt = new Set<() => void>();
const tell = () => felt.forEach((each) => each());
const moved = (event: PointerEvent) => { pointer = [event.clientX, event.clientY]; tell(); };
const left = () => { pointer = null; tell(); };
const turned = (event: Event) => {
  const from = event.target;
  if (!(from instanceof HTMLElement) || !from.closest("[data-panel-kind='editor']")) return;
  const room = from.scrollHeight - from.clientHeight;
  // A wide table in the note scrolls too, and is not the note.
  if (room <= 0 || from.clientHeight < innerHeight / 4) return;
  scrolled = Math.max(0, Math.min(1, from.scrollTop / room));
  tell();
};

/** Calls this when the pointer moves or the note scrolls. Returns what stops it. */
export function feel(changed: () => void): () => void {
  if (!felt.size) {
    addEventListener("pointermove", moved, { passive: true, capture: true });
    document.documentElement.addEventListener("pointerleave", left);
    addEventListener("scroll", turned, { passive: true, capture: true });
  }
  felt.add(changed);
  return () => {
    felt.delete(changed);
    if (felt.size) return;
    removeEventListener("pointermove", moved, { capture: true });
    document.documentElement.removeEventListener("pointerleave", left);
    removeEventListener("scroll", turned, { capture: true });
  };
}
