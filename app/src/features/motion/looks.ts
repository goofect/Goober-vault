// The motions to start from in the Layout editor (REQ-WRK-71). Each is made of the same steps that a
// person can change, so choosing one and then adjusting it loses nothing.

import type { LayoutMotion, LayoutMotionStep } from "../../host";

export interface MotionLook { key: string; label: string; motion: LayoutMotion }

const shown = (change: LayoutMotionStep["change"], more: Partial<LayoutMotionStep> = {}): LayoutMotionStep => ({ on: "show", change, ...more });

/** For a piece with words. */
export const WORD_LOOKS: readonly MotionLook[] = [
  { key: "rise", label: "Rise", motion: { parts: "letters", steps: [shown({ down: 60, opacity: 0 }, { gap: 0.03 })] } },
  { key: "fade", label: "Fade", motion: { parts: "letters", steps: [shown({ opacity: 0 }, { time: 0.6, gap: 0.04 })] } },
  { key: "blur", label: "Blur", motion: { parts: "letters", steps: [shown({ blur: 8, opacity: 0 }, { time: 0.6, gap: 0.04 })] } },
  { key: "type", label: "Type", motion: { parts: "letters", caret: true, steps: [shown({ opacity: 0 }, { time: 0.01, gap: 0.07 })] } },
  { key: "underline", label: "Underline", motion: { mark: { place: "under" }, steps: [shown({ mark: 0 }, { time: 0.7 })] } },
];

/** For a picture, a line or a shape. */
export const DRAWN_LOOKS: readonly MotionLook[] = [
  { key: "rise", label: "Rise", motion: { steps: [shown({ y: 24, opacity: 0 })] } },
  { key: "fade", label: "Fade", motion: { steps: [shown({ opacity: 0 }, { time: 0.6 })] } },
  { key: "blur", label: "Blur", motion: { steps: [shown({ blur: 12, opacity: 0 }, { time: 0.6 })] } },
  { key: "grow", label: "Grow", motion: { steps: [shown({ size: 0.6, opacity: 0 }, { time: 0.7, ease: "spring" })] } },
  { key: "turn", label: "Turn", motion: { steps: [shown({ turn: -90, opacity: 0 }, { time: 0.7 })] } },
];

/** The same whatever order the members stand in. */
const plain = (value: unknown): string => JSON.stringify(value, (_key, inner: unknown) =>
  inner && typeof inner === "object" && !Array.isArray(inner) ? Object.fromEntries(Object.entries(inner).sort(([a], [b]) => a < b ? -1 : 1)) : inner);
export const sameMotion = (one: unknown, other: unknown) => plain(one) === plain(other);

/** What a panel in the file says of its motion, or none that can be changed here. */
export function readMotion(value: unknown): LayoutMotion | null {
  if (!value || typeof value !== "object") return null;
  const { steps } = value as Partial<LayoutMotion>;
  const whole = Array.isArray(steps) && steps.every((step) => step && typeof step === "object" && typeof step.on === "string" && step.change && typeof step.change === "object");
  return whole ? value as LayoutMotion : null;
}
