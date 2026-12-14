// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { probeRenderedLineBoxInvariant, renderedLineBoxHeights } from "./lineBoxes";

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

  it("runs every supplied action and reports any line-height or line-count change", async () => {
    const root = document.createElement("div");
    const first = document.createElement("div");
    const second = document.createElement("div");
    first.className = "cm-line";
    second.className = "cm-line";
    root.append(first, second);

    let heights = [22.4, 22.4];
    vi.spyOn(first, "getBoundingClientRect").mockImplementation(() => ({ height: heights[0] } as DOMRect));
    vi.spyOn(second, "getBoundingClientRect").mockImplementation(() => ({ height: heights[1] } as DOMRect));
    const actions = [
      { action: "switch to theme", run: vi.fn() },
      { action: "cursor to line 1", run: vi.fn() },
      { action: "cursor to line 2", run: vi.fn(() => { heights = [22.4, 22.41]; }) },
      { action: "cursor to line 3", run: vi.fn(() => { second.remove(); }) },
    ];
    const settleLayout = vi.fn(async () => {});

    const report = await probeRenderedLineBoxInvariant(root, actions, settleLayout);

    expect(report.baseline).toEqual([22.4, 22.4]);
    expect(report.results.map(({ action, status }) => [action, status])).toEqual([
      ["switch to theme", "pass"],
      ["cursor to line 1", "pass"],
      ["cursor to line 2", "fail"],
      ["cursor to line 3", "fail"],
    ]);
    expect(report.status).toBe("fail");
    expect(actions.every(({ run }) => run.mock.calls.length === 1)).toBe(true);
    expect(settleLayout).toHaveBeenCalledTimes(actions.length + 1);
  });
});
