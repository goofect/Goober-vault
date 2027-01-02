// @vitest-environment jsdom
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, describe, expect, it } from "vitest";
import type { LayoutMotion } from "../../host";
import { MotionPanel } from "./MotionPanel";

let root: HTMLElement;
let dispose: (() => void) | undefined;
afterEach(() => { dispose?.(); root.remove(); });

const open = (words: boolean, first: LayoutMotion | null = null) => {
  const [motion, setMotion] = createSignal<LayoutMotion | null>(first);
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <MotionPanel motion={motion()} words={words} change={setMotion} again={() => undefined} byKey={false} style={{}} />, root);
  return motion;
};
const button = (name: string) => {
  const found = [...root.querySelectorAll("button")].find((each) => (each.getAttribute("aria-label") ?? each.lastElementChild?.textContent ?? each.textContent) === name || each.textContent === name);
  if (!found) throw new Error(`No button ${name}`);
  return found;
};
const press = (name: string) => button(name).click();
const says = () => [...root.querySelectorAll(".motion-says")].map((each) => each.textContent!.replaceAll(/\s+/g, " ").trim());

describe("how a piece moves, in the Layout editor", () => {
  it("starts from a few named motions, with the rest behind Adjust", () => {
    const motion = open(true);
    expect([...root.querySelectorAll(".look-card > span:last-child")].map((each) => each.textContent)).toEqual(["None", "Rise", "Fade", "Blur", "Type", "Underline"]);
    expect(button("None").getAttribute("aria-pressed")).toBe("true");
    expect(() => button("Adjust")).toThrow();
    press("Rise");
    expect(motion()!.parts).toBe("letters");
    expect(button("Rise").getAttribute("aria-pressed")).toBe("true");
    press("None");
    expect(motion()).toBeNull();
  });

  it("says a motion as a sentence whose words can be changed", () => {
    const motion = open(true);
    press("Rise");
    press("Adjust");
    expect(says()).toEqual(["When it appears, its letters move up and fade in, quickly."]);
    const letters = button("its letters");
    letters.focus();
    press("its letters");
    press("Word by word");
    expect(motion()!.parts).toBe("words");
    // The word that was pressed is still there to press.
    expect(document.activeElement).toBe(letters);
    expect(button("Word by word").getAttribute("aria-pressed")).toBe("true");
    press("fade in");
    press('Take out "fade"');
    expect(motion()!.steps[0]!.change).toEqual({ down: 60 });
    press("When it appears");
    press("While the pointer is on it");
    expect(says()).toEqual(["While the pointer is on it, its words move down, quickly."]);
    press("Change something else too");
    press("Underline");
    expect(motion()!.mark).toEqual({ place: "under", hidden: true });
    expect(motion()!.steps[0]!.change.mark).toBe(1);
  });

  it("adds a second motion, and is none again when the last is taken out", () => {
    const motion = open(false, { steps: [{ on: "always", change: { turn: 360 }, play: "loop", time: 6 }] });
    press("Adjust");
    expect(says()).toEqual(["All the time, it turns, slowly."]);
    press("Add another motion");
    expect(motion()!.steps).toHaveLength(2);
    for (const first of ["Take this out", "All the time", "Take this out"]) press(first);
    expect(motion()).toBeNull();
    expect(button("Grow")).toBeTruthy();
  });

  it("puts a piece on a path, and it goes round at once", () => {
    const motion = open(false, { steps: [{ on: "hover", change: { size: 1.2 } }] });
    press("Adjust");
    press("More");
    const path = root.querySelector<HTMLSelectElement>(".arrange-fold select")!;
    const choose = (value: string) => { path.value = value; path.dispatchEvent(new Event("change", { bubbles: true })); };
    choose("circle");
    expect(motion()!.path).toEqual({ shape: "circle", copies: 6 });
    expect(says()).toEqual(["While the pointer is on it, it grows, quickly.", "All the time, it goes along the path, slowly."]);
    choose("wave");
    expect(motion()!.steps).toHaveLength(2);
    choose("none");
    expect(motion()).toEqual({ steps: [{ on: "hover", change: { size: 1.2 } }] });
  });
});
