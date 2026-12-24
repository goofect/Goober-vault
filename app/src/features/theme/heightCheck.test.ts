// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { lineHeightsMove, styleTagsIn } from "./heightCheck";

/** jsdom lays nothing out, so each case says how high a line is. */
function lines(height: (line: HTMLElement) => number) {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    return { height: this.classList.contains("cm-line") ? height(this) : 0 } as DOMRect;
  });
}
const sheet = () => ({ disabled: false }) as CSSStyleSheet;
/** A line whose syntax shows, as it does with the cursor in it. */
const revealed = (line: HTMLElement) => line.textContent!.includes("**strong**");

afterEach(() => vi.restoreAllMocks());

describe("line height check", () => {
  it("passes a stylesheet whose lines keep their height, and cleans up", () => {
    lines(() => 40);
    expect(lineHeightsMove(".item {}", sheet())).toBe(false);
    expect(document.querySelector(".cm-editor")).toBeNull();
  });

  it("catches a line that grows when the cursor reveals its syntax", () => {
    const applied = sheet();
    lines((line) => (revealed(line) && !applied.disabled ? 60 : 22.4));
    expect(lineHeightsMove(".item {}", applied)).toBe(true);
    expect(applied.disabled).toBe(false);
  });

  it("does not blame the file for a line that moves without it", () => {
    lines((line) => (revealed(line) ? 60 : 22.4));
    expect(lineHeightsMove(".item {}", sheet())).toBe(false);
  });

  it("measures each style tag that the file names", () => {
    const applied = sheet();
    lines((line) => (!applied.disabled && line.dataset.style === "late" && revealed(line) ? 60 : 22.4));
    expect(lineHeightsMove(".item {}", applied)).toBe(false);
    expect(lineHeightsMove('[data-style~="late"] {}', applied)).toBe(true);
  });

  it("finds tags in every spelling, once each", () => {
    expect(styleTagsIn(`[data-style~="late"] {} [data-style~=big][data-look~='late'] {} [data-look~="wide"] {}`))
      .toEqual(["late", "big", "wide"]);
  });
});
