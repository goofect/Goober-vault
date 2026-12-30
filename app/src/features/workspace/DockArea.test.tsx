// @vitest-environment jsdom
import { render } from "solid-js/web";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LayoutDock, LayoutDocument } from "../../host";

const dockMock = vi.hoisted(() => ({ createDockview: vi.fn(), moveCallback: undefined as ((event: { panel: { id: string; title?: string }; to: { id: string } }) => void) | undefined, activeCallback: undefined as ((event: { panel: any; origin: "user" | "api" }) => void) | undefined, api: undefined as any }));
const hostMock = vi.hoisted(() => ({ savedViewRead: vi.fn(), savedViewRun: vi.fn() }));
vi.mock("../../host", () => ({ host: hostMock }));
vi.mock("dockview", () => ({
  Orientation: { HORIZONTAL: "HORIZONTAL", VERTICAL: "VERTICAL" },
  createDockview: (...args: unknown[]) => dockMock.createDockview(...args),
}));

import { DockArea } from "./DockArea";
import { projectLayoutAreas } from "./layoutProjection";
import { attachWorkspaceTransitionRoot } from "./workspaceTransition";
import { setState } from "../../state/vault";

let dispose: (() => void) | undefined;
let detachTransitionRoot: (() => void) | undefined;
let root: HTMLDivElement;
let resizeObserver: typeof ResizeObserver | undefined;

function layout(strip: LayoutDock["strip"] = "folded", includeSecondDockPanel = false): LayoutDocument {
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
        hidden: false,
        root: { node_type: "tabs", id: "dock-tabs", panels: [
          {
            kind: "list", id: "dock-panel", name: "entry", source: { folder: "/" }, follow_focus: false, raw: { icon: "file", badge: { view: "entry-view" } },
          },
          ...(includeSecondDockPanel ? [{
            kind: "list" as const, id: "dock-panel-two", name: "topic", source: { folder: "/" }, follow_focus: false, raw: {},
          }] : []),
        ] },
      }],
    },
    hash: "hash",
    read_only: false,
    diagnostics: [],
    raw: {},
  };
}

function makeApi() {
  const group: any = { id: "dock-tabs", activePanel: undefined };
  const makePanel = (id: string) => {
    let panel: any;
    panel = {
      id,
      group,
      api: {
        setActive: vi.fn(() => {
          group.activePanel = panel;
          dockMock.activeCallback?.({ panel, origin: "api" });
        }),
      },
    };
    return panel;
  };
  const panel = makePanel("dock-panel");
  const secondPanel = makePanel("dock-panel-two");
  group.activePanel = panel;
  const panels = new Map([[panel.id, panel], [secondPanel.id, secondPanel]]);
  return {
    group,
    panels: [...panels.values()],
    fromJSON: vi.fn(),
    layout: vi.fn(),
    getPanel: vi.fn((id: string) => panels.get(id)),
    onDidMovePanel: vi.fn((callback: (event: { panel: { id: string; title?: string }; to: { id: string } }) => void) => {
      dockMock.moveCallback = callback;
      return { dispose: vi.fn() };
    }),
    onDidLayoutChange: vi.fn(() => ({ dispose: vi.fn() })),
    onDidActivePanelChange: vi.fn((callback: (event: { panel: any; origin: "user" | "api" }) => void) => {
      dockMock.activeCallback = callback;
      return { dispose: vi.fn() };
    }),
    dispose: vi.fn(),
    panel,
    secondPanel,
  };
}

function mount(folded: boolean | (() => boolean), strip: LayoutDock["strip"] = "folded", includeSecondDockPanel = false) {
  const source = layout(strip, includeSecondDockPanel);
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
      folded={typeof folded === "function" ? folded() : folded}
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
  setState({ vaultKey: null, activeLayoutId: null });
  detachTransitionRoot?.();
  detachTransitionRoot = undefined;
  if (resizeObserver === undefined) delete (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver;
  else globalThis.ResizeObserver = resizeObserver;
  dockMock.createDockview.mockReset();
  dockMock.moveCallback = undefined;
  dockMock.activeCallback = undefined;
  vi.unstubAllGlobals();
});

describe("D86 dock area", () => {
  it("names the dock and each tab that Dockview draws, for a person's own CSS", () => {
    mount(false);
    const dock = root.querySelector('[data-part="dock"]')!;
    const tab = document.createElement("div");
    tab.className = "dv-tab";
    dockMock.createDockview.mock.calls.at(-1)![0].append(tab);
    dockMock.api.onDidLayoutChange.mock.calls[0][0]({ reasons: new Set() });
    expect(dock.querySelector('[data-part="tab"]')).toBe(tab);
  });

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

    expect(root.querySelector("[data-part=dock-badge]")?.textContent).toBe("6");
    expect(hostMock.savedViewRun.mock.calls.at(-1)?.[0]).not.toHaveProperty("view");
  });

  it("transitions the visible dock tab change but keeps keyboard and API selections immediate", async () => {
    const { api, onActivePanel } = mount(false, "folded", true);
    let transitionUpdate: (() => void) | undefined;
    const startViewTransition = vi.fn((update: () => void) => {
      transitionUpdate = update;
      return {};
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    await Promise.resolve();
    expect(api.group.activePanel).toBe(api.panel);
    api.secondPanel.api.setActive();
    expect(api.group.activePanel).toBe(api.secondPanel);
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(api.group.activePanel).toBe(api.secondPanel);
    expect(onActivePanel).not.toHaveBeenCalled();

    const tab = document.createElement("div");
    tab.className = "dv-tab";
    root.querySelector("[data-part=dock-root]")?.append(tab);
    tab.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    api.group.activePanel = api.panel;
    dockMock.activeCallback?.({ panel: api.panel, origin: "user" });
    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(api.group.activePanel).toBe(api.secondPanel);
    expect(onActivePanel).not.toHaveBeenCalled();
    transitionUpdate?.();
    expect(api.group.activePanel).toBe(api.panel);
    expect(onActivePanel).toHaveBeenCalledWith("dock-left", "dock-tabs", "dock-panel");
    startViewTransition.mockClear();
    onActivePanel.mockClear();
    api.panel.api.setActive.mockClear();
    api.secondPanel.api.setActive.mockClear();

    tab.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    api.group.activePanel = api.secondPanel;
    dockMock.activeCallback?.({ panel: api.secondPanel, origin: "user" });
    expect(startViewTransition).not.toHaveBeenCalled();
    expect(api.group.activePanel).toBe(api.secondPanel);
    tab.dispatchEvent(new KeyboardEvent("keyup", { key: "ArrowRight", bubbles: true }));

    tab.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 0 }));
    api.group.activePanel = api.panel;
    dockMock.activeCallback?.({ panel: api.panel, origin: "user" });
    expect(startViewTransition).not.toHaveBeenCalled();
    await Promise.resolve();

    tab.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    api.group.activePanel = api.secondPanel;
    dockMock.activeCallback?.({ panel: api.secondPanel, origin: "user" });

    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(api.group.activePanel).toBe(api.panel);
    expect(onActivePanel).toHaveBeenCalledTimes(2);
    transitionUpdate?.();
    expect(api.group.activePanel).toBe(api.secondPanel);
    expect(api.panel.api.setActive).toHaveBeenCalledOnce();
    expect(api.secondPanel.api.setActive).toHaveBeenCalledOnce();
    expect(onActivePanel.mock.calls.at(-1)).toEqual(["dock-left", "dock-tabs", "dock-panel-two"]);
  });

  it("shows a tab picked from the list of hidden tabs", () => {
    const { api, onActivePanel } = mount(false, "folded", true);
    // Dockview's list picks as the person, and whatever is changed inside that pick is theirs too.
    let picking = false;
    const pick = (panel: typeof api.panel) => {
      api.group.activePanel = panel;
      dockMock.activeCallback!({ panel, origin: "user" });
    };
    for (const panel of [api.panel, api.secondPanel]) {
      panel.api.setActive.mockImplementation(() => {
        api.group.activePanel = panel;
        dockMock.activeCallback!({ panel, origin: picking ? "user" : "api" });
      });
    }
    api.panel.api.setActive();
    picking = true;
    pick(api.secondPanel);

    expect(api.group.activePanel).toBe(api.secondPanel);
    expect(onActivePanel).toHaveBeenLastCalledWith("dock-left", "dock-tabs", "dock-panel-two");
  });

  it("transitions to a sibling from an expanded always-visible dock strip", async () => {
    const { api, onActivePanel } = mount(false, "always", true);
    let transitionUpdate: (() => void) | undefined;
    const startViewTransition = vi.fn((update: () => void) => {
      transitionUpdate = update;
      return {};
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    await Promise.resolve();

    root.querySelector<HTMLButtonElement>('button[aria-label="topic"]')!.dispatchEvent(
      new MouseEvent("click", { bubbles: true, detail: 1 }),
    );

    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(api.group.activePanel).toBe(api.panel);
    expect(api.secondPanel.api.setActive).not.toHaveBeenCalled();
    expect(onActivePanel).not.toHaveBeenCalled();
    transitionUpdate?.();
    expect(api.group.activePanel).toBe(api.secondPanel);
    expect(api.secondPanel.api.setActive).toHaveBeenCalledOnce();
    expect(onActivePanel).toHaveBeenCalledWith("dock-left", "dock-tabs", "dock-panel-two");
  });

  it("keeps keyboard activation immediate when a pointer tab transition is pending", async () => {
    const { api, onActivePanel } = mount(false, "folded", true);
    let transitionUpdate: (() => void) | undefined;
    const startViewTransition = vi.fn((update: () => void) => {
      transitionUpdate = update;
      return {};
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    await Promise.resolve();

    api.group.activePanel = api.secondPanel;
    dockMock.activeCallback?.({ panel: api.secondPanel, origin: "user" });
    expect(api.group.activePanel).toBe(api.panel);
    expect(onActivePanel).not.toHaveBeenCalled();

    const tab = document.createElement("div");
    tab.className = "dv-tab";
    tab.dataset.tabPanelId = api.panel.id;
    root.querySelector("[data-part=dock-root]")?.append(tab);
    tab.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    tab.dispatchEvent(new KeyboardEvent("keyup", { key: "Enter", bubbles: true }));
    transitionUpdate?.();

    expect(api.group.activePanel).toBe(api.panel);
    expect(api.secondPanel.api.setActive).not.toHaveBeenCalled();
    expect(onActivePanel).not.toHaveBeenCalled();
  });

  it("unfolds and activates a focused strip panel in the same workspace transition", async () => {
    const { api, onFoldChange, onActivePanel } = mount(true);
    const startViewTransition = vi.fn((update: () => void) => {
      update();
      return {};
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    await Promise.resolve();
    expect(api.fromJSON).toHaveBeenCalledOnce();
    const entry = root.querySelector<HTMLButtonElement>('button[aria-label="entry"]');
    expect(entry).not.toBeNull();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(entry?.querySelector("[data-part=dock-badge]")?.textContent).toBe("5");
    entry?.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));

    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(onFoldChange).toHaveBeenCalledWith("dock-left", false);
    expect(api.panel.api.setActive).toHaveBeenCalledOnce();
    expect(onActivePanel).toHaveBeenCalledWith("dock-left", "dock-tabs", "dock-panel");
  });

  it("unfolds and activates a keyboard-selected strip panel immediately", async () => {
    const { api, onFoldChange, onActivePanel } = mount(true);
    const startViewTransition = vi.fn();
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    await Promise.resolve();

    root.querySelector<HTMLButtonElement>('button[aria-label="entry"]')!.dispatchEvent(
      new MouseEvent("click", { bubbles: true, detail: 0 }),
    );

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(onFoldChange).toHaveBeenCalledWith("dock-left", false);
    expect(api.panel.api.setActive).toHaveBeenCalledOnce();
    expect(onActivePanel).toHaveBeenCalledWith("dock-left", "dock-tabs", "dock-panel");
  });

  it("folds with an icon button, named on hover, that follows the dock's content", () => {
    mount(false);
    const button = root.querySelector<HTMLButtonElement>("[data-part=dock-fold]")!;
    expect(button.textContent).toBe("");
    expect(button.querySelector("svg")).not.toBeNull();
    expect(button.title).toBe(button.getAttribute("aria-label"));
    expect(button.title).toContain("Fold dock");
    // Its place is after the content, not over it.
    expect(button.previousElementSibling?.getAttribute("data-part")).toBe("dock-viewport");
  });

  it("folds a dock through a workspace transition from a pointer action", () => {
    const { onFoldChange } = mount(false);
    let transitionUpdate: (() => void) | undefined;
    const startViewTransition = vi.fn((update: () => void) => {
      transitionUpdate = update;
      return {};
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    root.querySelector<HTMLButtonElement>("[data-part=dock-fold]")!.dispatchEvent(
      new MouseEvent("click", { bubbles: true, detail: 1 }),
    );

    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(onFoldChange).not.toHaveBeenCalled();
    transitionUpdate!();
    expect(onFoldChange).toHaveBeenCalledWith("dock-left", true);
  });

  it("unfolds a dock through a workspace transition from a pointer action", () => {
    const { onFoldChange } = mount(true);
    let transitionUpdate: (() => void) | undefined;
    const startViewTransition = vi.fn((update: () => void) => {
      transitionUpdate = update;
      return {};
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    root.querySelector<HTMLButtonElement>("[data-part=dock-fold]")!.dispatchEvent(
      new MouseEvent("click", { bubbles: true, detail: 1 }),
    );

    expect(startViewTransition).toHaveBeenCalledOnce();
    expect(onFoldChange).not.toHaveBeenCalled();
    transitionUpdate!();
    expect(onFoldChange).toHaveBeenCalledWith("dock-left", false);
  });

  it("unfolds a dock immediately for a pointer action when reduced motion is requested", () => {
    const { onFoldChange } = mount(true);
    const startViewTransition = vi.fn();
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: true }));
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    root.querySelector<HTMLButtonElement>("[data-part=dock-fold]")!.dispatchEvent(
      new MouseEvent("click", { bubbles: true, detail: 1 }),
    );

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(onFoldChange).toHaveBeenCalledWith("dock-left", false);
  });

  it("folds a dock immediately for a pointer action when reduced motion is requested", () => {
    const { onFoldChange } = mount(false);
    const startViewTransition = vi.fn();
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: true }));
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    root.querySelector<HTMLButtonElement>("[data-part=dock-fold]")!.dispatchEvent(
      new MouseEvent("click", { bubbles: true, detail: 1 }),
    );

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(onFoldChange).toHaveBeenCalledWith("dock-left", true);
  });

  it("folds a dock immediately when activated from the keyboard", () => {
    const { onFoldChange } = mount(false);
    const startViewTransition = vi.fn();
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    root.querySelector<HTMLButtonElement>("[data-part=dock-fold]")!.dispatchEvent(
      new MouseEvent("click", { bubbles: true, detail: 0 }),
    );

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(onFoldChange).toHaveBeenCalledWith("dock-left", true);
  });

  it("applies a keyboard fold after skipping a pending pointer fold", () => {
    const [folded, setFolded] = createSignal(false);
    const { onFoldChange } = mount(folded);
    onFoldChange.mockImplementation((_dockId, nextFolded) => setFolded(nextFolded));
    let transitionUpdate: (() => void) | undefined;
    const skipTransition = vi.fn(() => transitionUpdate?.());
    const startViewTransition = vi.fn((update: () => void) => {
      transitionUpdate = update;
      return { skipTransition };
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    const foldButton = root.querySelector<HTMLButtonElement>("[data-part=dock-fold]")!;
    foldButton.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    foldButton.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 0 }));

    expect(skipTransition).toHaveBeenCalledOnce();
    expect(onFoldChange.mock.calls.map(([, nextFolded]) => nextFolded)).toEqual([true, false]);
    expect(folded()).toBe(false);
  });

  it("keeps an always strip visible while the dock is expanded", () => {
    mount(false, "always");
    expect(root.querySelector("[data-part=dock-strip-item]")).not.toBeNull();
  });

  it("brings a closed panel back when its name on the strip is chosen", () => {
    const { api, onFoldChange } = mount(true);
    const reopen = vi.fn();
    window.addEventListener("panel:reopen", reopen, { once: true });
    api.getPanel.mockReturnValue(undefined);
    root.querySelector<HTMLButtonElement>('button[aria-label="entry"]')!.click();
    expect(reopen).toHaveBeenCalledOnce();
    expect(onFoldChange).toHaveBeenCalledWith("dock-left", false);
  });

  it("activates a panel from an expanded always strip without a workspace transition", async () => {
    const { api, onFoldChange, onActivePanel } = mount(false, "always");
    const startViewTransition = vi.fn();
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
    detachTransitionRoot = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);
    await Promise.resolve();

    root.querySelector<HTMLButtonElement>('button[aria-label="entry"]')!.dispatchEvent(
      new MouseEvent("click", { bubbles: true, detail: 1 }),
    );

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(onFoldChange).not.toHaveBeenCalled();
    expect(api.panel.api.setActive).toHaveBeenCalledOnce();
    expect(onActivePanel).toHaveBeenCalledWith("dock-left", "dock-tabs", "dock-panel");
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
    const host = root.querySelector<HTMLElement>("[data-part=dock-root]")!;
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
