// How far each part of a moving piece is from its rest (REQ-WRK-71). Only numbers: nothing here
// knows about the page.

import type { LayoutMotionChange, LayoutMotionEase, LayoutMotionOrder, LayoutMotionStep } from "../../host";

/** A value from 0 to 1 that looks random and is always the same for the same number. */
export const chance = (seed: number) => {
  const value = Math.sin(seed * 127.1 + 311.7) * 43758.5453;
  return value - Math.floor(value);
};

const clamp = (value: number) => Math.max(0, Math.min(1, value));

export function eased(ease: LayoutMotionEase | undefined, share: number): number {
  const t = clamp(share);
  switch (ease) {
    case "linear": return t;
    case "in": return t ** 3;
    case "in_out": return t < 0.5 ? 4 * t ** 3 : 1 - (2 - 2 * t) ** 3 / 2;
    case "spring": return t === 1 ? 1 : 1 - Math.exp(-6.5 * t) * Math.cos(4.5 * Math.PI * t);
    default: return 1 - (1 - t) ** 3;
  }
}

/** When each of `count` parts has its turn, from 0. */
export function turns(count: number, order: LayoutMotionOrder | undefined): number[] {
  const parts = Array.from({ length: count }, (_, index) => index);
  if (order === "last") return parts.reverse();
  if (order === "center") return parts.map((index) => Math.abs(index - (count - 1) / 2));
  if (order === "random") {
    const shuffled = [...parts].sort((a, b) => chance(a + 1) - chance(b + 1));
    return parts.map((index) => shuffled.indexOf(index));
  }
  return parts;
}

/** What is known each frame about the person and the piece. */
export interface Sense {
  /** Seconds since the piece came on screen, or since these words took their place. */
  since: number;
  /** Seconds since these words began to leave, if they have. */
  leaving: number | null;
  over: boolean;
  /** How far the pointer is from the middle of a part, in pixels. Infinite where there is none. */
  away: (part: number) => number;
  /** Where the pointer is from the middle of the window, from -1 to 1 each way. */
  pointer: readonly [number, number];
  /** How much of the note is scrolled past, from 0 to 1. */
  scrolled: number;
}

type Key = keyof LayoutMotionChange;
/** These go the way the pointer goes, or the other way for words that leave. */
const SIDEWAYS = new Set<Key>(["x", "across", "turn", "turn_y", "slant"]);
const UPRIGHT = new Set<Key>(["y", "down", "turn_x"]);
/** Seconds in which most of the way to the pointer is made up. */
const FOLLOW = 0.09;

export interface Runner {
  /** Seconds that words need to leave by this step. */
  leaves: number;
  /** Takes it to this frame. True while there is more to come without anything new happening. */
  tick: (sense: Sense, passed: number) => boolean;
  /** How much of the change shows on a part, from 0 at rest. Some go past 1 or below 0. */
  share: (part: number, key: Key) => number;
}

/** One step, for so many parts. */
export function runner(step: LayoutMotionStep, count: number): Runner {
  const turn = turns(count, step.order);
  const last = Math.max(0, ...turn);
  const [time, wait, gap] = [step.time ?? 0.5, step.wait ?? 0, step.gap ?? 0];
  const shares: number[] = Array(count).fill(step.on === "show" ? 1 : 0);
  const plain = (part: number) => shares[part]!;

  if (step.on === "show") {
    let sign = 1;
    return {
      leaves: last * gap + time,
      tick: ({ since, leaving }) => {
        const gone = leaving !== null;
        sign = gone ? -1 : 1;
        const at = gone ? leaving : since - wait;
        for (let part = 0; part < count; part++) {
          const done = eased(step.ease, (at - turn[part]! * gap) / time);
          shares[part] = gone ? done : 1 - done;
        }
        return at < last * gap + time;
      },
      // What came from below leaves to above.
      share: (part, key) => shares[part]! * (SIDEWAYS.has(key) || UPRIGHT.has(key) ? sign : 1),
    };
  }
  if (step.on === "hover") {
    const along: number[] = Array(count).fill(0);
    let was = false;
    let changed = 0;
    return {
      leaves: 0,
      tick: ({ over }, passed) => {
        if (over !== was) { was = over; changed = 0; } else changed += passed;
        let busy = false;
        for (let part = 0; part < count; part++) {
          const to = over ? 1 : 0;
          if (along[part] === to) continue;
          busy = true;
          if (changed < (over ? wait : 0) + turn[part]! * gap) continue;
          along[part] = over ? Math.min(1, along[part]! + passed / time) : Math.max(0, along[part]! - passed / time);
          shares[part] = eased(step.ease, along[part]!);
        }
        return busy;
      },
      share: plain,
    };
  }
  if (step.on === "always") {
    const phases: number[] = Array(count).fill(0);
    return {
      leaves: 0,
      tick: ({ since }) => {
        for (let part = 0; part < count; part++) {
          const phase = Math.max(0, (since - wait - turn[part]! * gap) / time);
          phases[part] = phase;
          shares[part] = step.play === "loop" ? eased(step.ease ?? "linear", phase % 1) : (1 - Math.cos(2 * Math.PI * phase)) / 2;
        }
        return true;
      },
      share: (part, key) => step.play === "wander" ? wander(phases[part]!, part * 31 + key.length * 7 + key.charCodeAt(0)) : plain(part),
    };
  }
  /** Follows something that jumps, smoothly. */
  const toward = (value: number, to: number, passed: number) => {
    const next = value + (to - value) * (1 - Math.exp(-passed / FOLLOW));
    return Math.abs(to - next) < 0.001 ? to : next;
  };
  if (step.on === "pointer") {
    const at = [0, 0];
    return {
      leaves: 0,
      tick: ({ pointer }, passed) => {
        at[0] = toward(at[0]!, pointer[0], passed);
        at[1] = toward(at[1]!, pointer[1], passed);
        return at[0] !== pointer[0] || at[1] !== pointer[1];
      },
      share: (_part, key) => SIDEWAYS.has(key) ? at[0]! : UPRIGHT.has(key) ? at[1]! : Math.min(1, Math.hypot(at[0]!, at[1]!)),
    };
  }
  return {
    leaves: 0,
    tick: ({ away, scrolled }, passed) => {
      let busy = false;
      for (let part = 0; part < count; part++) {
        // `gap` is then how much later on the way each next part starts.
        const to = step.on === "near"
          ? eased("in_out", 1 - away(part) / (step.reach ?? 120))
          : eased(step.ease ?? "linear", scrolled * (1 + gap * last) - gap * turn[part]!);
        shares[part] = toward(shares[part]!, to, passed);
        if (shares[part] !== to) busy = true;
      }
      return busy;
    },
    share: plain,
  };
}

/** A smooth way around 0 that never comes back the same, from -1 to 1. */
export function wander(at: number, seed: number): number {
  const step = Math.floor(at);
  const share = at - step;
  const [from, to] = [chance(seed + step) * 2 - 1, chance(seed + step + 1) * 2 - 1];
  // It starts at rest, so that nothing jumps when it begins.
  return ((step === 0 ? 0 : from) * (1 - share) ** 2 * (1 + 2 * share)) + to * share ** 2 * (3 - 2 * share);
}
