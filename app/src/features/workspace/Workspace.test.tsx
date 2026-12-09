// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const dock = vi.hoisted(() => ({ createDockview: vi.fn(), resizeCallback: undefined as ResizeObserverCallback | undefined, api: undefined as any, componentFactory: undefined as unknown, containerSize: { width: 0, height: 0 }, workspaceElement: undefined as HTMLElement | undefined }));

vi.mock("dockview", () => ({ createDockview: (...args: unknown[]) => dock.createDockview(...args) }));
vi.mock("../note-view/NoteView", () => ({ NoteView: () => <main class="note-pane">Note</main> }));

import { Workspace } from "./Workspace";
import { sidebarHidden, storeSidebarWidth, toggleSidebar } from "../sidebar/Sidebar";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
let fileWidth = 0;
let setConstraints: ReturnType<typeof vi.fn>;

function makeDock() {
  fileWidth = 0;
  setConstraints = vi.fn();
  const panels = new Map<string, unknown>();
  const groupApi = {
    get width() { return fileWidth; },
    setConstraints,
    setSize: vi.fn((size: { width?: number }) => {
      if (size.width !== undefined) fileWidth = size.width;
    }),
  };
  const group = { api: groupApi, get width() { return fileWidth; } };
  const api = {
    addPanel: vi.fn((options: { id: string; component: string }) => {
      const panel = { ...options, group };
      panels.set(options.id, panel);
      return panel;
    }),
    getPanel: vi.fn((id: string) => panels.get(id)),
    layout: vi.fn(),
    onDidLayoutChange: vi.fn(() => ({ dispose: vi.fn() })),
    dispose: vi.fn(),
  };
  dock.api = api;
  dock.createDockview.mockImplementation((element: unknown, options: unknown) => {
    dock.componentFactory = (options as { createComponent: unknown }).createComponent;
    dock.workspaceElement = element as HTMLElement;
    Object.defineProperties(dock.workspaceElement, {
      clientWidth: { configurable: true, value: dock.containerSize.width },
      clientHeight: { configurable: true, value: dock.containerSize.height },
    });
    const sash = document.createElement("div");
    sash.className = "dv-sash";
    dock.workspaceElement.append(sash);
    return api;
  });
}

function mount(width: number, height: number) {
  dock.containerSize = { width, height };
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <Workspace />, root);
}

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  if (sidebarHidden()) toggleSidebar();
  storeSidebarWidth(280);
  dock.resizeCallback = undefined;
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: ResizeObserverCallback) { dock.resizeCallback = callback; }
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  makeDock();
});

afterEach(() => {
  dispose?.();
  root?.remove();
  vi.unstubAllGlobals();
});

describe("fallback workspace", () => {
  it("mounts the file tree and note panels with an accessible, keyboard-resizable sash", () => {
    mount(1000, 600);

    expect(sidebarHidden()).toBe(false);
    expect(dock.resizeCallback).toBeDefined();
    expect(dock.api.addPanel).toHaveBeenNthCalledWith(1, expect.objectContaining({ id: "fallback-file-tree", component: "file-tree" }));
    expect(dock.api.addPanel).toHaveBeenNthCalledWith(2, expect.objectContaining({ id: "fallback-note", component: "note" }));
    expect(dock.api.layout).toHaveBeenCalledWith(1000, 600);
    expect(fileWidth).toBe(280);

    const sash = root.querySelector<HTMLElement>(".dv-sash")!;
    expect(sash.getAttribute("role")).toBe("separator");
    expect(sash.getAttribute("aria-orientation")).toBe("vertical");
    expect(sash.getAttribute("aria-valuenow")).toBe("280");
    sash.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(fileWidth).toBe(296);
    expect(localStorage.getItem("notes.sidebarWidth")).toBe("296");
    expect(sash.getAttribute("aria-valuenow")).toBe("296");

    toggleSidebar();
    expect(fileWidth).toBe(0);
    expect(setConstraints).toHaveBeenLastCalledWith({ minimumWidth: 0, maximumWidth: 0 });
    toggleSidebar();
    expect(fileWidth).toBe(296);
  });

  it("renders the existing file tree and note view in their fallback panels", () => {
    mount(1000, 600);
    const createComponent = dock.componentFactory as (input: { name: string }) => { element: HTMLElement; init(): void; dispose(): void };
    const fileTree = createComponent({ name: "file-tree" });
    const note = createComponent({ name: "note" });
    const content = document.createElement("div");
    root.append(content);
    content.append(fileTree.element, note.element);

    fileTree.init();
    note.init();
    expect(content.querySelector(".sidebar")).not.toBeNull();
    expect(content.querySelector(".note-pane")?.textContent).toBe("Note");

    fileTree.dispose();
    note.dispose();
  });

  it("waits for a measurable workspace before applying the fallback split", () => {
    mount(0, 0);
    expect(dock.api.layout).not.toHaveBeenCalled();

    Object.defineProperties(dock.workspaceElement!, {
      clientWidth: { configurable: true, value: 900 },
      clientHeight: { configurable: true, value: 500 },
    });
    dock.resizeCallback?.([], {} as ResizeObserver);
    expect(dock.api.layout).toHaveBeenCalledWith(900, 500);
    expect(fileWidth).toBe(280);
  });
});
