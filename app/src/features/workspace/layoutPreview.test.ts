import { describe, expect, it } from "vitest";
import { layoutPreview } from "./layoutPreview";

describe("layout preview", () => {
  it("projects declared splits, panels, and docks without interpreting panel data", () => {
    expect(layoutPreview({
      root: {
        type: "row",
        weights: [3, 1],
        children: [
          { tabs: [{ kind: "list", name: "Entry", source: { focus: true } }] },
          { type: "column", children: [{ tabs: [{ kind: "editor", id: "item" }] }] },
        ],
      },
      docks: { left: { tabs: [{ kind: "file_tree" }] } },
    })).toEqual({
      root: {
        kind: "split",
        direction: "row",
        weights: [0.75, 0.25],
        children: [
          { kind: "tabs", panels: ["Entry"] },
          { kind: "split", direction: "column", weights: [1], children: [
            { kind: "tabs", panels: ["item"] },
          ] },
        ],
      },
      docks: [{ side: "left", node: { kind: "tabs", panels: ["file_tree"] } }],
    });
  });

  it("keeps preview weights finite when declared weights overflow a sum", () => {
    expect(layoutPreview({
      root: { type: "row", weights: [Number.MAX_VALUE, Number.MAX_VALUE], children: [{ tabs: [] }, { tabs: [] }] },
    })?.root).toMatchObject({ weights: [0.5, 0.5] });
  });

  it("allocates invalid child weights from the mean of valid siblings", () => {
    expect(layoutPreview({
      root: {
        type: "row",
        weights: [0.2, 0.3, "invalid", null],
        children: [{ tabs: [] }, { tabs: [] }, { tabs: [] }, { tabs: [] }],
      },
    })?.root).toMatchObject({ weights: [0.2, 0.3, 0.25, 0.25] });
  });

  it("refuses an over-deep preview instead of rendering a partial layout", () => {
    let root: unknown = { tabs: [] };
    for (let depth = 0; depth < 32; depth += 1) root = { type: "row", children: [root] };

    expect(layoutPreview({ root })).toMatchObject({ root: null, error: expect.stringContaining("nesting limit") });
    expect(layoutPreview({ root: { tabs: [] }, docks: { left: root } }))
      .toMatchObject({ root: null, docks: [], error: expect.stringContaining("nesting limit") });
  });

  it("renders unknown and malformed nodes as bounded placeholders", () => {
    expect(layoutPreview({ root: { future_node: { nested: true } }, docks: null })).toEqual({
      root: { kind: "unknown" },
      docks: [],
    });
    expect(layoutPreview(null)).toBeNull();
  });
});
