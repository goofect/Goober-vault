// @vitest-environment jsdom
import { createResource, onCleanup, Suspense } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Orientation, type SerializedDockview } from "dockview";
import type { LayoutDock, LayoutDocument, LayoutPanelEntry, LayoutSaveRequest, PanelViewState } from "../../host";
import { panelStateHash } from "./layoutProjection";

const hostMock = vi.hoisted(() => ({ workspaceStateRead: vi.fn(), workspaceStateWrite: vi.fn(), layoutSave: vi.fn(), noteIdentityPath: vi.fn(), workspaceProblems: vi.fn() }));
const savedViewPanelMock = vi.hoisted(() => ({ capture: vi.fn() }));
const boardPanelMock = vi.hoisted(() => ({ capture: vi.fn() }));
const canvasPanelMock = vi.hoisted(() => ({ capture: vi.fn() }));
const dock = vi.hoisted(() => ({ createDockview: vi.fn(), resizeCallback: undefined as ResizeObserverCallback | undefined, layoutCallback: undefined as ((event: { reasons: ReadonlySet<string> }) => void) | undefined, activePanelCallback: undefined as ((event: { panel: { id: string; group: { id: string } } | undefined; origin: "user" | "api" }) => void) | undefined, moveCallback: undefined as ((event: { panel: { id: string; title?: string }; to: { id: string } }) => void) | undefined, api: undefined as any, areaApis: [] as Array<{ element: HTMLElement; api: any }>, componentFactory: undefined as unknown, componentFactories: [] as unknown[], containerSize: { width: 0, height: 0 }, workspaceElement: undefined as HTMLElement | undefined }));

vi.mock("dockview", () => ({
  createDockview: (...args: unknown[]) => dock.createDockview(...args),
  Orientation: { HORIZONTAL: "HORIZONTAL", VERTICAL: "VERTICAL" },
}));
vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));
const noteViewMock = vi.hoisted(() => ({ read: undefined as (() => unknown) | undefined }));
vi.mock("../note-view/NoteView", () => ({ NoteView: (props: { path?: string }) => <div class="note-pane" data-path={props.path}>Note{String(noteViewMock.read?.() ?? "")}</div> }));
vi.mock("../record/RecordPanel", () => ({ RecordPanel: (props: { path?: string; target?: unknown }) => <aside class="record-panel" data-path={props.path}>Record</aside> }));
vi.mock("../views/SavedViewPanel", () => ({
  SavedViewPanel: (props: { layoutId?: string; panelId?: string; source?: unknown; followFocus?: boolean; kind?: string; name?: string; target?: unknown }) => {
    savedViewPanelMock.capture(props);
    const element = document.createElement("section");
    element.className = "saved-view-test-panel";
    element.dataset.source = String(props.source);
    element.dataset.followFocus = String(props.followFocus);
    element.dataset.kind = props.kind;
    element.dataset.name = props.name;
    return element;
  },
}));
vi.mock("./BoardPanel", () => ({
  BoardPanel: (props: { layoutId?: string; panelId?: string; followFocus?: boolean; name?: string }) => {
    boardPanelMock.capture(props);
    const element = document.createElement("section");
    element.className = "board-test-panel";
    element.dataset.layoutId = props.layoutId;
    element.dataset.panelId = props.panelId;
    element.dataset.followFocus = String(props.followFocus);
    element.dataset.name = props.name;
    return element;
  },
}));
vi.mock("../canvas/CanvasPanel", () => ({
  CanvasPanel: (props: { viewId: string; vaultKey: string; vaultRoot: string }) => {
    canvasPanelMock.capture(props);
    const element = document.createElement("section");
    element.className = "canvas-test-panel";
    return element;
  },
}));

import { Workspace } from "./Workspace";
import { ContextMenu } from "../file-tree/ContextMenu";
import { ActiveLayoutSelect } from "./ActiveLayoutSelect";
import { filledSpace, toggleFill, toggleFold, toggleSide } from "./filledSpace";
import { restoreSidebarState, sidebarHidden, sidebarWidth, storeSidebarWidth, toggleSidebar } from "../sidebar/sidebarState";
import { setState, state } from "../../state/vault";
import { commandListed, commandsForCurrentWorkspace } from "../../commands";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
let selectorDispose: (() => void) | undefined;
let fileWidth = 0;

function makeDock() {
  fileWidth = 0;
  dock.areaApis = [];
  dock.componentFactories = [];
  const panels = new Map<string, unknown>();
  const groupApi = {
    get width() { return fileWidth; },
    setSize: vi.fn((size: { width?: number }) => {
      if (size.width !== undefined) fileWidth = size.width;
    }),
  };
  const group: any = { id: "fallback-group", api: groupApi, activePanel: undefined, get width() { return fileWidth; } };
  const api = {
    fromJSON: vi.fn((layout: SerializedDockview) => {
      panels.clear();
      for (const panel of Object.values(layout.panels)) panels.set(panel.id, { ...panel, group, api: { setActive: vi.fn() } });
    }),
    clear: vi.fn(),
    toJSON: vi.fn(() => ({
      grid: {
        root: { type: "leaf", size: 600, data: { id: "fallback-group", views: [] } },
        width: 1000,
        height: 600,
        orientation: Orientation.HORIZONTAL,
      },
      panels: {},
    })),
    addPanel: vi.fn((options: { id: string; component: string }) => {
      let panel: any;
      panel = {
        ...options,
        group,
        api: {
          setActive: vi.fn(() => {
            group.activePanel = panel;
            dock.activePanelCallback?.({ panel, origin: "api" });
          }),
        },
      };
      panels.set(options.id, panel);
      return panel;
    }),
    get panels() { return [...panels.values()]; },
    groups: [],
    getPanel: vi.fn((id: string) => panels.get(id)),
    getGroup: vi.fn((id: string) => id === group.id ? group : undefined),
    layout: vi.fn(),
    onDidLayoutFromJSON: vi.fn(() => ({ dispose: vi.fn() })),
    onDidAddGroup: vi.fn(() => ({ dispose: vi.fn() })),
    onDidRemoveGroup: vi.fn(() => ({ dispose: vi.fn() })),
    onDidLayoutChange: vi.fn((callback: (event: { reasons: ReadonlySet<string> }) => void) => {
      dock.layoutCallback = callback;
      return { dispose: vi.fn() };
    }),
    onDidMovePanel: vi.fn((callback: (event: { panel: { id: string; title?: string }; to: { id: string } }) => void) => {
      dock.moveCallback = callback;
      return { dispose: vi.fn() };
    }),
    onDidActivePanelChange: vi.fn((callback: (event: { panel: { id: string; group: { id: string } } | undefined; origin: "user" | "api" }) => void) => {
      dock.activePanelCallback = callback;
      return { dispose: vi.fn() };
    }),
    dispose: vi.fn(),
  };
  dock.api = api;
  dock.createDockview.mockImplementation((element: unknown, options: unknown) => {
    const hostElement = element as HTMLElement;
    const componentFactory = (options as { createComponent: unknown }).createComponent;
    dock.componentFactories.push(componentFactory);
    Object.defineProperties(hostElement, {
      clientWidth: { configurable: true, value: dock.containerSize.width },
      clientHeight: { configurable: true, value: dock.containerSize.height },
    });
    if (hostElement.dataset.part === "main") {
      dock.componentFactory = componentFactory;
      dock.workspaceElement = hostElement;
      return api;
    }
    const areaApi = {
      fromJSON: vi.fn(),
      panels: [],
      groups: [],
      clear: vi.fn(),
      toJSON: vi.fn(() => ({
        grid: {
          root: { type: "leaf", size: 600, data: { id: "dock-group", views: [] } },
          width: 1000,
          height: 600,
          orientation: Orientation.HORIZONTAL,
        },
        panels: {},
      })),
      getPanel: vi.fn(() => undefined),
      getGroup: vi.fn(() => undefined),
      layout: vi.fn(),
      onDidLayoutFromJSON: vi.fn(() => ({ dispose: vi.fn() })),
      onDidAddGroup: vi.fn(() => ({ dispose: vi.fn() })),
      onDidRemoveGroup: vi.fn(() => ({ dispose: vi.fn() })),
      onDidLayoutChange: vi.fn(() => ({ dispose: vi.fn() })),
      onDidMovePanel: vi.fn(() => ({ dispose: vi.fn() })),
      onDidActivePanelChange: vi.fn(() => ({ dispose: vi.fn() })),
      dispose: vi.fn(),
    };
    dock.areaApis.push({ element: hostElement, api: areaApi });
    return areaApi;
  });
}

function mount(width: number, height: number) {
  dock.containerSize = { width, height };
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <Workspace />, root);
  // The built-in layout is drawn at once. What comes after it is what these tests look at.
  dock.api.fromJSON.mockClear();
}

function projectedDockPanel(side: string, panelId: string) {
  const area = dock.areaApis.find(({ element }) =>
    element.closest("[data-dock-id]")?.getAttribute("data-dock-id") === side);
  return area?.api.fromJSON.mock.calls.at(-1)?.[0].panels[panelId];
}

function declaredLayout(name: string, id = "alpha"): LayoutDocument {
  return {
    spec: {
      format: 2,
      id,
      name,
      docks: [],
    root: {
      node_type: "tabs",
        id: "root",
        panels: [{
          id: "panel-note",
          name,
          kind: "editor",
          follow_focus: true,
          raw: {},
        }],
      },
    },
    hash: `${name}-hash`,
    read_only: false,
    diagnostics: [],
    raw: {},
  };
}

function dockedLayout(id = "alpha"): LayoutDocument {
  const document = declaredLayout("Alpha", id);
  const panel: LayoutPanelEntry = {
    id: "dock-panel",
    name: "Entries",
    kind: "list",
    source: { folder: "/" },
    follow_focus: false,
    raw: { id: "dock-panel", name: "Entries", kind: "list", source: { folder: "/" } },
  };
  const dock: LayoutDock = {
    id: "left",
    side: "left",
    size: 0.2,
    strip: "folded",
    hidden: false,
    root: { node_type: "tabs", id: "dock-tabs", panels: [panel] },
  };
  document.spec.docks = [dock];
  document.raw = {
    format: 2,
    id,
    name: "Alpha",
    root: { tabs: [{
      id: "panel-note",
      name: "Alpha",
      kind: "editor",
      follow_focus: true,
    }] },
    docks: { left: { tabs: [panel.raw] } },
  };
  return document;
}

function emptyDockedLayout(id = "alpha"): LayoutDocument {
  const document = dockedLayout(id);
  const dock = document.spec.docks[0];
  if (!dock) throw new Error("test layout must have a declared dock");
  document.spec.docks[0] = { ...dock, root: { node_type: "tabs", id: "dock-tabs", panels: [] } };
  const raw = document.raw as { docks: { left: Record<string, unknown> } };
  raw.docks.left = { ...raw.docks.left, tabs: [] };
  return document;
}

function emptyRootDockedLayout(id = "alpha"): LayoutDocument {
  const document = dockedLayout(id);
  document.spec.root = { node_type: "tabs", id: "root", panels: [] };
  const raw = document.raw as { root: Record<string, unknown> };
  raw.root = { tabs: [] };
  return document;
}

function declaredTableLayout(id = "alpha", source: unknown = { folder: "/" }): LayoutDocument {
  const entry: LayoutPanelEntry = {
        id: "panel-table",
    name: "Entries",
    kind: "table",
    source,
    follow_focus: false,
    raw: { id: "panel-table", name: "Entries", kind: "table", source },
  };
  return {
    ...declaredLayout("Entries", id),
    spec: {
      format: 2,
      id,
      name: "Entries",
      docks: [],
      root: { node_type: "tabs", id: "root", panels: [entry] },
    },
  };
}

function tabbedLayout(name: string): LayoutDocument {
  const document = declaredLayout(name);
  const rootNode = document.spec.root;
  if (rootNode.node_type !== "tabs") throw new Error("test layout must have tabs at its root");
  return {
    ...document,
    spec: {
      ...document.spec,
      root: {
        ...rootNode,
        panels: [...rootNode.panels, {
          id: "panel-record",
          name: "entry",
          kind: "record",
          follow_focus: true,
          raw: {},
        }],
      },
    },
  };
}

function resizableLayout(): LayoutDocument {
  const left = {
    id: "panel-left",
    name: "Alpha",
    kind: "editor" as const,
    follow_focus: true,
    raw: {},
  };
  const right = {
    id: "panel-right",
    name: "Bravo",
    kind: "editor" as const,
    follow_focus: true,
    raw: {},
  };
  return {
    spec: {
      format: 2,
      id: "alpha",
      name: "Alpha",
      docks: [],
      root: {
        node_type: "split",
        id: "root",
        direction: "row",
        children: [
          { weight: 0.5, node: { node_type: "tabs", id: "left", panels: [left] } },
          { weight: 0.5, node: { node_type: "tabs", id: "right", panels: [right] } },
        ],
      },
    },
    hash: "initial-hash",
    read_only: false,
    diagnostics: [],
    raw: {
      format: 2,
      id: "alpha",
      name: "Alpha",
      root: {
        type: "row",
        weights: [0.5, 0.5],
        children: [{ tabs: [left] }, { tabs: [right] }],
      },
    },
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  document.documentElement.style.setProperty("--dock-resize-step", "16px");
  savedViewPanelMock.capture.mockReset();
  boardPanelMock.capture.mockReset();
  canvasPanelMock.capture.mockReset();
  noteViewMock.read = undefined;
  hostMock.layoutSave.mockReset();
  localStorage.clear();
  restoreSidebarState(280, false);
  setState({ info: null, vaultKey: null, readOnly: false, error: null, layoutRegistry: null, activeLayoutId: null, workspaceStateLoadedFor: null, noteIdentityVersion: 0, problemsVersion: 0 });
  hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: null, active_tabs: {}, panel_views: {} });
  hostMock.workspaceStateWrite.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: null, active_tabs: {}, panel_views: {} });
  hostMock.noteIdentityPath.mockResolvedValue(null);
  hostMock.workspaceProblems.mockResolvedValue([]);
  dock.resizeCallback = undefined;
  dock.layoutCallback = undefined;
  dock.activePanelCallback = undefined;
  dock.moveCallback = undefined;
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: ResizeObserverCallback) { dock.resizeCallback ??= callback; }
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  makeDock();
});

afterEach(() => {
  selectorDispose?.();
  selectorDispose = undefined;
  dispose?.();
  root?.remove();
  document.documentElement.style.removeProperty("--dock-resize-step");
  vi.unstubAllGlobals();
});

const showProblems = () => commandsForCurrentWorkspace().find((command) => command.id === "show-problems")!.run();

describe("fallback workspace", () => {
  it("renders two labeled regions when no layouts are declared, and a third for Problems", () => {
    setState({ layoutRegistry: { layouts: [], diagnostics: [] }, activeLayoutId: null });
    mount(480, 600);

    expect([...root.querySelectorAll('[role="region"], [role="main"]')].map((region) => region.getAttribute("aria-label"))).toEqual([
      "Dock left",
      "Editor",
    ]);
    showProblems();
    // Both sides fold by themselves here, and open when asked (REQ-WRK-28).
    const columns = () => root.querySelector<HTMLElement>("[data-part=shell]")!.style.gridTemplateColumns;
    expect(columns()).toBe("var(--dock-strip-size) minmax(0, 1fr) var(--dock-strip-size)");
    for (const side of ["left", "problems"]) root.querySelector<HTMLButtonElement>(`[aria-label="Open dock ${side}"]`)!.click();
    const dockWidths = [...columns().matchAll(/([\d.]+)%/g)]
      .map(([, width]) => Number(width));
    expect(dockWidths).toHaveLength(2);
    expect(dockWidths[0]! + dockWidths[1]!).toBeLessThan(100);
  });

  it("has one main landmark outside any other, and the folder's name as its heading", () => {
    setState({ layoutRegistry: { layouts: [], diagnostics: [] }, activeLayoutId: null, info: { name: "Alpha", root: "/vault" } as never });
    mount(1000, 600);

    const main = root.querySelector<HTMLElement>('[role="main"]')!;
    expect(root.querySelectorAll('main, [role="main"]')).toHaveLength(1);
    expect(main.dataset.part === "main").toBe(true);
    expect(main.parentElement!.closest('section, main, nav, aside, [role="region"]')).toBeNull();
    const headings = root.querySelectorAll("h1");
    expect(headings).toHaveLength(1);
    expect(main.contains(headings[0]!)).toBe(true);
    expect(headings[0]!.textContent).toBe("Alpha");
    expect(headings[0]!.hidden).toBe(false);

    setState("info", null);
    expect(headings[0]!.hidden).toBe(true);
  });

  it("keeps a center editor share when both fallback docks are resized to their individual maximum", () => {
    setState({ layoutRegistry: { layouts: [], diagnostics: [] }, activeLayoutId: null });
    mount(1000, 600);
    showProblems();

    for (const [dockId, delta] of [["left", 220], ["problems", -220]] as const) {
      const sash = root.querySelector<HTMLElement>(`[data-dock-id="${dockId}"] [data-part=dock-sash]`)!;
      Object.defineProperty(sash, "setPointerCapture", { configurable: true, value: vi.fn() });
      const pointerDown = new MouseEvent("pointerdown", { bubbles: true, clientX: 100 });
      Object.defineProperty(pointerDown, "pointerId", { value: 1 });
      sash.dispatchEvent(pointerDown);
      sash.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 100 + delta }));
      sash.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    }

    const tracks = root.querySelector<HTMLElement>("[data-part=shell]")!.style.gridTemplateColumns;
    const dockShares = [...tracks.matchAll(/([\d.]+)%/g)].map(([, width]) => Number(width));
    expect(dockShares).toHaveLength(2);
    const editorShare = 100 - dockShares[0]! - dockShares[1]!;
    expect(editorShare).toBeGreaterThanOrEqual(100 / 3 - 0.01);

    const sashes = ["left", "problems"].map((dockId) => root.querySelector<HTMLElement>(`[data-dock-id="${dockId}"] [data-part=dock-sash]`)!);
    expect(sashes.every((sash) => Number(sash.getAttribute("aria-valuemax")) < 50)).toBe(true);
    sashes[0]!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    sashes[1]!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
    expect(sashes.every((sash) => Number(sash.getAttribute("aria-valuenow")) <= Number(sash.getAttribute("aria-valuemax")))).toBe(true);
  });

  it("keeps the left fallback sash movable at a narrow workspace width", () => {
    mount(480, 600);

    const sash = root.querySelector<HTMLElement>('[data-dock-id="left"] [data-part=dock-sash]')!;
    const startingSize = Number(sash.getAttribute("aria-valuenow"));
    sash.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));

    const smallerSize = Number(sash.getAttribute("aria-valuenow"));
    expect(smallerSize).toBeLessThan(startingSize);
    sash.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(Number(sash.getAttribute("aria-valuenow"))).toBe(startingSize);
  });

  it("draws a floating piece over the spaces and brings its panel forward when asked", async () => {
    const layout = declaredLayout("Alpha");
    layout.spec.floating = [{
      place: { x: 8, y: 12, width: 240, height: 160, anchor: "top-right", bare: false },
      root: {
        node_type: "tabs",
        id: "alpha:/floating/0",
        panels: [
          { id: "piece-heading", name: "Topic", kind: "heading", text: "Topic", raw: {} },
          { id: "piece-buttons", name: "Actions", kind: "buttons", items: [], raw: {} },
        ],
      },
    }];
    setState({ activeLayoutId: layout.spec.id, layoutRegistry: { layouts: [layout], diagnostics: [] } });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const piece = root.querySelector<HTMLElement>("[data-floating]")!;
    expect(piece.dataset).toMatchObject({ part: "space", spaceId: "alpha:/floating/0" });
    expect(piece.querySelector("[data-part=heading]")?.textContent).toBe("Topic");
    const event = new CustomEvent("panel:show", { detail: { kind: "buttons" }, cancelable: true });
    window.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(piece.querySelector('[role=tab][aria-selected="true"]')?.textContent).toBe("Actions");
  });

  it("keeps the fallback available when every declared layout is invalid", () => {
    setState({
      layoutRegistry: {
        layouts: [],
        diagnostics: [{
          path: ".notes-app/layouts/item.json",
          code: "layout_file_invalid",
          message: "The layout is invalid.",
        }],
      },
      activeLayoutId: null,
    });
    mount(1000, 600);

    expect([...root.querySelectorAll('[role="region"], [role="main"]')].map((region) => region.getAttribute("aria-label"))).toEqual([
      "Dock left",
      "Editor",
    ]);
    expect(dock.api.addPanel).toHaveBeenCalledWith(expect.objectContaining({
      id: "fallback-note",
      component: "note",
    }));
    expect(projectedDockPanel("left", "fallback-file-tree")).toBeDefined();
    expect(state.layoutRegistry?.diagnostics[0]?.path).toBe(".notes-app/layouts/item.json");
  });

  it("keeps the fallback's files reachable while their dock is folded", () => {
    setState({ layoutRegistry: { layouts: [], diagnostics: [] }, activeLayoutId: null });
    mount(1000, 600);

    const dockRegion = root.querySelector<HTMLElement>('[data-dock-id="left"]')!;
    const foldButton = dockRegion.querySelector<HTMLButtonElement>("[data-part=dock-fold]")!;
    foldButton.click();
    expect(dockRegion.querySelector("[data-part=dock-strip-item]")?.getAttribute("aria-label")).toBe("Files");
    foldButton.click();
    expect(dockRegion.hasAttribute("data-folded")).toBe(false);
  });

  it("mounts fallback panels in their areas with accessible, keyboard-resizable docks", () => {
    mount(1000, 600);

    expect(dock.createDockview.mock.calls[0][1]).toEqual(expect.objectContaining({
      createGroupDragGhostComponent: expect.any(Function),
    }));
    expect(sidebarHidden()).toBe(false);
    expect(dock.resizeCallback).toBeDefined();
    expect(dock.api.addPanel).toHaveBeenCalledOnce();
    expect(dock.api.addPanel).toHaveBeenCalledWith(expect.objectContaining({
      id: "fallback-note",
      component: "note",
      params: { followFocus: false },
    }));
    expect(projectedDockPanel("left", "fallback-file-tree")).toEqual(expect.objectContaining({ contentComponent: "file-tree" }));
    expect(dock.api.layout).toHaveBeenCalledWith(1000, 600);
    expect(sidebarWidth()).toBe(280);

    const sash = root.querySelector<HTMLElement>('[data-dock-id="left"] [data-part=dock-sash]')!;
    expect(sash.getAttribute("role")).toBe("separator");
    expect(sash.getAttribute("aria-orientation")).toBe("vertical");
    expect(sash.getAttribute("aria-valuenow")).toBe("28");
    sash.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(sidebarWidth()).toBe(296);
    expect(sash.getAttribute("aria-valuenow")).toBe("30");

    toggleSidebar();
    expect(root.querySelector('[data-dock-id="left"]')?.hasAttribute("data-folded")).toBe(true);
    toggleSidebar();
    expect(root.querySelector('[data-dock-id="left"]')?.hasAttribute("data-folded")).toBe(false);
  });

  it("cannot close a fallback panel, by button or by key", async () => {
    mount(1000, 600);
    const shell = root.querySelector<HTMLElement>("[data-part=shell]")!;
    const main = root.querySelector<HTMLElement>("[data-part=main]")!;
    expect(shell.hasAttribute("data-fallback")).toBe(true); // workspace.css hides close buttons in all fallback areas
    const areas = [
      main,
      root.querySelector<HTMLElement>('[data-dock-id="left"] [data-part=dock-root]')!,
    ];
    const seen = areas.map((area) => {
      const tab = document.createElement("div");
      tab.className = "dv-tab";
      const closeAction = document.createElement("div");
      closeAction.className = "dv-default-tab-action";
      tab.append(closeAction);
      area.append(tab);
      const listener = vi.fn();
      tab.addEventListener("keydown", listener);
      const press = (key: string) => tab.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
      press("Delete");
      press("Backspace");
      return { listener, press };
    });
    expect(shell.querySelectorAll(".dv-tab .dv-default-tab-action")).toHaveLength(2);
    expect(seen.every(({ listener }) => listener.mock.calls.length === 0)).toBe(true);
    seen[0]!.press("ArrowRight");
    expect(seen[0]!.listener).toHaveBeenCalledOnce();

    const alphaLayout = declaredLayout("Alpha");
    setState({ activeLayoutId: alphaLayout.spec.id, layoutRegistry: { layouts: [alphaLayout], diagnostics: [] } });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(shell.hasAttribute("data-fallback")).toBe(false);
    expect(main.hasAttribute("data-fallback")).toBe(false);
  });

  it("protects and rebuilds the fallback editor while a removed layout waits for the registry", async () => {
    dock.api.toJSON.mockReturnValue({
      grid: {
        root: { type: "leaf", size: 600, data: { id: "fallback-group", views: ["fallback-note"] } },
        width: 1000,
        height: 600,
        orientation: Orientation.HORIZONTAL,
      },
      panels: {
        "fallback-note": { id: "fallback-note", contentComponent: "note", title: "Note", params: { followFocus: false } },
      },
    });
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: "removed-layout",
      active_tabs: {},
      panel_views: {},
    });
    setState({ vaultKey: "Alpha", layoutRegistry: null, activeLayoutId: null });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const shell = root.querySelector<HTMLElement>("[data-part=shell]")!;
    const main = root.querySelector<HTMLElement>("[data-part=main]")!;
    expect(state.activeLayoutId).toBe("removed-layout");
    expect(shell.hasAttribute("data-fallback")).toBe(true);
    expect([...root.querySelectorAll('[role="region"], [role="main"]')].map((region) => region.getAttribute("aria-label"))).toEqual([
      "Dock left",
      "Editor",
    ]);
    const tab = document.createElement("div");
    tab.className = "dv-tab";
    const closeAction = document.createElement("button");
    closeAction.className = "dv-default-tab-action";
    tab.append(closeAction);
    main.append(tab);
    const removeKey = new KeyboardEvent("keydown", { key: "Delete", bubbles: true, cancelable: true });
    tab.dispatchEvent(removeKey);
    expect(removeKey.defaultPrevented).toBe(true);

    // Model an editor removed before this startup guard was active.
    dock.api.getPanel.mockReturnValue(undefined);
    setState("layoutRegistry", { layouts: [], diagnostics: [] });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBeNull();
    expect(dock.api.fromJSON.mock.calls.at(-1)?.[0].panels["fallback-note"]?.contentComponent).toBe("note");
  });

  it("keeps the workspace on the page while one panel waits for a reply", () => {
    mount(1000, 600);
    const createComponent = dock.componentFactory as (input: { name: string }) => { element: HTMLElement; init(): void; dispose(): void };
    dispose?.();
    function Panel() {
      const [reply] = createResource(() => new Promise<string>(() => {}));
      noteViewMock.read = reply;
      const panel = createComponent({ name: "note" });
      panel.init();
      onCleanup(() => panel.dispose());
      return panel.element;
    }
    // As in the app: Dockview builds its panels under the one boundary above the workspace.
    dispose = render(() => <Suspense fallback="blank"><Panel /></Suspense>, root);
    expect(root.querySelector("[data-part=pane-shell]")).not.toBeNull();
    expect(root.textContent).not.toContain("blank");
  });

  it("renders the existing file tree and note view in their fallback panels", async () => {
    mount(1000, 600);
    const createComponent = dock.componentFactory as (input: { name: string }) => { element: HTMLElement; init(options?: { params?: Record<string, unknown> }): void; dispose(): void };
    const fileTree = createComponent({ name: "file-tree" });
    const note = createComponent({ name: "note" });
    const record = createComponent({ name: "record" });
    const view = createComponent({ name: "list" });
    const list = createComponent({ name: "list" });
    const table = createComponent({ name: "table" });
    const board = createComponent({ name: "board" });
    const tree = createComponent({ name: "tree" });
    const canvas = createComponent({ name: "canvas" });
    const declaredNote = createComponent({ name: "note" });
    const declaredRecord = createComponent({ name: "record" });
    const diagnostics = createComponent({ name: "diagnostics" });
    const unavailableNote = createComponent({ name: "note" });
    const unavailableLayout = createComponent({ name: "layout-placeholder" });
    expect(fileTree.element.dataset.part).toBe("pane");
    expect(fileTree.element.dataset.panelKind).toBe("file_tree");
    expect(note.element.dataset.panelKind).toBe("editor");
    expect(record.element.dataset.panelKind).toBe("record");
    expect(view.element.dataset.panelKind).toBe("list");
    expect(list.element.dataset.panelKind).toBe("list");
    expect(table.element.dataset.panelKind).toBe("table");
    expect(board.element.dataset.panelKind).toBe("board");
    expect(diagnostics.element.dataset.panelKind).toBe("diagnostics");
    expect(unavailableLayout.element.dataset.panelKind).toBeUndefined();
    const content = document.createElement("div");
    root.append(content);
    content.append(
      fileTree.element,
      note.element,
      record.element,
      view.element,
      list.element,
      table.element,
      board.element,
      tree.element,
      canvas.element,
      declaredNote.element,
      declaredRecord.element,
      diagnostics.element,
      unavailableNote.element,
      unavailableLayout.element,
    );

    fileTree.init();
    note.init({ params: {} });
    record.init({ params: {} });
    view.init({ params: { source: { view: "Alpha" }, followFocus: false, panelName: "Alpha" } });
    list.init({ params: { source: { tag: "Alpha" }, followFocus: false, panelName: "Bravo" } });
    table.init({ params: { source: { folder: "/" }, followFocus: false, panelName: "item" } });
    board.init({ params: { layoutId: "layout-a", panelId: "panel-board", source: { view: "view-a" }, followFocus: true, panelName: "Board" } });
    tree.init({ params: { layoutId: "layout-a", panelId: "panel-tree", source: { view: "view-a" }, followFocus: false, target: { note: "entry-id" }, panelName: "Tree" } });
    canvas.init({ params: { view: "saved-graph", panelName: "Canvas" } });
    declaredNote.init({ params: { followFocus: true } });
    declaredRecord.init({ params: { followFocus: true } });
    diagnostics.init({ params: { followFocus: true } });
    hostMock.noteIdentityPath.mockResolvedValueOnce("entry.md");
    unavailableNote.init({ params: { followFocus: false, target: { note: "entry-id" } } });
    unavailableLayout.init({ params: { message: "This entry is not readable." } });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(content.querySelector(".sidebar")).not.toBeNull();
    expect(content.querySelector(".note-pane")?.textContent).toBe("Note");
    expect(content.querySelector(".record-panel")?.textContent).toBe("Record");
    expect(content.querySelector(".problems-panel")?.getAttribute("aria-label")).toBe("Problems");
    expect(content.querySelectorAll(".note-pane")).toHaveLength(3);
    expect(content.querySelectorAll(".record-panel")).toHaveLength(2);
    expect(hostMock.noteIdentityPath).toHaveBeenCalledWith("entry-id");
    expect(content.querySelector(".saved-view-test-panel")?.getAttribute("data-source")).toBe("[object Object]");
    expect(content.querySelector(".saved-view-test-panel")?.getAttribute("data-follow-focus")).toBe("false");
    expect(content.querySelectorAll(".saved-view-test-panel[data-kind='list']")).toHaveLength(2);
    expect(content.querySelectorAll(".saved-view-test-panel[data-kind='table']")).toHaveLength(1);
    expect(savedViewPanelMock.capture).toHaveBeenCalledWith(expect.objectContaining({
      kind: "tree",
      target: { note: "entry-id" },
    }));
    expect(content.querySelector<HTMLElement>(".board-test-panel")?.dataset).toMatchObject({
      layoutId: "layout-a",
      panelId: "panel-board",
      followFocus: "true",
      name: "Board",
    });
    expect(boardPanelMock.capture).toHaveBeenCalledWith({
      layoutId: "layout-a",
      panelId: "panel-board",
      followFocus: true,
      name: "Board",
    });
    expect(canvasPanelMock.capture).toHaveBeenCalledWith({
      viewId: "saved-graph",
      vaultKey: "",
      vaultRoot: "",
    });
    expect(canvas.element.querySelector(".canvas-test-panel")).not.toBeNull();
    expect(content.querySelector("[data-part=placeholder] h2")?.textContent).toBe("Unavailable panel");
    expect(content.querySelector("[data-part=placeholder] [role='status']")?.textContent).toBe("This entry is not readable.");

    fileTree.dispose();
    note.dispose();
    record.dispose();
    view.dispose();
    list.dispose();
    table.dispose();
    board.dispose();
    tree.dispose();
    canvas.dispose();
    declaredNote.dispose();
    declaredRecord.dispose();
    diagnostics.dispose();
    unavailableNote.dispose();
    unavailableLayout.dispose();
  });

  it("resolves a pinned note panel through its catalog entity ID", async () => {
    hostMock.noteIdentityPath.mockResolvedValueOnce("entry.md");
    mount(1000, 600);
    const createComponent = dock.componentFactory as (input: { name: string }) => { element: HTMLElement; init(options?: { params?: Record<string, unknown> }): void; dispose(): void };
    const note = createComponent({ name: "note" });
    root.append(note.element);
    note.init({ params: { followFocus: false, target: { note: "entry-id" } } });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(hostMock.noteIdentityPath).toHaveBeenCalledWith("entry-id");
    expect(note.element.querySelector(".note-pane")?.getAttribute("data-path")).toBe("entry.md");
    note.dispose();
  });

  it("resolves a pinned note again after its catalog identity is renamed", async () => {
    hostMock.noteIdentityPath.mockReset()
      .mockResolvedValueOnce("entry.md")
      .mockResolvedValueOnce("group/entry.md");
    setState({ vaultKey: "Alpha", noteIdentityVersion: 0 });
    mount(1000, 600);
    const createComponent = dock.componentFactory as (input: { name: string }) => { element: HTMLElement; init(options?: { params?: Record<string, unknown> }): void; dispose(): void };
    const note = createComponent({ name: "note" });
    root.append(note.element);
    note.init({ params: { followFocus: false, target: { note: "entry-id" } } });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(hostMock.noteIdentityPath).toHaveBeenCalledTimes(1);
    expect(note.element.querySelector(".note-pane")?.getAttribute("data-path")).toBe("entry.md");

    setState("noteIdentityVersion", 1);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(hostMock.noteIdentityPath).toHaveBeenCalledTimes(2);
    expect(hostMock.noteIdentityPath).toHaveBeenLastCalledWith("entry-id");
    expect(note.element.querySelector(".note-pane")?.getAttribute("data-path")).toBe("group/entry.md");
    note.dispose();
  });

  it("does not let an older pinned-path lookup replace the result after a rename", async () => {
    let resolveOldPath!: (path: string | null) => void;
    const oldPath = new Promise<string | null>((resolve) => { resolveOldPath = resolve; });
    hostMock.noteIdentityPath.mockReset()
      .mockReturnValueOnce(oldPath)
      .mockResolvedValueOnce("group/entry.md");
    setState({ vaultKey: "Alpha", noteIdentityVersion: 0 });
    mount(1000, 600);
    const createComponent = dock.componentFactory as (input: { name: string }) => { element: HTMLElement; init(options?: { params?: Record<string, unknown> }): void; dispose(): void };
    const note = createComponent({ name: "note" });
    root.append(note.element);
    note.init({ params: { followFocus: false, target: { note: "entry-id" } } });
    await new Promise((resolve) => setTimeout(resolve, 0));

    setState("noteIdentityVersion", 1);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(note.element.querySelector(".note-pane")?.getAttribute("data-path")).toBe("group/entry.md");

    resolveOldPath("entry.md");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(note.element.querySelector(".note-pane")?.getAttribute("data-path")).toBe("group/entry.md");
    note.dispose();
  });

  it("waits for a measurable workspace before applying the fallback split", async () => {
    mount(0, 0);
    expect(dock.api.layout).not.toHaveBeenCalled();

    Object.defineProperties(dock.workspaceElement!, {
      clientWidth: { configurable: true, value: 900 },
      clientHeight: { configurable: true, value: 500 },
    });
    dock.resizeCallback?.([], {} as ResizeObserver);
    // The observer callback must not lay out what it observes; the layout lands on the next frame.
    expect(dock.api.layout).not.toHaveBeenCalled();
    await new Promise((resolve) => requestAnimationFrame(() => resolve(undefined)));
    expect(dock.api.layout).toHaveBeenCalledWith(900, 500);
    expect(projectedDockPanel("left", "fallback-file-tree")).toBeDefined();
  });

  it("opens the docks once at their saved size, not at the default and then the saved one", async () => {
    let resolveState!: (value: unknown) => void;
    hostMock.workspaceStateRead.mockReturnValue(new Promise((resolve) => { resolveState = resolve; }));
    setState({ vaultKey: "Alpha", readOnly: false });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector('[data-dock-id="left"]')).toBeNull();

    resolveState({ format_version: 4, sidebar_width: 360, sidebar_hidden: false, active_layout_id: null, active_tabs: {}, panel_views: {} });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector('[data-dock-id="left"]')).not.toBeNull();
    expect(sidebarWidth()).toBe(360);
  });

  it("loads and saves sidebar preferences for the active vault", async () => {
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 360, sidebar_hidden: true, active_layout_id: null, active_tabs: {}, panel_views: {} });
    setState({ vaultKey: "Alpha", readOnly: false });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(hostMock.workspaceStateRead).toHaveBeenCalledOnce();
    expect(sidebarWidth()).toBe(360);
    expect(sidebarHidden()).toBe(true);
    expect(root.querySelector('[data-dock-id="left"]')?.hasAttribute("data-folded")).toBe(true);

    toggleSidebar();
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(root.querySelector('[data-dock-id="left"]')?.hasAttribute("data-folded")).toBe(false);
    expect(hostMock.workspaceStateWrite).toHaveBeenCalledWith("Alpha", {
      format_version: 4,
      sidebar_width: 360,
      sidebar_hidden: false,
      active_layout_id: null,
      active_tabs: {},
      panel_views: {},
    });
  });

  it("serializes preference writes so an older resize cannot finish last", async () => {
    setState({ vaultKey: "Alpha", readOnly: false });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    let finishFirst!: () => void;
    const firstWrite = new Promise<void>((resolve) => { finishFirst = resolve; });
    hostMock.workspaceStateWrite.mockImplementationOnce(() => firstWrite).mockResolvedValue({
      format_version: 4,
      sidebar_width: 320,
      sidebar_hidden: false,
      active_layout_id: null,
      active_tabs: {},
      panel_views: {},
    });

    storeSidebarWidth(300);
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).toHaveBeenCalledTimes(1);
    storeSidebarWidth(320);
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).toHaveBeenCalledTimes(1);

    finishFirst();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(hostMock.workspaceStateWrite).toHaveBeenCalledTimes(2);
    expect(hostMock.workspaceStateWrite).toHaveBeenNthCalledWith(2, "Alpha", {
      format_version: 4,
      sidebar_width: 320,
      sidebar_hidden: false,
      active_layout_id: null,
      active_tabs: {},
      panel_views: {},
    });
  });

  it("persists local workspace state in read-only mode and waits for a successful state read", async () => {
    setState({ vaultKey: "Alpha", readOnly: true });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const document = declaredLayout("Alpha");
    setState("layoutRegistry", { layouts: [document], diagnostics: [] });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(state.activeLayoutId).toBe(document.spec.id);
    toggleSidebar();
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      active_layout_id: document.spec.id,
      sidebar_hidden: true,
    }));

    dispose?.();
    root.remove();
    hostMock.workspaceStateRead.mockRejectedValue(new Error("state is unreadable"));
    hostMock.workspaceStateWrite.mockClear();
    setState({ vaultKey: "Bravo", readOnly: false, layoutRegistry: null, activeLayoutId: null });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));
    toggleSidebar();
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).not.toHaveBeenCalled();
  });

  it("projects the selected registry layout, reloads a refreshed document, and returns to fallback", async () => {
    const first = declaredLayout("Alpha");
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: first.spec.id, active_tabs: {}, panel_views: {} });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: first.spec.id,
      layoutRegistry: { layouts: [first], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(dock.api.fromJSON).toHaveBeenCalledTimes(1);
    expect(dock.api.fromJSON.mock.calls[0][0].panels["panel-note"].title).toBe("Alpha");
    expect(dock.api.fromJSON.mock.calls[0][0].panels["panel-note"].contentComponent).toBe("note");

    const edited = { ...declaredLayout("Bravo"), raw: { id: "alpha", root: { tabs: [] } } };
    setState("layoutRegistry", { layouts: [edited], diagnostics: [] });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(2);
    expect(dock.api.fromJSON.mock.calls[1][0].panels["panel-note"].title).toBe("Bravo");

    // A look or a line changes how the layout is drawn, so the panels stay where they are.
    const drawn = { ...edited, hash: "drawn", raw: { id: "alpha", root: { tabs: [], look: "quiet" } } };
    setState("layoutRegistry", { layouts: [drawn], diagnostics: [] });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(2);

    setState("activeLayoutId", null);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(3);
    expect(dock.api.fromJSON.mock.calls[2][0].panels["fallback-note"]?.contentComponent).toBe("note");
  });

  it("opens in the layout the folder names, however late this device's saved state arrives", async () => {
    const named = declaredLayout("Alpha");
    const other = { ...named, spec: { ...named.spec, id: "bravo" }, raw: { id: "bravo" } };
    let answer!: (value: unknown) => void;
    hostMock.workspaceStateRead.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    setState({ vaultKey: "Alpha", readOnly: false, activeLayoutId: null, layoutRegistry: null });
    mount(1000, 600);
    // The list of layouts comes first, and picks the folder's.
    setState({ layoutRegistry: { default: named.spec.id, layouts: [named, other], diagnostics: [] }, activeLayoutId: named.spec.id });
    answer({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: null, active_tabs: {}, panel_views: {} });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBe(named.spec.id);
  });

  it("returns to the code fallback when the selected layout becomes unreadable", async () => {
    const document = declaredLayout("Alpha");
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
      panel_views: {},
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(1);

    setState("layoutRegistry", {
      layouts: [],
      diagnostics: [{
        path: ".notes-app/layouts/Alpha.json",
        code: "layout_file_invalid",
        message: "Layout nesting exceeds the 32-level limit.",
      }],
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(dock.api.fromJSON).toHaveBeenCalledTimes(2);
    expect(dock.api.fromJSON.mock.calls[1][0].panels["fallback-note"]?.contentComponent).toBe("note");
    expect(state.activeLayoutId).toBeNull();
    expect(state.notice).toContain("no longer available");
    expect(hostMock.layoutSave).not.toHaveBeenCalled();
  });

  it("stores resized split weights in device-local workspace state", async () => {
    const document = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {}, panel_views: {} });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(1);

    const firstSnapshot = JSON.parse(JSON.stringify(dock.api.fromJSON.mock.calls[0][0])) as SerializedDockview;
    const firstChildren = firstSnapshot.grid.root.data as Array<{ size: number }>;
    firstChildren[0].size = 600;
    firstChildren[1].size = 400;
    dock.api.toJSON.mockReturnValue(firstSnapshot);
    dock.layoutCallback?.({ reasons: new Set(["geometry"]) });

    const finalSnapshot = JSON.parse(JSON.stringify(firstSnapshot)) as SerializedDockview;
    const finalChildren = finalSnapshot.grid.root.data as Array<{ size: number }>;
    finalChildren[0].size = 700;
    finalChildren[1].size = 300;
    dock.api.toJSON.mockReturnValue(finalSnapshot);
    dock.layoutCallback?.({ reasons: new Set(["geometry"]) });
    await new Promise((resolve) => setTimeout(resolve, 500));

    expect(hostMock.layoutSave).not.toHaveBeenCalled();
    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      split_weights: { alpha: { root: { left: expect.closeTo(0.7, 10), right: expect.closeTo(0.3, 10) } } },
    }));
    expect(state.layoutRegistry?.layouts[0].hash).toBe("initial-hash");
    const savedRoot = state.layoutRegistry?.layouts[0].spec.root;
    expect(savedRoot?.node_type).toBe("split");
    if (savedRoot?.node_type === "split") {
      expect(savedRoot.children[0].weight).toBe(0.5);
      expect(savedRoot.children[1].weight).toBe(0.5);
    }
  });

  it("persists a keyboard sash resize without a Dockview geometry event", async () => {
    const document = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {}, panel_views: {} });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const snapshot = JSON.parse(JSON.stringify(dock.api.fromJSON.mock.calls[0][0])) as SerializedDockview;
    const children = snapshot.grid.root.data as Array<{ size: number }>;
    children[0].size = 600;
    children[1].size = 400;
    dock.api.toJSON.mockReturnValue(snapshot);

    const split = globalThis.document.createElement("div");
    split.className = "dv-split-view-container dv-horizontal";
    const sash = globalThis.document.createElement("div");
    sash.className = "dv-sash";
    split.append(sash);
    dock.workspaceElement!.append(split);
    await new Promise((resolve) => setTimeout(resolve, 0));

    sash.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "ArrowRight" }));
    await new Promise((resolve) => setTimeout(resolve, 550));

    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      split_weights: { alpha: { root: { left: expect.closeTo(0.6, 10), right: expect.closeTo(0.4, 10) } } },
    }));
  });

  it("persists a root pointer sash resize without a Dockview geometry event", async () => {
    const layout = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: layout.spec.id, active_tabs: {}, panel_views: {} });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: layout.spec.id,
      layoutRegistry: { layouts: [layout], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const snapshot = JSON.parse(JSON.stringify(dock.api.fromJSON.mock.calls[0][0])) as SerializedDockview;
    const children = snapshot.grid.root.data as Array<{ size: number }>;
    children[0]!.size = 600;
    children[1]!.size = 400;
    dock.api.toJSON.mockReturnValue(snapshot);

    const split = globalThis.document.createElement("div");
    split.className = "dv-split-view-container dv-horizontal";
    const sash = globalThis.document.createElement("div");
    sash.className = "dv-sash";
    split.append(sash);
    dock.workspaceElement!.append(split);
    await new Promise((resolve) => setTimeout(resolve, 0));

    sash.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientX: 0 }));
    document.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 24 }));
    document.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 550));

    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      split_weights: { alpha: { root: { left: expect.closeTo(0.6, 10), right: expect.closeTo(0.4, 10) } } },
    }));
  });

  it("keeps split resizes from separate areas when their debounce windows overlap", async () => {
    const layout = resizableLayout();
    layout.spec.root = { ...layout.spec.root, id: "α-root" };
    layout.spec.docks = [{
      id: "left",
      side: "left",
      size: 0.2,
      strip: "folded",
    hidden: false,
      root: {
        node_type: "split",
        id: "β-dock",
        direction: "column",
        children: [
          { weight: 0.5, node: { node_type: "tabs", id: "item-group", panels: [{ id: "item-panel", name: "item", kind: "editor", follow_focus: true, raw: {} }] } },
          { weight: 0.5, node: { node_type: "tabs", id: "entry-group", panels: [{ id: "entry-panel", name: "entry", kind: "editor", follow_focus: true, raw: {} }] } },
        ],
      },
    }];
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: layout.spec.id, active_tabs: {}, panel_views: {} });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: layout.spec.id,
      layoutRegistry: { layouts: [layout], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const rootSnapshot = JSON.parse(JSON.stringify(dock.api.fromJSON.mock.calls[0][0])) as SerializedDockview;
    const rootChildren = rootSnapshot.grid.root.data as Array<{ size: number }>;
    rootChildren[0]!.size = 600;
    rootChildren[1]!.size = 400;
    dock.api.toJSON.mockReturnValue(rootSnapshot);

    const dockArea = dock.areaApis[0];
    if (!dockArea) throw new Error("Expected a declared dock area.");
    const dockSnapshot = JSON.parse(JSON.stringify(dockArea.api.fromJSON.mock.calls[0][0])) as SerializedDockview;
    const dockChildren = dockSnapshot.grid.root.data as Array<{ size: number }>;
    dockChildren[0]!.size = 750;
    dockChildren[1]!.size = 250;
    dockArea.api.toJSON.mockReturnValue(dockSnapshot);

    const addSash = (container: HTMLElement) => {
      const split = globalThis.document.createElement("div");
      split.className = "dv-split-view-container dv-horizontal";
      const sash = globalThis.document.createElement("div");
      sash.className = "dv-sash";
      split.append(sash);
      container.append(split);
      return sash;
    };
    const rootSash = addSash(dock.workspaceElement!);
    const dockSash = addSash(dockArea.element);
    await new Promise((resolve) => setTimeout(resolve, 0));

    for (const sash of [rootSash, dockSash]) {
      sash.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
      document.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    }
    await new Promise((resolve) => setTimeout(resolve, 550));

    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      split_weights: {
        alpha: {
          "α-root": { left: expect.closeTo(0.6, 10), right: expect.closeTo(0.4, 10) },
          "β-dock": { "item-group": expect.closeTo(0.75, 10), "entry-group": expect.closeTo(0.25, 10) },
        },
      },
    }));
  });

  it("moves a panel to another declared group by keyboard and saves the revision-checked layout", async () => {
    const document = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {}, panel_views: {} });
    hostMock.layoutSave.mockImplementation(async (request: LayoutSaveRequest) => ({
      ...document,
      hash: "moved-hash",
      raw: request.raw,
    }));
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const projected = dock.api.fromJSON.mock.calls[0][0] as SerializedDockview;
    const targetGroup = { id: "right" };
    const moveTo = vi.fn(() => {
      dock.api.toJSON.mockReturnValue({
        grid: {
          root: { type: "leaf", size: 1000, data: { id: "right", views: ["panel-right", "panel-left"] } },
          width: 1000,
          height: 600,
          orientation: Orientation.HORIZONTAL,
        },
        panels: projected.panels,
      } satisfies SerializedDockview);
      dock.moveCallback?.({ panel: { id: "panel-left", title: "Alpha" }, to: { id: "right" } });
    });
    dock.api.getPanel.mockReturnValue({ id: "panel-left", group: { id: "left" }, api: { moveTo } });
    dock.api.getGroup.mockImplementation((id: string) => id === targetGroup.id ? targetGroup : undefined);

    const createComponent = dock.componentFactories[0] as (input: { id: string; name: string }) => {
      element: HTMLElement;
      init(options?: { params?: Record<string, unknown> }): void;
      dispose(): void;
    };
    const content = createComponent({ id: "panel-left", name: "note" });
    root.append(content.element);
    content.init({ params: projected.panels["panel-left"].params as Record<string, unknown> });
    const summary = content.element.querySelector("summary");
    expect(summary?.textContent).toBe("Move to");
    const moveButton = content.element.querySelector<HTMLButtonElement>("[data-part=pane-move] button");
    expect(moveButton?.textContent).toBe("Group 2");
    moveButton?.click();
    expect(moveTo).toHaveBeenCalledWith({ group: targetGroup, position: "center" });

    await new Promise((resolve) => setTimeout(resolve, 260));
    expect(hostMock.layoutSave).toHaveBeenCalledTimes(1);
    const request = hostMock.layoutSave.mock.calls[0][0] as LayoutSaveRequest;
    expect(request.expected_hash).toBe("initial-hash");
    const raw = request.raw as { root: { children: Array<{ tabs: Array<{ id: string }> }> } };
    expect(raw.root.children[0].tabs).toEqual([]);
    expect(raw.root.children[1].tabs.map((panel) => panel.id)).toEqual(["panel-right", "panel-left"]);
    expect(state.notice).toBe("Moved Alpha to Group 2.");
    content.dispose();
  });

  it("keeps a pending root panel move when a dock split is resized", async () => {
    const document = dockedLayout();
    const rootLayout = resizableLayout();
    document.spec.root = rootLayout.spec.root;
    document.raw = {
      ...(rootLayout.raw as Record<string, unknown>),
      docks: (document.raw as { docks: Record<string, unknown> }).docks,
    };
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {}, panel_views: {} });
    hostMock.layoutSave.mockImplementation(async (request: LayoutSaveRequest) => ({
      ...document,
      hash: "moved-hash",
      raw: request.raw,
    }));
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const projected = dock.api.fromJSON.mock.calls[0][0] as SerializedDockview;
    dock.api.toJSON.mockReturnValue({
      grid: {
        root: { type: "leaf", size: 1000, data: { id: "right", views: ["panel-right", "panel-left"] } },
        width: 1000,
        height: 600,
        orientation: Orientation.HORIZONTAL,
      },
      panels: projected.panels,
    } satisfies SerializedDockview);
    dock.moveCallback?.({ panel: { id: "panel-left", title: "Alpha" }, to: { id: "right" } });

    const dockArea = dock.areaApis.find(({ element }) =>
      element.closest("[data-dock-id]")?.getAttribute("data-dock-id") === "left");
    if (!dockArea) throw new Error("Expected a declared dock area.");
    const split = globalThis.document.createElement("div");
    split.className = "dv-split-view-container dv-horizontal";
    const sash = globalThis.document.createElement("div");
    sash.className = "dv-sash";
    split.append(sash);
    dockArea.element.append(split);
    await new Promise((resolve) => setTimeout(resolve, 0));
    dockArea.api.toJSON.mockClear();
    sash.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 300));

    expect(hostMock.layoutSave).toHaveBeenCalledOnce();
    expect(dockArea.api.toJSON).toHaveBeenCalledOnce();
    const request = hostMock.layoutSave.mock.calls[0][0] as LayoutSaveRequest;
    expect(request.expected_hash).toBe("Alpha-hash");
    const raw = request.raw as { root: { children: Array<{ tabs: Array<{ id: string }> }> } };
    expect(raw.root.children[0].tabs).toEqual([]);
    expect(raw.root.children[1].tabs.map((panel) => panel.id)).toEqual(["panel-right", "panel-left"]);
  });

  it("announces a keyboard move into a dock after its layout save succeeds", async () => {
    const document = dockedLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {}, panel_views: {} });
    hostMock.layoutSave.mockImplementation(async (request: LayoutSaveRequest) => ({
      ...document,
      hash: "moved-hash",
      raw: request.raw,
    }));
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const targetGroup = { id: "dock-tabs" };
    const leftDockApi = dock.areaApis.find(({ element }) =>
      element.closest("[data-dock-id]")?.getAttribute("data-dock-id") === "left")?.api;
    dock.api.getPanel.mockImplementation((id: string) => id === "panel-note"
      ? { id, title: "Alpha", group: { id: "root" }, api: { moveTo: vi.fn() } }
      : undefined);
    leftDockApi.getGroup.mockImplementation((id: string) => id === targetGroup.id ? targetGroup : undefined);

    const createComponent = dock.componentFactories[0] as (input: { id: string; name: string }) => {
      element: HTMLElement;
      init(options?: { params?: Record<string, unknown> }): void;
      dispose(): void;
    };
    const content = createComponent({ id: "panel-note", name: "note" });
    root.append(content.element);
    content.init({ params: dock.api.fromJSON.mock.calls[0][0].panels["panel-note"].params as Record<string, unknown> });
    const moveButton = content.element.querySelector<HTMLButtonElement>("[data-part=pane-move] button");
    expect(moveButton?.textContent).toBe("left · Group 1");
    moveButton?.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(hostMock.layoutSave).toHaveBeenCalledOnce();
    const request = hostMock.layoutSave.mock.calls[0][0] as LayoutSaveRequest;
    expect(request.expected_hash).toBe("Alpha-hash");
    const raw = request.raw as { root: { tabs: Array<{ id: string }> }; docks: { left: { tabs: Array<{ id: string }> } } };
    expect(raw.root.tabs).toEqual([]);
    expect(raw.docks.left.tabs.map((panel) => panel.id)).toEqual(["dock-panel", "panel-note"]);
    expect(state.notice).toBe("Moved Alpha to left · Group 1.");
    content.dispose();
  });

  it("keeps local resize state independent of a stale synced layout revision", async () => {
    const document = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {}, panel_views: {} });
    hostMock.layoutSave.mockRejectedValue(new Error("layout_revision_conflict"));
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const snapshot = JSON.parse(JSON.stringify(dock.api.fromJSON.mock.calls[0][0])) as SerializedDockview;
    const children = snapshot.grid.root.data as Array<{ size: number }>;
    children[0].size = 600;
    children[1].size = 400;
    dock.api.toJSON.mockReturnValue(snapshot);
    dock.layoutCallback?.({ reasons: new Set(["geometry"]) });
    await new Promise((resolve) => setTimeout(resolve, 500));

    expect(hostMock.layoutSave).not.toHaveBeenCalled();
    expect(state.layoutRegistry?.layouts[0].hash).toBe("initial-hash");
    expect(state.notice).not.toContain("changed before its resized weights could be saved");
    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      split_weights: { alpha: { root: { left: expect.closeTo(0.6, 10), right: expect.closeTo(0.4, 10) } } },
    }));
  });

  it("persists split resizing in local state when the vault is read-only", async () => {
    const document = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {}, panel_views: {} });
    setState({
      vaultKey: "Alpha",
      readOnly: true,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const snapshot = JSON.parse(JSON.stringify(dock.api.fromJSON.mock.calls[0][0])) as SerializedDockview;
    const children = snapshot.grid.root.data as Array<{ size: number }>;
    children[0].size = 600;
    children[1].size = 400;
    dock.api.toJSON.mockReturnValue(snapshot);
    dock.layoutCallback?.({ reasons: new Set(["geometry"]) });
    await new Promise((resolve) => setTimeout(resolve, 500));

    expect(hostMock.layoutSave).not.toHaveBeenCalled();
    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      split_weights: { alpha: { root: { left: expect.closeTo(0.6, 10), right: expect.closeTo(0.4, 10) } } },
    }));
  });

  it("restores a device-local layout after the registry arrives", async () => {
    const document = declaredLayout("Alpha");
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {}, panel_views: {} });
    setState({ vaultKey: "Alpha", readOnly: false, layoutRegistry: null, activeLayoutId: null });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBe(document.spec.id);
    expect(state.workspaceStateLoadedFor).toBe("Alpha");
    // Until then the built-in layout stands in.
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(1);
    expect(dock.api.fromJSON.mock.calls[0][0].panels["fallback-note"].title).toBe("Note");

    setState("layoutRegistry", { layouts: [document], diagnostics: [] });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(2);
    expect(dock.api.fromJSON.mock.calls[1][0].panels["panel-note"].title).toBe("Alpha");
  });

  it("selects the sole declared layout when there is no stored choice", async () => {
    const document = declaredLayout("Alpha");
    setState({ vaultKey: "Alpha", readOnly: false, layoutRegistry: null, activeLayoutId: null });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBeNull();
    setState("layoutRegistry", { layouts: [document], diagnostics: [] });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBe(document.spec.id);
    expect(dock.api.fromJSON.mock.calls.at(-1)?.[0].panels["panel-note"].title).toBe("Alpha");
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).toHaveBeenCalledWith("Alpha", expect.objectContaining({
      active_layout_id: document.spec.id,
    }));
  });

  it("keeps the fallback when several layouts have no stored choice", async () => {
    const layouts = [declaredLayout("Alpha"), declaredLayout("Bravo", "bravo")];
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      layoutRegistry: { layouts, diagnostics: [] },
      activeLayoutId: null,
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBeNull();
    expect(projectedDockPanel("left", "fallback-file-tree")).toBeDefined();
    expect(hostMock.workspaceStateWrite).not.toHaveBeenCalled();
  });

  it("returns to fallback when a stored layout is gone and several remain", async () => {
    const layouts = [declaredLayout("Alpha"), declaredLayout("Bravo", "bravo")];
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: "removed-layout",
      active_tabs: {},
      panel_views: {},
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      layoutRegistry: { layouts, diagnostics: [] },
      activeLayoutId: null,
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBeNull();
    expect(state.workspaceStateLoadedFor).toBe("Alpha");
    expect(projectedDockPanel("left", "fallback-file-tree")).toBeDefined();
  });

  it("persists layout selection with the per-vault workspace preferences", async () => {
    const document = declaredLayout("Alpha");
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    setState("activeLayoutId", document.spec.id);
    await new Promise((resolve) => setTimeout(resolve, 250));

    expect(hostMock.workspaceStateWrite).toHaveBeenCalledWith("Alpha", expect.objectContaining({
      active_layout_id: document.spec.id,
    }));
  });

  it("hides empty docks without reserving an edge track", async () => {
    const document = emptyDockedLayout();
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
      panel_views: {},
      folded_docks: {},
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const shell = root.querySelector<HTMLElement>("[data-part=shell]");
    expect(root.querySelector("[data-dock-id]")).toBeNull();
    expect(shell?.style.gridTemplateColumns).toBe("0px minmax(0, 1fr) 0px");
    expect(dock.api.fromJSON.mock.calls.at(-1)?.[0].grid.width).toBe(1000);
  });

  it("keeps the active layout when its main root is empty but a dock has panels", async () => {
    const document = emptyRootDockedLayout();
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
      panel_views: {},
      folded_docks: {},
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBe(document.spec.id);
    expect(root.querySelector<HTMLElement>("[data-part=main]")?.hidden).toBe(true);
    expect(root.querySelector("[data-dock-id='left']")).not.toBeNull();
    expect(dock.api.clear).toHaveBeenCalledOnce();
  });

  it("returns to the code fallback when neither the root nor any dock has visible panels", async () => {
    const document = emptyRootDockedLayout();
    document.spec.docks = [];
    (document.raw as { docks: Record<string, unknown> }).docks = {};
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
      panel_views: {},
      folded_docks: {},
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBeNull();
    expect(projectedDockPanel("left", "fallback-file-tree")).toBeDefined();
  });

  it("persists folded dock state in device-local workspace preferences", async () => {
    const document = dockedLayout();
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
      panel_views: {},
      folded_docks: {},
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    root.querySelector<HTMLButtonElement>('[aria-label="Fold dock left"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 250));

    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      folded_docks: { alpha: { left: true } },
    }));
  });

  it("skips a pending layout transition before applying a dock command", async () => {
    const document = dockedLayout();
    const nextDocument = dockedLayout("bravo");
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
      panel_views: {},
      folded_docks: {},
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document, nextDocument], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    let pendingUpdate: (() => void) | undefined;
    const dockElement = root.querySelector<HTMLElement>('[data-dock-id="left"]')!;
    const skipTransition = vi.fn(() => {
      expect(dockElement.hasAttribute("data-folded")).toBe(false);
    });
    const startViewTransition = vi.fn((update: () => void) => {
      pendingUpdate = update;
      return { skipTransition };
    });
    Object.defineProperty(root.querySelector("[data-part=shell]"), "startViewTransition", {
      configurable: true,
      value: startViewTransition,
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    const selectorRoot = globalThis.document.createElement("div");
    globalThis.document.body.append(selectorRoot);
    selectorDispose = render(() => (
      <ActiveLayoutSelect
        layouts={[document, nextDocument]}
        activeId={document.spec.id}
        onChange={(id) => setState("activeLayoutId", id)}
      />
    ), selectorRoot);
    const select = selectorRoot.querySelector<HTMLSelectElement>("select")!;
    select.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    select.value = nextDocument.spec.id;
    select.dispatchEvent(new Event("change", { bubbles: true }));
    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(state.activeLayoutId).toBe(document.spec.id);

    const command = commandsForCurrentWorkspace().find((candidate) => candidate.id === "dock.toggle.left");
    expect(command).toBeDefined();
    command!.run();

    expect(skipTransition).toHaveBeenCalledOnce();
    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(dockElement.hasAttribute("data-folded")).toBe(true);
    pendingUpdate!();
    expect(state.activeLayoutId).toBe(nextDocument.spec.id);
  });

  it("drops folded dock preferences when their layout or dock declaration disappears", async () => {
    const document = dockedLayout();
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
      panel_views: {},
      folded_docks: {
        removed_layout: { left: true },
        alpha: { left: true, "removed-dock": true },
      },
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 250));

    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      folded_docks: { alpha: { left: true } },
    }));
  });

  it("drops saved sizes for removed docks, splits, and child panes", async () => {
    const document = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
      panel_views: {},
      dock_sizes: { obsolete: { left: 0.2 }, alpha: { left: 0.25 } },
      split_weights: {
        obsolete: { root: { left: 0.5, right: 0.5 } },
        alpha: {
          root: { left: 0.4, right: 0.6, removed_child: 0.5 },
          removed_split: { left: 0.5 },
        },
      },
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 300));

    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      split_weights: { alpha: { root: { left: 0.4, right: 0.6 } } },
    }));
    expect(hostMock.workspaceStateWrite.mock.lastCall?.[1]).not.toHaveProperty("dock_sizes");
  });

  it("does not carry a pending dock size from one layout into another", async () => {
    const alpha = dockedLayout("alpha");
    const bravo = dockedLayout("bravo");
    const rightDock: LayoutDock = {
      id: "right",
      side: "right",
      size: 0.2,
      strip: "folded",
    hidden: false,
      root: { node_type: "tabs", id: "dock-right-tabs", panels: [{
        id: "right-panel",
        name: "Right",
        kind: "list",
        source: { folder: "/" },
        follow_focus: false,
        raw: { id: "right-panel", name: "Right", kind: "list", source: { folder: "/" } },
      }] },
    };
    bravo.spec.docks.push(rightDock);
    (bravo.raw as { docks: Record<string, unknown> }).docks.right = {
      tabs: [{
        id: "right-panel",
        name: "Right",
        kind: "list",
        source: { folder: "/" },
      }],
    };
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: "alpha",
      active_tabs: {},
      panel_views: {},
      folded_docks: {},
    });
    hostMock.layoutSave.mockImplementation(async (request: LayoutSaveRequest) => ({
      ...(request.id === "bravo" ? bravo : alpha),
      hash: `${request.id}-saved`,
      raw: request.raw,
    }));
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: "alpha",
      layoutRegistry: { layouts: [alpha, bravo], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    root.querySelector<HTMLElement>('[data-dock-id="left"] [role="separator"]')!
      .dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    setState("activeLayoutId", "bravo");
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLElement>('[data-dock-id="right"] [role="separator"]')!
      .dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 600));

    expect(hostMock.layoutSave).not.toHaveBeenCalled();
    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      dock_sizes: {
        alpha: { left: expect.closeTo(0.216, 10) },
        bravo: { right: expect.closeTo(0.216, 10) },
      },
    }));
  });

  it("persists dock sash resizing as a fractional local size", async () => {
    const document = dockedLayout();
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
      panel_views: {},
      folded_docks: {},
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    root.querySelector<HTMLElement>('[data-dock-id="left"] [role="separator"]')!
      .dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 500));

    expect(hostMock.layoutSave).not.toHaveBeenCalled();
    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      dock_sizes: { alpha: { left: expect.closeTo(0.216, 10) } },
    }));
  });

  it("transitions pointer main-pane tabs and ignores keyboard and restored selections", async () => {
    const document = tabbedLayout("Alpha");
    const activeTabs = { [document.spec.id]: { root: "panel-record" } };
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: activeTabs,
      panel_views: {},
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const outgoingPanel = dock.api.addPanel({ id: "panel-record", component: "record" });
    const incomingPanel = dock.api.addPanel({ id: "panel-note", component: "editor" });
    const group = outgoingPanel.group;
    group.id = "root";
    group.activePanel = outgoingPanel;

    let transitionUpdate: (() => void) | undefined;
    const startViewTransition = vi.fn((update: () => void) => {
      transitionUpdate = update;
      return {};
    });
    Object.defineProperty(root.querySelector("[data-part=shell]"), "startViewTransition", {
      configurable: true,
      value: startViewTransition,
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });

    expect(dock.api.fromJSON.mock.calls[0][0].grid.root.data[0].data.activeView).toBe("panel-record");
    hostMock.workspaceStateWrite.mockClear();
    expect(group.activePanel).toBe(outgoingPanel);
    incomingPanel.api.setActive();
    expect(group.activePanel).toBe(incomingPanel);
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).not.toHaveBeenCalled();

    const tab = globalThis.document.createElement("div");
    tab.className = "dv-tab";
    dock.workspaceElement?.append(tab);
    tab.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    group.activePanel = outgoingPanel;
    dock.activePanelCallback?.({ panel: outgoingPanel, origin: "user" });
    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(group.activePanel).toBe(incomingPanel);
    expect(hostMock.workspaceStateWrite).not.toHaveBeenCalled();
    transitionUpdate?.();
    expect(group.activePanel).toBe(outgoingPanel);
    startViewTransition.mockClear();

    tab.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
    group.activePanel = incomingPanel;
    dock.activePanelCallback?.({ panel: incomingPanel, origin: "user" });
    expect(startViewTransition).not.toHaveBeenCalled();
    expect(group.activePanel).toBe(incomingPanel);
    tab.dispatchEvent(new KeyboardEvent("keyup", { key: "ArrowLeft", bubbles: true }));

    tab.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 0 }));
    group.activePanel = outgoingPanel;
    dock.activePanelCallback?.({ panel: outgoingPanel, origin: "user" });
    expect(startViewTransition).not.toHaveBeenCalled();
    await Promise.resolve();

    tab.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    group.activePanel = incomingPanel;
    dock.activePanelCallback?.({ panel: incomingPanel, origin: "user" });
    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(group.activePanel).toBe(outgoingPanel);
    expect(hostMock.workspaceStateWrite).not.toHaveBeenCalled();
    transitionUpdate?.();
    expect(group.activePanel).toBe(incomingPanel);
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).toHaveBeenCalledWith("Alpha", expect.objectContaining({
      active_tabs: { [document.spec.id]: { root: "panel-note" } },
    }));

    tab.dataset.tabPanelId = incomingPanel.id;
    group.activePanel = outgoingPanel;
    dock.activePanelCallback?.({ panel: outgoingPanel, origin: "user" });
    expect(group.activePanel).toBe(incomingPanel);
    tab.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    tab.dispatchEvent(new KeyboardEvent("keyup", { key: "Enter", bubbles: true }));
    transitionUpdate?.();
    expect(group.activePanel).toBe(incomingPanel);
  });

  it("restores panel preferences and keeps reused panel IDs separate by layout", async () => {
    const alpha = declaredTableLayout("alpha");
    const bravo = declaredTableLayout("bravo");
    const panelHash = panelStateHash("table", { folder: "/" }, false, null, null);
    const stored: PanelViewState = {
      panel_hash: panelHash,
      fields: [{ file: "name" }, "status"],
      sort: [{ field: "status", dir: "asc" }],
    };
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: alpha.spec.id,
      active_tabs: {},
      panel_views: { alpha: { "panel-table": stored } },
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: alpha.spec.id,
      layoutRegistry: { layouts: [alpha, bravo], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const createComponent = dock.componentFactory as (input: { name: string }) => {
      element: HTMLElement;
      init(options?: { params?: Record<string, unknown> }): void;
      dispose(): void;
    };
    const alphaParams = (dock.api.fromJSON.mock.calls[0][0] as SerializedDockview).panels["panel-table"].params as Record<string, unknown>;
    const alphaPanel = createComponent({ name: "table" });
    root.append(alphaPanel.element);
    alphaPanel.init({ params: alphaParams });
    await new Promise((resolve) => setTimeout(resolve, 0));
    const alphaProps = savedViewPanelMock.capture.mock.calls.at(-1)?.[0] as {
      layoutId: string;
      panelId: string;
      getPanelPreferences: () => Pick<PanelViewState, "fields" | "sort"> | null;
      onPanelPreferencesChange: (value: Pick<PanelViewState, "fields" | "sort"> | null) => void;
    };
    expect(alphaProps.layoutId).toBe("alpha");
    expect(alphaProps.panelId).toBe("panel-table");
    expect(alphaProps.getPanelPreferences()).toEqual({ fields: stored.fields, sort: stored.sort });

    const bravoPanel = createComponent({ name: "table" });
    root.append(bravoPanel.element);
    bravoPanel.init({ params: { ...alphaParams, layoutId: "bravo" } });
    await new Promise((resolve) => setTimeout(resolve, 0));
    const bravoProps = savedViewPanelMock.capture.mock.calls.at(-1)?.[0] as typeof alphaProps;
    expect(bravoProps.layoutId).toBe("bravo");
    expect(bravoProps.getPanelPreferences()).toBeNull();
    bravoProps.onPanelPreferencesChange({
      fields: [{ file: "name" }, "group"],
      sort: [{ field: "group", dir: "desc" }],
    });
    await new Promise((resolve) => setTimeout(resolve, 250));

    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      panel_views: {
        alpha: { "panel-table": stored },
        bravo: {
          "panel-table": {
            panel_hash: panelHash,
            fields: [{ file: "name" }, "group"],
            sort: [{ field: "group", dir: "desc" }],
          },
        },
      },
    }));
    alphaPanel.dispose();
    bravoPanel.dispose();
  });

  it("drops panel preferences when the panel declaration changes", async () => {
    const document = declaredTableLayout("alpha");
    const stale: PanelViewState = {
      panel_hash: panelStateHash("table", { tag: "Alpha" }, false, null, null),
      fields: [{ file: "name" }, "status"],
      sort: [],
    };
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 4,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: "alpha",
      active_tabs: {},
      panel_views: {
        removed: { "panel-table": stale },
        alpha: { "missing-panel": stale, "panel-table": stale },
      },
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: "alpha",
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 250));

    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({ panel_views: {} }));
  });

  it("persists local panel preference edits in a read-only session", async () => {
    const document = declaredTableLayout("alpha");
    setState({
      vaultKey: "Alpha",
      readOnly: true,
      activeLayoutId: "alpha",
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const createComponent = dock.componentFactory as (input: { name: string }) => {
      element: HTMLElement;
      init(options?: { params?: Record<string, unknown> }): void;
      dispose(): void;
    };
    const params = (dock.api.fromJSON.mock.calls.at(-1)[0] as SerializedDockview).panels["panel-table"].params as Record<string, unknown>;
    const panel = createComponent({ name: "table" });
    root.append(panel.element);
    panel.init({ params });
    await new Promise((resolve) => setTimeout(resolve, 0));
    const props = savedViewPanelMock.capture.mock.calls.at(-1)?.[0] as {
      getPanelPreferences: () => Pick<PanelViewState, "fields" | "sort"> | null;
      onPanelPreferencesChange: (value: Pick<PanelViewState, "fields" | "sort"> | null) => void;
    };
    const preferences: Pick<PanelViewState, "fields" | "sort"> = { fields: [{ file: "name" }], sort: [] };
    props.onPanelPreferencesChange(preferences);

    expect(props.getPanelPreferences()).toEqual(preferences);
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({
      panel_views: {
        alpha: {
          "panel-table": expect.objectContaining({
            fields: preferences.fields,
            sort: preferences.sort,
          }),
        },
      },
    }));
    panel.dispose();
  });

  it("routes a declared canvas panel to its saved view and vault session", async () => {
    const document = declaredLayout("Spatial", "canvas-layout");
    const canvas: LayoutPanelEntry = {
      id: "panel-canvas",
      name: "Spatial",
      kind: "canvas",
      view: "saved-graph",
      raw: { id: "panel-canvas", name: "Spatial", kind: "canvas", view: "saved-graph" },
    };
    document.spec.root = { node_type: "tabs", id: "root", panels: [canvas] };
    setState({
      info: { root: "/vault" } as never,
      vaultKey: "Alpha",
      readOnly: false,
      activeLayoutId: document.spec.id,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const serialized = dock.api.fromJSON.mock.calls.at(-1)?.[0] as SerializedDockview;
    expect(serialized.panels["panel-canvas"]?.contentComponent).toBe("canvas");
    const createComponent = dock.componentFactory as (input: { name: string }) => {
      element: HTMLElement;
      init(options?: { params?: Record<string, unknown> }): void;
      dispose(): void;
    };
    const panel = createComponent({ name: "canvas" });
    root.append(panel.element);
    panel.init({ params: serialized.panels["panel-canvas"]?.params as Record<string, unknown> });

    expect(canvasPanelMock.capture).toHaveBeenCalledWith({
      viewId: "saved-graph",
      vaultKey: "Alpha",
      vaultRoot: "/vault",
    });
    panel.dispose();
  });
});

describe("room to read (REQ-WRK-28)", () => {
  const columns = () => root.querySelector<HTMLElement>("[data-part=shell]")!.style.gridTemplateColumns;

  it("lets one space fill the window, and shows them all again", () => {
    mount(1200, 800);
    showProblems();
    const maximize = vi.fn();
    const exitMaximizedGroup = vi.fn();
    const right = dock.areaApis.find(({ element }) => element.closest("[data-dock-id]")?.getAttribute("data-dock-id") === "problems")!.api;
    Object.assign(right, { exitMaximizedGroup });
    right.getPanel.mockImplementation((id: string) => id === "show-problems" ? { group: { id: "group" }, api: { maximize } } : undefined);
    const before = columns();
    const saves = hostMock.workspaceStateWrite.mock.calls.length;

    toggleFill("show-problems");
    expect(maximize).toHaveBeenCalledOnce();
    expect(columns()).toBe("0px minmax(0, 1fr) 100%");
    expect(filledSpace()).toEqual({ areaId: "problems", groupId: "group" });

    toggleFill();
    expect(exitMaximizedGroup).toHaveBeenCalledOnce();
    expect(columns()).toBe(before);
    expect(hostMock.workspaceStateWrite.mock.calls.length).toBe(saves);
  });

  it("still reaches the main area's spaces after a folder is opened, and after another is", async () => {
    const maximize = vi.fn();
    const exitMaximizedGroup = vi.fn();
    mount(1200, 800);
    Object.assign(dock.api, { exitMaximizedGroup });
    dock.api.getPanel.mockImplementation((id: string) => id === "main-panel" ? { group: { id: "main-group" }, api: { maximize, setActive: vi.fn() } } : undefined);

    for (const [index, vaultKey] of ["Alpha", "Bravo"].entries()) {
      setState({ vaultKey });
      await new Promise((resolve) => setTimeout(resolve, 0));
      toggleFill("main-panel");
      expect(maximize).toHaveBeenCalledTimes(index + 1);
      expect(filledSpace()).toEqual({ areaId: "root", groupId: "main-group" });
      toggleFill();
      expect(filledSpace()).toBeNull();
    }
  });

  it("shows and hides a side from a command, and says when there is none", () => {
    mount(1200, 800);
    toggleSide("left");
    expect(root.querySelector('[aria-label="Open dock left"]')).not.toBeNull();
    toggleSide("left");
    expect(root.querySelector('[aria-label="Fold dock left"]')).not.toBeNull();
    toggleSide("bottom");
    expect(state.notice).toBe("This layout has nothing along the bottom.");
    expect(hostMock.layoutSave).not.toHaveBeenCalled();
  });

  it("folds a side that leaves the middle too narrow, and keeps it open once asked", () => {
    mount(800, 600);
    showProblems();
    expect(root.querySelector('[aria-label="Open dock problems"]')).not.toBeNull();
    expect(root.querySelector('[aria-label="Fold dock left"]')).not.toBeNull();
    root.querySelector<HTMLButtonElement>('[aria-label="Open dock problems"]')!.click();
    expect(root.querySelector('[aria-label="Fold dock problems"]')).not.toBeNull();
  });
});

describe("folding a space (REQ-WRK-28)", () => {
  it("remembers the strip on this device, and opens it when its name is chosen", async () => {
    const document = tabbedLayout("Alpha");
    const [first, second] = (document.spec.root as Extract<LayoutDocument["spec"]["root"], { node_type: "tabs" }>).panels;
    document.spec.root = { node_type: "split", id: "row", direction: "row", children: [
      { weight: 1, node: { node_type: "tabs", id: "one", panels: [first] } },
      { weight: 1, node: { node_type: "tabs", id: "two", panels: [second] } },
    ] };
    setState({ vaultKey: "Alpha", readOnly: false, layoutRegistry: { layouts: [document], diagnostics: [] } });
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: "alpha", active_tabs: {}, panel_views: {} });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const element = globalThis.document.createElement("div");
    element.innerHTML = '<div class="dv-tabs-and-actions-container"><div class="dv-tab"></div></div>';
    root.querySelector("[data-part=main]")!.append(element);
    const group = { id: "two", element, api: { setConstraints: vi.fn(), setHeaderPosition: vi.fn(), setSize: vi.fn() } };
    const leaf = (id: string, view: string) => ({ type: "leaf", size: 500, data: { id, views: [view] } });
    dock.api.toJSON.mockReturnValue({
      grid: { root: { type: "branch", size: 600, data: [leaf("one", first.id!), leaf("two", second.id!)] }, width: 1000, height: 600, orientation: Orientation.HORIZONTAL },
      panels: {},
    });
    dock.api.getPanel.mockImplementation((id: string) => ({ id, group: id === second.id ? group : { id: "one" }, api: { setActive: vi.fn() } }));
    dock.api.getGroup.mockImplementation((id: string) => id === "two" ? group : undefined);
    dock.api.groups = [group];
    dock.api.hasMaximizedGroup = vi.fn(() => false);

    toggleFold(second.id!);
    expect(group.api.setConstraints).toHaveBeenLastCalledWith(expect.objectContaining({ minimumWidth: 36, maximumWidth: 36 }));
    expect(element.hasAttribute("data-space-folded")).toBe(true);
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).toHaveBeenLastCalledWith("Alpha", expect.objectContaining({ folded_spaces: { alpha: { two: true } } }));
    expect(hostMock.layoutSave).not.toHaveBeenCalled();

    element.click();
    expect(element.hasAttribute("data-space-folded")).toBe(true);
    element.querySelector<HTMLElement>(".dv-tab")!.click();
    expect(element.hasAttribute("data-space-folded")).toBe(false);
    expect(group.api.setConstraints).toHaveBeenCalledWith(expect.objectContaining({ minimumWidth: 500, maximumWidth: 500 }));
    expect(group.api.setConstraints).toHaveBeenLastCalledWith(expect.objectContaining({ maximumWidth: Number.MAX_SAFE_INTEGER }));

    // A right click on the tabs or the background offers the same; a field keeps its own menu.
    (group as { activePanel?: { id: string } }).activePanel = { id: second.id! };
    const menuHost = globalThis.document.body.appendChild(globalThis.document.createElement("div"));
    const disposeMenu = render(() => <ContextMenu />, menuHost);
    const rightClick = (target: Element) => {
      const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
      target.dispatchEvent(event);
      return event.defaultPrevented;
    };
    expect(rightClick(element.appendChild(globalThis.document.createElement("input")))).toBe(false);
    expect(rightClick(element.appendChild(globalThis.document.createElement("p")))).toBe(true);
    expect(rightClick(element.querySelector(".dv-tab")!)).toBe(true);
    const items = () => [...globalThis.document.querySelectorAll<HTMLElement>("[data-part=menu-item]")];
    expect(items().map((item) => item.textContent)).toEqual(["Fill the window", "Fold to a strip", "Style this space"]);
    items()[1]!.click();
    expect(element.hasAttribute("data-space-folded")).toBe(true);
    disposeMenu();
    menuHost.remove();
  });
});

describe("a dock that keeps its size (REQ-WRK-29)", () => {
  it("stays as wide in another window, and remembers a drag in pixels on this device", async () => {
    const document = dockedLayout();
    document.spec.docks[0].keep = { width: 240 };
    setState({ vaultKey: "Alpha", readOnly: false, layoutRegistry: { layouts: [document], diagnostics: [] } });
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 4, sidebar_width: 280, sidebar_hidden: false, active_layout_id: "alpha", active_tabs: {}, panel_views: {} });
    mount(1200, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const columns = () => root.querySelector<HTMLElement>("[data-part=shell]")!.style.gridTemplateColumns;
    expect(columns()).toBe("20% minmax(0, 1fr) 0px");

    root.querySelector<HTMLElement>('[data-dock-id="left"] [data-part=dock-sash]')!
      .dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 250));
    const saved = hostMock.workspaceStateWrite.mock.calls.at(-1)![1];
    expect(saved.dock_sizes).toBeUndefined();
    expect(saved.kept_sizes.alpha.left.width).toBeGreaterThan(240);
    expect(hostMock.layoutSave).not.toHaveBeenCalled();
  });
});

describe("bringing a panel forward (REQ-WRK-27)", () => {
  it("opens the folded dock that holds it, and says when there is none", () => {
    mount(1200, 800);
    setState({ layoutRegistry: { layouts: [dockedLayout()], diagnostics: [] }, activeLayoutId: "alpha" });
    const setActive = vi.fn();
    for (const { api } of dock.areaApis) {
      api.getPanel.mockImplementation((id: string) => api.fromJSON.mock.calls.at(-1)?.[0].panels[id]
        ? { api: { setActive: () => setActive(id) } }
        : undefined);
    }
    const ask = (kind: string) => !window.dispatchEvent(new CustomEvent("panel:show", { cancelable: true, detail: { kind } }));
    root.querySelector<HTMLButtonElement>('[aria-label="Fold dock left"]')!.click();
    expect(ask("list")).toBe(true);
    expect(setActive).toHaveBeenCalledWith("dock-panel");
    expect(root.querySelector('[aria-label="Fold dock left"]')).not.toBeNull();
    expect(ask("tags")).toBe(false);
  });
});

describe("reopening closed panels (REQ-WRK-54)", () => {
  it("offers it only once a panel is closed, by command and by right click, and draws the layout again", () => {
    mount(1200, 800);
    setState({ info: { name: "Alpha" } as never, layoutRegistry: { layouts: [dockedLayout()], diagnostics: [] }, activeLayoutId: "alpha" });
    let closed = false;
    for (const api of [dock.api, ...dock.areaApis.map((area) => area.api)]) {
      api.getPanel.mockImplementation((id: string) => !(closed && id === "dock-panel") && api.fromJSON.mock.calls.at(-1)?.[0].panels[id]
        ? { api: { setActive: vi.fn() } }
        : undefined);
    }
    const menuHost = globalThis.document.body.appendChild(globalThis.document.createElement("div"));
    const disposeMenu = render(() => <ContextMenu />, menuHost);
    const offered = () => {
      root.querySelector("[data-part=main]")!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
      return [...globalThis.document.querySelectorAll<HTMLElement>("[data-part=menu-item]")].find((item) => item.textContent === "Reopen closed panels");
    };
    expect(commandListed("panel.reopen")).toBe(false);
    expect(offered()).toBeUndefined();

    closed = true;
    expect(commandListed("panel.reopen")).toBe(true);
    const before = dock.areaApis.length;
    offered()!.click();
    expect(dock.areaApis.length).toBe(before + 1);
    expect(dock.areaApis.at(-1)!.api.fromJSON.mock.calls.at(-1)[0].panels["dock-panel"]).toMatchObject({ title: "Entries" });
    expect(hostMock.layoutSave).not.toHaveBeenCalled();
    disposeMenu();
    menuHost.remove();
  });
});

describe("Show problems (REQ-WRK-07)", () => {
  const PANEL = "show-problems";

  /** Areas answer `getPanel` from the layout they were last given, as Dockview does. */
  function followAreaLayouts() {
    const setActive = vi.fn();
    for (const { api } of dock.areaApis) {
      api.getPanel.mockImplementation((id: string) => api.fromJSON.mock.calls.at(-1)?.[0].panels[id]
        ? { api: { setActive: () => setActive(id) } }
        : undefined);
    }
    return setActive;
  }

  it("gives the fallback a dock at the right for the Problems panel", () => {
    mount(1200, 800);

    showProblems();

    expect(projectedDockPanel("problems", PANEL)).toMatchObject({ contentComponent: "diagnostics", title: "Problems" });
    expect(projectedDockPanel("left", PANEL)).toBeUndefined();
    expect(root.querySelector('[aria-label="Fold dock problems"]')).not.toBeNull();
  });

  it("keeps the panel when a window resize rebuilds the fallback docks", () => {
    mount(1200, 800);
    followAreaLayouts();
    showProblems();
    const before = dock.areaApis.length;

    Object.defineProperty(dock.workspaceElement!, "clientWidth", { configurable: true, value: 900 });
    dock.resizeCallback!([], {} as ResizeObserver);
    return new Promise<void>((resolve) => requestAnimationFrame(() => {
      expect(dock.areaApis.length).toBeGreaterThan(before);
      const right = dock.areaApis.filter(({ element }) => element.isConnected
        && element.closest("[data-dock-id]")?.getAttribute("data-dock-id") === "problems").at(-1)!;
      const applied = right.api.fromJSON.mock.calls.at(-1)![0];
      expect(applied.panels[PANEL]).toBeDefined();
      expect(applied.grid.root.data[0].data.activeView).toBe(PANEL);
      resolve();
    }));
  });

  it("does not report a move when applying the layout with the panel moves a tab", () => {
    mount(1200, 800);
    setState("notice", null);
    followAreaLayouts();
    for (const { api } of dock.areaApis) {
      const moved = (api.onDidMovePanel.mock.calls as unknown[][])[0][0] as (event: unknown) => void;
      api.fromJSON.mockImplementation(() => moved({ panel: { id: "fallback-file-tree", title: "Files" }, to: { id: "group" } }));
    }

    showProblems();

    expect(state.notice).toBeNull();
  });

  it("makes a right dock for a layout without one, which folding closes", () => {
    mount(1200, 800);
    setState({ layoutRegistry: { layouts: [declaredLayout("Alpha")], diagnostics: [] }, activeLayoutId: "alpha" });
    followAreaLayouts();
    showProblems();
    followAreaLayouts();

    expect(projectedDockPanel("problems", PANEL)).toMatchObject({ contentComponent: "diagnostics" });
    root.querySelector<HTMLButtonElement>('[aria-label="Fold dock problems"]')!.click();
    expect(root.querySelector('[data-dock-id="problems"]')).toBeNull();
    expect(hostMock.layoutSave).not.toHaveBeenCalled();
  });

  it("brings a declared Problems panel forward instead of adding another", () => {
    mount(1200, 800);
    const layout = dockedLayout();
    const [left] = layout.spec.docks;
    layout.spec.docks = [{ ...left, root: { node_type: "tabs", id: "dock-tabs", panels: [
      { id: "declared-problems", name: "Problems", kind: "diagnostics", raw: {} },
    ] } }];
    setState({ layoutRegistry: { layouts: [layout], diagnostics: [] }, activeLayoutId: "alpha" });
    const setActive = followAreaLayouts();

    showProblems();

    expect(setActive).toHaveBeenCalledWith("declared-problems");
    expect(root.querySelector('[data-dock-id="problems"]')).toBeNull();
  });
});
