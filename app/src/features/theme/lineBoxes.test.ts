// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { renderedLineBoxHeights } from "./lineBoxes";

describe("rendered Live Preview line boxes", () => {
  it("measures DOM line rectangles instead of CodeMirror's estimated block heights", () => {
    const root = document.createElement("div");
    const first = document.createElement("div");
    const second = document.createElement("div");
    first.className = "cm-line";
    second.className = "cm-line";
    root.append(first, second);
    vi.spyOn(first, "getBoundingClientRect").mockReturnValue({ height: 22.4 } as DOMRect);
    vi.spyOn(second, "getBoundingClientRect").mockReturnValue({ height: 22.4 } as DOMRect);

    expect(renderedLineBoxHeights(root)).toEqual([22.4, 22.4]);
  });
});
