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

  it("fails closed when there are no rendered lines, no measurable height, or no actions", async () => {
    const settleLayout = vi.fn(async () => {});
    const empty = await probeRenderedLineBoxInvariant(
      document.createElement("div"),
      [{ action: "switch theme", run: vi.fn() }],
      settleLayout,
    );
    expect(empty.status).toBe("fail");
    expect(empty.baseline).toEqual([]);
    expect(empty.results[0]?.status).toBe("fail");

    const hiddenRoot = document.createElement("div");
    const hiddenLine = document.createElement("div");
    hiddenLine.className = "cm-line";
    hiddenRoot.append(hiddenLine);
    vi.spyOn(hiddenLine, "getBoundingClientRect").mockReturnValue({ height: 0 } as DOMRect);
    const hidden = await probeRenderedLineBoxInvariant(
      hiddenRoot,
      [{ action: "switch theme", run: vi.fn() }],
      settleLayout,
    );
    expect(hidden.status).toBe("fail");
    expect(hidden.results[0]?.status).toBe("fail");

    const visibleRoot = document.createElement("div");
    const visibleLine = document.createElement("div");
    visibleLine.className = "cm-line";
    visibleRoot.append(visibleLine);
    vi.spyOn(visibleLine, "getBoundingClientRect").mockReturnValue({ height: 22.4 } as DOMRect);
    const noActions = await probeRenderedLineBoxInvariant(visibleRoot, [], settleLayout);
    expect(noActions.status).toBe("fail");
  });

  it("waits for an async action and layout settlement before starting the next action", async () => {
    const root = document.createElement("div");
    const line = document.createElement("div");
    line.className = "cm-line";
    root.append(line);
    vi.spyOn(line, "getBoundingClientRect").mockReturnValue({ height: 22.4 } as DOMRect);

    let finishFirstAction!: () => void;
    let firstActionStarted!: () => void;
    const firstStarted = new Promise<void>((resolve) => { firstActionStarted = resolve; });
    const firstAction = new Promise<void>((resolve) => { finishFirstAction = resolve; });
    const events: string[] = [];
    const settleLayout = vi.fn(async () => { events.push("settle"); });
    const actions = [
      {
        action: "first async action",
        run: vi.fn(async () => {
          events.push("first start");
          firstActionStarted();
          await firstAction;
          events.push("first end");
        }),
      },
      { action: "second action", run: vi.fn(() => { events.push("second"); }) },
    ];

    const probe = probeRenderedLineBoxInvariant(root, actions, settleLayout);
    await firstStarted;
    expect(actions[1].run).not.toHaveBeenCalled();
    finishFirstAction();
    const report = await probe;

    expect(events).toEqual(["settle", "first start", "first end", "settle", "second", "settle"]);
    expect(report.status).toBe("pass");
  });
});
