import { describe, expect, it } from "vitest";
import type { LayoutMotionStep } from "../../host";
import { eased, runner, turns, wander, type Sense } from "./timing";

const sense = (change: Partial<Sense> = {}): Sense => ({ since: 0, leaving: null, over: false, away: () => Infinity, pointer: [0, 0], scrolled: 0, ...change });
const step = (change: Partial<LayoutMotionStep>): LayoutMotionStep => ({ on: "show", change: { y: 10 }, time: 1, ease: "linear", ...change });

describe("how far a moving part is from its rest", () => {
  it("starts at the beginning and ends at the end, whatever the ease", () => {
    for (const ease of ["linear", "in", "out", "in_out", "spring"] as const) {
      expect(eased(ease, 0)).toBeCloseTo(0);
      expect(eased(ease, 1)).toBe(1);
      expect(eased(ease, 7)).toBe(1);
    }
  });

  it("gives each part its turn", () => {
    expect(turns(3, undefined)).toEqual([0, 1, 2]);
    expect(turns(3, "last")).toEqual([2, 1, 0]);
    expect(turns(3, "center")).toEqual([1, 0, 1]);
    expect([...turns(6, "random")].sort()).toEqual([0, 1, 2, 3, 4, 5]);
    expect(turns(0, "last")).toEqual([]);
  });

  it("comes from the change to rest, one part after another, and then is done", () => {
    const run = runner(step({ gap: 0.5 }), 2);
    expect(run.tick(sense({ since: 0.5 }), 0)).toBe(true);
    expect([run.share(0, "y"), run.share(1, "y")]).toEqual([0.5, 1]);
    expect(run.tick(sense({ since: 1.5 }), 0)).toBe(false);
    expect([run.share(0, "y"), run.share(1, "y")]).toEqual([0, 0]);
  });

  it("leaves to the other side, and fades as it came", () => {
    const run = runner(step({}), 1);
    run.tick(sense({ since: 9, leaving: 1 }), 0);
    expect(run.share(0, "y")).toBe(-1);
    expect(run.share(0, "opacity")).toBe(1);
    expect(run.leaves).toBe(1);
  });

  it("goes with the pointer over it, and back from where it is", () => {
    const run = runner(step({ on: "hover" }), 1);
    run.tick(sense({ over: true }), 0.1);
    run.tick(sense({ over: true }), 0.5);
    const half = run.share(0, "y");
    expect(half).toBeGreaterThan(0.4);
    expect(run.tick(sense(), 0.1)).toBe(true);
    expect(run.share(0, "y")).toBeLessThan(half);
    expect(run.tick(sense(), 5)).toBe(true);
    expect(run.share(0, "y")).toBe(0);
    expect(run.tick(sense(), 0.1)).toBe(false);
  });

  it("feels the pointer more the closer it is, and rests when it is gone", () => {
    const run = runner(step({ on: "near", reach: 100 }), 2);
    const near = sense({ away: (part) => part === 0 ? 0 : 200 });
    while (run.tick(near, 0.1));
    expect([run.share(0, "y"), run.share(1, "y")]).toEqual([1, 0]);
    while (run.tick(sense(), 0.1));
    expect(run.share(0, "y")).toBe(0);
  });

  it("follows the pointer sideways and upright, and the note as it scrolls", () => {
    const pointer = runner(step({ on: "pointer" }), 1);
    while (pointer.tick(sense({ pointer: [-1, 0.5] }), 0.1));
    expect([pointer.share(0, "x"), pointer.share(0, "y")]).toEqual([-1, 0.5]);
    const scrolled = runner(step({ on: "scroll", gap: 1 }), 2);
    while (scrolled.tick(sense({ scrolled: 0.5 }), 0.1));
    expect([scrolled.share(0, "y"), scrolled.share(1, "y")]).toEqual([1, 0]);
  });

  it("goes on for ever, there and back, from the start, or about", () => {
    const back = runner(step({ on: "always" }), 1);
    expect(back.tick(sense({ since: 0.5 }), 0)).toBe(true);
    expect(back.share(0, "y")).toBeCloseTo(1);
    const loop = runner(step({ on: "always", play: "loop" }), 1);
    loop.tick(sense({ since: 1.25 }), 0);
    expect(loop.share(0, "y")).toBeCloseTo(0.25);
    expect(wander(0, 5)).toBe(0);
    for (let at = 0; at < 40; at += 0.13) expect(Math.abs(wander(at, 5))).toBeLessThanOrEqual(1);
    // Nothing jumps from one beat to the next.
    expect(wander(2.999, 5)).toBeCloseTo(wander(3.001, 5), 1);
  });
});
