import { describe, expect, it, vi } from "vitest";
import type { SerializedDockview } from "dockview";

vi.mock("dockview", () => ({ Orientation: { HORIZONTAL: "HORIZONTAL" } }));

import { findProblems, PROBLEMS_DOCK, PROBLEMS_PANEL, withoutProblems, withProblems } from "./problemsDock";

const layout = (): SerializedDockview => ({
  grid: {
    root: { type: "branch", size: 600, data: [{ type: "leaf", size: 300, data: { id: "tabs", views: ["record"], activeView: "record" } }] },
    width: 300,
    height: 600,
    orientation: "HORIZONTAL" as SerializedDockview["grid"]["orientation"],
  },
  panels: { record: { id: "record", contentComponent: "record" } },
});

describe("the added Problems panel", () => {
  it("is added as a tab without changing the given layout, and taken out before a save", () => {
    const before = layout();
    const shown = withProblems(before);

    expect(before).toEqual(layout());
    expect(findProblems(shown)).toBe(PROBLEMS_PANEL);
    // A tab the person switched to in Dockview must not reach the layout file either.
    const picked = shown.grid.root as unknown as { data: [{ data: { activeView: string } }] };
    picked.data[0].data.activeView = PROBLEMS_PANEL;
    expect(withoutProblems(shown)).toEqual(layout());
  });

  it("drops a group or split that held only the added panel", () => {
    const moved = withProblems(PROBLEMS_DOCK.layout);
    expect(withoutProblems(moved).grid.root).toMatchObject({ type: "branch", data: [] });
    expect(withoutProblems(moved).panels).toEqual({});
  });
});
