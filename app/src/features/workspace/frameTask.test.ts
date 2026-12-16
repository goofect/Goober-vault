import { afterEach, describe, expect, it, vi } from "vitest";
import { frameTask } from "./frameTask";

describe("frameTask", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("runs once per frame however often it is scheduled, and not synchronously", () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => frames.push(callback));
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const task = vi.fn();
    const frame = frameTask(task);
    frame.schedule();
    frame.schedule();
    expect(task).not.toHaveBeenCalled();
    expect(frames).toHaveLength(1);
    frames[0]!(0);
    expect(task).toHaveBeenCalledOnce();
    frame.schedule();
    expect(frames).toHaveLength(2);
  });

  it("drops a pending run when cancelled", () => {
    vi.stubGlobal("requestAnimationFrame", vi.fn(() => 7));
    const cancel = vi.fn();
    vi.stubGlobal("cancelAnimationFrame", cancel);
    const frame = frameTask(vi.fn());
    frame.schedule();
    frame.cancel();
    expect(cancel).toHaveBeenCalledWith(7);
  });
});
