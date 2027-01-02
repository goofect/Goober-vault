// How a part looks with what its steps change, and what its text then says (REQ-WRK-71).

import type { LayoutMotionChange, LayoutMotionStep } from "../../host";
import { chance, type Runner } from "./timing";

export type Running = readonly { step: LayoutMotionStep; runner: Runner }[];

/** Goes through the steps that change this: what each changes it to, and how much of that shows. */
const through = (running: Running, part: number, key: keyof LayoutMotionChange, from: number, by: (so: number, to: number, share: number) => number) =>
  running.reduce((so, { step, runner }) => {
    const to = step.change[key];
    return typeof to === "number" ? by(so, to, runner.share(part, key)) : so;
  }, from);
/** Together, a number that each step adds to. */
export const sum = (running: Running, part: number, key: keyof LayoutMotionChange) => through(running, part, key, 0, (so, to, share) => so + to * share);
/** Together, a number that each step takes toward its own from `rest`. */
const toward = (running: Running, part: number, key: keyof LayoutMotionChange, rest: number) => through(running, part, key, rest, (so, to, share) => so + (to - so) * share);

const round = (value: number) => Math.round(value * 1000) / 1000;
const uses = (running: Running, ...keys: (keyof LayoutMotionChange)[]) => running.some(({ step }) => keys.some((key) => step.change[key] !== undefined));

/** The style of a part. What no step changes is left out, so the theme's own stays. */
export function lookOf(running: Running, part: number, weight: number): Record<string, string> {
  const look: Record<string, string> = {};
  const [x, y, across, down] = (["x", "y", "across", "down"] as const).map((key) => round(sum(running, part, key)));
  const moves = [
    x || y || across || down ? `translate(calc(${x}px + ${across}%), calc(${y}px + ${down}%))` : "",
    ...(["turn_x", "turn_y", "turn"] as const).map((key) => {
      const turn = round(sum(running, part, key));
      return turn ? `${key === "turn" ? "rotate" : key === "turn_x" ? "rotateX" : "rotateY"}(${turn}deg)` : "";
    }),
  ];
  const slant = round(sum(running, part, "slant"));
  const size = round(Math.max(0, toward(running, part, "size", 1)));
  if (slant) moves.push(`skewX(${-slant}deg)`);
  if (size !== 1) moves.push(`scale(${size})`);
  const transform = moves.filter(Boolean).join(" ");
  if (transform) look.transform = transform;
  if (uses(running, "opacity")) {
    const opacity = round(Math.max(0, Math.min(1, toward(running, part, "opacity", 1))));
    if (opacity !== 1) look.opacity = String(opacity);
  }
  const blur = round(Math.max(0, toward(running, part, "blur", 0)));
  if (blur) look.filter = `blur(${blur}px)`;
  if (uses(running, "weight")) look["font-weight"] = String(Math.round(Math.max(1, Math.min(1000, toward(running, part, "weight", weight)))));
  for (const { step, runner } of running) {
    const share = step.change.color ? Math.max(0, Math.min(1, runner.share(part, "color"))) : 0;
    if (share) look.color = `color-mix(in oklab, ${step.change.color} ${round(share * 100)}%, currentColor)`;
  }
  return look;
}

/** How much of the mark is drawn. */
export const markOf = (running: Running, hidden: boolean) =>
  round(Math.max(0, Math.min(1, toward(running, 0, "mark", hidden ? 0 : 1))));

const LETTERS = ["abcdefghijklmnopqrstuvwxyz", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "0123456789"];
const NUMBER = /\d[\d,]*(?:\.\d+)?/;

/** What a part says now: with other letters in it, or on its way to its number. `beat` changes the letters. */
export function wordsOf(running: Running, part: number, text: string, beat: number): string {
  let words = text;
  if (uses(running, "count")) {
    words = words.replace(NUMBER, (written) => {
      const places = written.split(".")[1]?.length ?? 0;
      const now = toward(running, part, "count", Number(written.replaceAll(",", "")));
      return now.toLocaleString("en-US", { minimumFractionDigits: places, maximumFractionDigits: places, useGrouping: written.includes(",") });
    });
  }
  const other = uses(running, "scramble") ? toward(running, part, "scramble", 0) : 0;
  if (other <= 0) return words;
  // The first letters are right first.
  return [...words].map((letter, index, all) => {
    const from = LETTERS.find((letters) => letters.includes(letter));
    return !from || (index + 1) / all.length <= 1 - other ? letter : from[Math.floor(chance(beat * 17 + part * 131 + index) * from.length)]!;
  }).join("");
}
