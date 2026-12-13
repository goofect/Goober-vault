// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LayoutDock, LayoutDocument } from "../../host";

const dockMock = vi.hoisted(() => ({ createDockview: vi.fn(), moveCallback: undefined as ((event: { panel: { id: string; title?: string }; to: { id: string } }) => void) | undefined, api: undefined as any }));
const hostMock = vi.hoisted(() => ({ savedViewRead: vi.fn(), savedViewRun: vi.fn() }));
vi.mock("../../host", () => ({ host: hostMock }));
vi.mock("dockview", () => ({
  Orientation: { HORIZONTAL: "HORIZONTAL", VERTICAL: "VERTICAL" },
  createDockview: (...args: unknown[]) => dockMock.createDockview(...args),
}));

import { DockArea } from "./DockArea";
import { projectLayoutAreas } from "./layoutProjection";
import { setState } from "../../state/vault";

let dispose: (() => void) | undefined;
let root: HTMLDivElement;
let resizeObserver: typeof ResizeObserver | undefined;

function layout(strip: LayoutDock["strip"] = "folded"): LayoutDocument {
  return {
    spec: {
      format: 2,
      id: "main",
      name: null,
      root: { node_type: "tabs", id: "main-tabs", panels: [{
        kind: "list", id: "main-panel", name: "item", source: { folder: "/" }, follow_focus: false, raw: {},
      }] },
      docks: [{
        id: "dock-left",
        side: "left",
        size: 0.2,
        strip,
        root: { node_type: "tabs", id: "dock-tabs", panels: [{
          kind: "list", id: "dock-panel", name: "entry", source: { folder: "/" }, follow_focus: false, raw: { icon: "file", badge: { view: "entry-view" } },
        }] },
      }],
    },
    hash: "hash",
    read_only: false,
    diagnostics: [],
    raw: {},
  };
}

function makeApi() {
  const panel = { id: "dock-panel", group: { id: "dock-tabs" }, api: { setActive: vi.fn() } };
  return {
    fromJSON: vi.fn(),
    layout: vi.fn(),
    getPanel: vi.fn((id: string) => id === panel.id ? panel : undefined),
    onDidMovePanel: vi.fn((callback: (event: { panel: { id: string; title?: string }; to: { id: string } }) => void) => {
      dockMock.moveCallback = callback;
      return { dispose: vi.fn() };
    }),
    onDidLayoutChange: vi.fn(() => ({ dispose: vi.fn() })),
    onDidActivePanelChange: vi.fn(() => ({ dispose: vi.fn() })),
    dispose: vi.fn(),
    panel,
  };
}

function mount(folded: boolean, strip: LayoutDock["strip"] = "folded") {
  const source = layout(strip);
  const projection = projectLayoutAreas(source, 1000, 600);
  if (!projection.ok) throw new Error(projection.diagnostic.message);
  root = document.createElement("div");
  document.body.append(root);
  const api = makeApi();
  dockMock.api = api;
  dockMock.createDockview.mockReturnValue(api);
  const onFoldChange = vi.fn();
  const onSizeChange = vi.fn();
  const onActivePanel = vi.fn();
  const onDropPanel = vi.fn();
  const onChanged = vi.fn();
  dispose = render(() => (
    <DockArea
      dock={projection.docks[0].dock}
      layout={projection.docks[0].layout}
      folded={folded}
      size={0.2}
      workspaceWidth={1000}
      workspaceHeight={600}
      createComponent={() => ({ element: document.createElement("div"), init() {}, dispose() {} })}
      onApi={() => undefined}
      onFoldChange={onFoldChange}
      onSizeChange={onSizeChange}
      onActivePanel={onActivePanel}
      onDropPanel={onDropPanel}
      onChanged={onChanged}
      onDiagnostic={() => undefined}
    />
  ), root);
  return { api, onFoldChange, onSizeChange, onActivePanel, onDropPanel, onChanged };
}

beforeEach(() => {
  hostMock.savedViewRead.mockResolvedValue({ view: {} });
  hostMock.savedViewRun.mockResolvedValue({ total: 5, page: { rows: [] } });
  resizeObserver = globalThis.ResizeObserver;
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

afterEach(() => {
  dispose?.();
  root?.remove();
  if (resizeObserver === undefined) delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
  else globalThis.ResizeObserver = resizeObserver;
  dockMock.createDockview.mockReset();
  dockMock.moveCallback = undefined;
});

describe("D86 dock area", () => {
  it("provides Dockview with the declared tab-group drag ghost", () => {
    mount(false);
    expect(dockMock.createDockview.mock.calls[0][1]).toEqual(expect.objectContaining({
      createGroupDragGhostComponent: expect.any(Function),
    }));
  });

  it("counts a badge again after an index pass, sending only the view ID", async () => {
    mount(true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    hostMock.savedViewRun.mockResolvedValue({ total: 6, page: { rows: [] } });
    setState("indexVersion", (version) => version + 1);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(root.querySelector(".workspace-dock-badge")?.textContent).toBe("6");
    expect(hostMock.savedViewRun.mock.calls.at(-1)?.[0]).not.toHaveProperty("view");
  });

  it("shows panel strip entries when folded and activates/unfolds the selected panel", async () => {
    const { api, onFoldChange, onActivePanel } = mount(true);
    await Promise.resolve();
    expect(api.fromJSON).toHaveBeenCalledOnce();
    const entry = root.querySelector<HTMLButtonElement>('button[aria-label="entry"]');
    expect(entry).not.toBeNull();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(entry?.querySelector(".workspace-dock-badge")?.textContent).toBe("5");
    entry?.click();
    expect(onFoldChange).toHaveBeenCalledWith("dock-left", false);
    await new Promise((resolve) => requestAnimationFrame(resolve));
    expect(api.panel.api.setActive).toHaveBeenCalledOnce();
    expect(onActivePanel).toHaveBeenCalledWith("dock-left", "dock-tabs", "dock-panel");
  });

  it("keeps an always strip visible while the dock is expanded", () => {
    mount(false, "always");
    expect(root.querySelector(".workspace-dock-strip-item")).not.toBeNull();
  });

  it("accepts a dragged panel and moves it into the first dock group", async () => {
    const { onDropPanel } = mount(false);
    const area = root.querySelector<HTMLElement>("[data-dock-id='dock-left']")!;
    const transfer = {
      types: ["application/x-notes-panel-id"],
      dropEffect: "none",
      getData: () => "main-panel",
    };
    const dragOver = new Event("dragover", { bubbles: true, cancelable: true });
    Object.defineProperty(dragOver, "dataTransfer", { value: transfer });
    area.dispatchEvent(dragOver);
    expect(dragOver.defaultPrevented).toBe(true);
    const drop = new Event("drop", { bubbles: true, cancelable: true });
    Object.defineProperty(drop, "dataTransfer", { value: transfer });
    area.dispatchEvent(drop);
    expect(onDropPanel).toHaveBeenCalledWith("main-panel", "dock-left", "dock-tabs");
  });

  it("passes the moved panel name and group to the workspace announcement path", () => {
    const { api, onChanged } = mount(false);
    dockMock.moveCallback?.({ panel: { id: "dock-panel", title: "Entries" }, to: { id: "dock-tabs" } });
    expect(onChanged).toHaveBeenCalledWith("dock-left", api, "move", {
      id: "dock-panel",
      name: "Entries",
      groupId: "dock-tabs",
    });
  });

  it("reports a recursive dock sash resize to the workspace", async () => {
    const { api, onChanged } = mount(false);
    const host = root.querySelector<HTMLElement>(".workspace-dock-root")!;
    const split = document.createElement("div");
    split.className = "dv-split-view-container dv-horizontal";
    const sash = document.createElement("div");
    sash.className = "dv-sash";
    split.append(sash);
    host.append(split);
    await new Promise((resolve) => setTimeout(resolve, 0));

    sash.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientX: 0 }));
    document.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 24 }));
    document.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));

    expect(onChanged).toHaveBeenCalledWith("dock-left", api, "resize");
  });

  it("exposes an ARIA separator and supports pointer and keyboard resizing", () => {
    const { onSizeChange } = mount(false);
    const sash = root.querySelector<HTMLElement>('[role="separator"]');
    expect(sash?.getAttribute("aria-orientation")).toBe("vertical");
    expect(sash?.getAttribute("aria-valuenow")).toBe("20");
    if (!(sash instanceof HTMLDivElement)) throw new Error("Dock sash should be a div.");
    Object.defineProperty(sash, "setPointerCapture", { configurable: true, value: vi.fn() });
    const pointerDown = new MouseEvent("pointerdown", { bubbles: true, clientX: 100 });
    Object.defineProperty(pointerDown, "pointerId", { value: 1 });
    sash.dispatchEvent(pointerDown);
    sash.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 200 }));
    expect(onSizeChange).toHaveBeenCalledWith("dock-left", expect.closeTo(0.3, 10));
    sash.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));

    onSizeChange.mockClear();
    document.documentElement.style.setProperty("--dock-resize-step", "16px");
    sash.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    document.documentElement.style.removeProperty("--dock-resize-step");
    expect(onSizeChange).toHaveBeenCalledWith("dock-left", expect.closeTo(0.216, 10));
    sash.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }));
    expect(onSizeChange).toHaveBeenCalledTimes(1);
  });
});
