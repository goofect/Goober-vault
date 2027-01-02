// A motion said in plain words, for the Layout editor (REQ-WRK-71): "When it appears, its letters come
// up and fade in, quickly." Each part of the sentence is a thing to press.

import type { LayoutMotionChange, LayoutMotionStep, LayoutMotionWhen } from "../../host";

export const WHEN: ReadonlyArray<{ on: LayoutMotionWhen; says: string }> = [
  { on: "show", says: "When it appears" },
  { on: "hover", says: "While the pointer is on it" },
  { on: "near", says: "Where the pointer comes near" },
  { on: "pointer", says: "As the pointer moves" },
  { on: "scroll", says: "As the note scrolls" },
  { on: "always", says: "All the time" },
];

export type Kind = "along" | "move" | "turn" | "size" | "opacity" | "blur" | "weight" | "slant" | "color" | "mark" | "scramble" | "count";
type Key = keyof LayoutMotionChange;

/** What can change, the numbers it is made of, and what it starts with when it is added. */
export const KINDS: ReadonlyArray<{ kind: Kind; label: string; keys: readonly Key[]; start: (on: LayoutMotionWhen) => LayoutMotionChange; words?: boolean; path?: boolean }> = [
  { kind: "along", label: "Along the path", keys: ["along"], start: () => ({ along: 100 }), path: true },
  { kind: "move", label: "Move", keys: ["x", "y", "across", "down"], start: (on) => on === "pointer" ? { x: 20, y: 20 } : { y: on === "show" ? 20 : -10 } },
  { kind: "turn", label: "Turn", keys: ["turn", "turn_x", "turn_y"], start: () => ({ turn: 15 }) },
  { kind: "size", label: "Size", keys: ["size"], start: (on) => ({ size: on === "show" ? 0.6 : 1.2 }) },
  { kind: "opacity", label: "Fade", keys: ["opacity"], start: (on) => ({ opacity: on === "show" ? 0 : 0.4 }) },
  { kind: "blur", label: "Blur", keys: ["blur"], start: () => ({ blur: 8 }) },
  { kind: "color", label: "Color", keys: ["color"], start: () => ({ color: "#e5484d" }), words: true },
  { kind: "weight", label: "Weight", keys: ["weight"], start: () => ({ weight: 300 }), words: true },
  { kind: "slant", label: "Lean", keys: ["slant"], start: () => ({ slant: 12 }) },
  { kind: "mark", label: "Underline", keys: ["mark"], start: (on) => ({ mark: on === "show" ? 0 : 1 }), words: true },
  { kind: "scramble", label: "Mixed letters", keys: ["scramble"], start: () => ({ scramble: 1 }), words: true },
  { kind: "count", label: "Count", keys: ["count"], start: () => ({ count: 0 }), words: true },
];

export const uses = (change: LayoutMotionChange, kind: Kind) => KINDS.find((each) => each.kind === kind)!.keys.some((key) => change[key] !== undefined);

const list = (words: readonly string[]) => words.length < 2 ? words.join("") : `${words.slice(0, -1).join(", ")} and ${words.at(-1)}`;

/** What a step does, as a verb after "it" or "its letters". */
export function verb(step: LayoutMotionStep, kind: Kind, many: boolean): string {
  const { change, on } = step;
  const comes = on === "show";
  const s = many ? "" : "s";
  // What comes in goes from the change to its rest, so it is the other way round.
  const sign = comes ? -1 : 1;
  const way = (value: number, more: string, less: string) => value * sign > 0 ? more : less;
  switch (kind) {
    case "along": return `go${many ? "" : "es"} along the path`;
    case "move": {
      if (on === "pointer") return `follow${s} it`;
      if (on === "always" && step.play === "wander") return `drift${s} about`;
      const up = (change.y ?? 0) || (change.down ?? 0);
      const side = (change.x ?? 0) || (change.across ?? 0);
      return `move${s} ${list([up && way(up, "down", "up"), side && way(side, "right", "left")].filter((each): each is string => Boolean(each))) || "nowhere"}`;
    }
    case "turn": return change.turn_x ? `tip${s} over` : change.turn_y ? `swing${s} round` : `turn${s}`;
    case "size": return way((change.size ?? 1) - 1, `grow${s}`, `shrink${s}`);
    case "opacity": return comes ? `fade${s} in` : `fade${s}`;
    case "blur": return comes ? `come${s} into focus` : `blur${s}`;
    case "weight": return `change${s} weight`;
    case "slant": return `lean${s}`;
    case "color": return `change${s} color`;
    case "mark": return many ? "get a mark" : "gets a mark";
    case "scramble": return comes ? `find${s} the right letters` : `mix${many ? "" : "es"} up`;
    case "count": return `count${s}`;
  }
}

/** How long a step takes, said without a number. */
export const pace = ({ time = 0.5 }: LayoutMotionStep) => time < 0.25 ? "very quickly" : time < 0.9 ? "quickly" : time < 2 ? "calmly" : "slowly";

/** The step with one kind of change added as it starts, set to this, or taken out. */
export function withChange(step: LayoutMotionStep, kind: Kind, to: LayoutMotionChange | null): LayoutMotionStep {
  const { keys } = KINDS.find((each) => each.kind === kind)!;
  const rest = Object.fromEntries(Object.entries(step.change).filter(([key]) => !keys.includes(key as Key))) as LayoutMotionChange;
  return { ...step, change: { ...rest, ...to } };
}
