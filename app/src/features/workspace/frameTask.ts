/** Runs `task` at most once per animation frame. A ResizeObserver callback that lays out the
 *  element it observes must not do so synchronously: the browser reports "ResizeObserver loop
 *  completed with undelivered notifications" when a callback resizes something observed at the
 *  same depth or shallower. Deferring to the next frame breaks that loop and still runs before
 *  the next paint. */
export function frameTask(task: () => void): { schedule: () => void; cancel: () => void } {
  let frame: number | undefined;
  return {
    schedule() {
      if (frame !== undefined) return;
      if (typeof requestAnimationFrame === "undefined") {
        task();
        return;
      }
      frame = requestAnimationFrame(() => {
        frame = undefined;
        task();
      });
    },
    cancel() {
      if (frame !== undefined && typeof cancelAnimationFrame !== "undefined") cancelAnimationFrame(frame);
      frame = undefined;
    },
  };
}
