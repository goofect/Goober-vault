// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LayoutMotion } from "../../host";
import Moving from "./Moving";
import { live, MOVING } from "./live";

let root: HTMLElement;
let dispose: (() => void) | undefined;
const show = (motion: LayoutMotion, text = "Alpha") => {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <Moving motion={motion} text={text} />, root);
};
const bodies = () => [...root.querySelectorAll<HTMLElement>(".moving-body")];
const said = () => root.querySelector(".moving-said")!.textContent;
const rise: LayoutMotion = { parts: "letters", steps: [{ on: "show", change: { y: 10, opacity: 0 }, time: 0.2 }] };

beforeEach(() => vi.useFakeTimers({ toFake: ["requestAnimationFrame", "cancelAnimationFrame", "performance", "setInterval", "clearInterval"]  }));
// The clock that all pieces share ends its last beat before the real one is back.
afterEach(() => { dispose?.(); dispose = undefined; root.remove(); vi.advanceTimersByTime(50); vi.useRealTimers(); vi.unstubAllGlobals(); });

describe("a piece that moves", () => {
  it("is different at once, comes to rest, and then does nothing more", () => {
    show(rise);
    expect(bodies()).toHaveLength(5);
    expect(bodies()[0]!.style.opacity).toBe("0");
    vi.advanceTimersByTime(600);
    expect(bodies().map((body) => body.style.cssText)).toEqual(["", "", "", "", ""]);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("is said whole to a screen reader, and never by its letters", () => {
    show(rise);
    expect(said()).toBe("Alpha");
    expect(root.querySelector(".moving-all")!.getAttribute("aria-hidden")).toBe("true");
  });

  it("is at rest from the start where less motion is asked for", () => {
    vi.stubGlobal("matchMedia", () => ({ matches: true, addEventListener: () => undefined, removeEventListener: () => undefined }));
    show({ ...rise, mark: { place: "under" }, swap: { words: ["Bravo"], every: 1 } });
    expect(bodies().map((body) => body.style.cssText).join("")).toBe("");
    expect(root.querySelector<HTMLElement>(".moving-words")!.style.getPropertyValue("--drawn")).toBe("1");
    vi.advanceTimersByTime(3000);
    expect(bodies().map((body) => body.textContent).join("")).toBe("Alpha");
    expect(vi.getTimerCount()).toBe(0);
  });

  it("swaps in other words, and takes the old ones away once they have left", () => {
    show({ ...rise, swap: { words: ["Bravo"], every: 1 } });
    vi.advanceTimersByTime(1050);
    expect(root.querySelectorAll(".moving-words")).toHaveLength(2);
    vi.advanceTimersByTime(600);
    expect(root.querySelectorAll(".moving-words")).toHaveLength(1);
    expect(bodies().map((body) => body.textContent).join("")).toBe("Bravo");
    // What is read out does not change under the reader.
    expect(said()).toBe("Alpha");
  });

  it("stands on a path, spaces and copies too", () => {
    show({ parts: "letters", steps: [{ on: "always", change: { along: 100 }, play: "loop" }], path: { shape: "circle", copies: 2 } }, "a b");
    expect(bodies().map((body) => body.textContent).join("")).toBe("a ba b");
    expect(bodies()[0]!.parentElement!.style.transform).toContain("translate(");
    expect(said()).toBe("a b");
  });

  it("can be drawn again in a copy of the window, and taken away", () => {
    show(rise);
    const into = document.createElement("div");
    const stop = live.get(root.querySelector(`[${MOVING}]`)!)!(into);
    expect(into.querySelectorAll(".moving-body")).toHaveLength(5);
    stop();
    expect(into.childElementCount).toBe(0);
  });
});
