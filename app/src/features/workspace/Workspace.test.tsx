// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SerializedDockview } from "dockview";
import type { LayoutDocument, LayoutSaveRequest } from "../../host";

const hostMock = vi.hoisted(() => ({ workspaceStateRead: vi.fn(), workspaceStateWrite: vi.fn(), layoutSave: vi.fn(), noteIdentityPath: vi.fn() }));
const dock = vi.hoisted(() => ({ createDockview: vi.fn(), resizeCallback: undefined as ResizeObserverCallback | undefined, layoutCallback: undefined as ((event: { reasons: ReadonlySet<string> }) => void) | undefined, activePanelCallback: undefined as ((event: { panel: { id: string; group: { id: string } } | undefined; origin: "user" | "api" }) => void) | undefined, api: undefined as any, componentFactory: undefined as unknown, containerSize: { width: 0, height: 0 }, workspaceElement: undefined as HTMLElement | undefined }));

vi.mock("dockview", () => ({
  createDockview: (...args: unknown[]) => dock.createDockview(...args),
  Orientation: { HORIZONTAL: "HORIZONTAL", VERTICAL: "VERTICAL" },
}));
vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));
vi.mock("../note-view/NoteView", () => ({ NoteView: (props: { path?: string }) => <main class="note-pane" data-path={props.path}>Note</main> }));
vi.mock("../record/RecordPanel", () => ({ RecordPanel: (props: { path?: string }) => <aside class="record-panel" data-path={props.path}>Record</aside> }));
vi.mock("../views/SavedViewPanel", () => ({
  SavedViewPanel: (props: { source?: unknown; scope?: unknown }) => {
    const element = document.createElement("section");
    element.className = "saved-view-test-panel";
    element.dataset.source = String(props.source);
    element.dataset.scope = String(props.scope);
    return element;
  },
}));

import { Workspace } from "./Workspace";
import { restoreSidebarState, sidebarHidden, sidebarWidth, storeSidebarWidth, toggleSidebar } from "../sidebar/Sidebar";
import { setState, state } from "../../state/vault";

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
    fromJSON: vi.fn(),
    toJSON: vi.fn(() => ({
      grid: {
        root: { type: "leaf", size: 600, data: { id: "fallback-group", views: [] } },
        width: 1000,
        height: 600,
        orientation: "HORIZONTAL",
      },
      panels: {},
    })),
    addPanel: vi.fn((options: { id: string; component: string }) => {
      const panel = { ...options, group };
      panels.set(options.id, panel);
      return panel;
    }),
    getPanel: vi.fn((id: string) => panels.get(id)),
    layout: vi.fn(),
    onDidLayoutChange: vi.fn((callback: (event: { reasons: ReadonlySet<string> }) => void) => {
      dock.layoutCallback = callback;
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

function declaredLayout(name: string, id = "alpha"): LayoutDocument {
  return {
    spec: {
      format: 1,
      id,
      name,
      root: {
        node_type: "tabs",
        id: "root",
        panels: [{
          entry_type: "panel",
          id: "panel-note",
          name,
          kind: "note",
          source: "focus",
          scope: "follows_focus",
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
          entry_type: "panel",
          id: "panel-record",
          name: "entry",
          kind: "record",
          source: "focus",
          scope: "follows_focus",
          raw: {},
        }],
      },
    },
  };
}

function resizableLayout(): LayoutDocument {
  const left = {
    entry_type: "panel" as const,
    id: "panel-left",
    name: "Alpha",
    kind: "note",
    source: "focus",
    scope: "follows_focus",
    raw: {},
  };
  const right = {
    entry_type: "panel" as const,
    id: "panel-right",
    name: "Bravo",
    kind: "note",
    source: "focus",
    scope: "follows_focus",
    raw: {},
  };
  return {
    spec: {
      format: 1,
      id: "alpha",
      name: "Alpha",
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
      format: 1,
      id: "alpha",
      name: "Alpha",
      root: {
        type: "split",
        id: "root",
        direction: "row",
        children: [
          { weight: 0.5, node: { type: "tabs", id: "left", panels: [left] } },
          { weight: 0.5, node: { type: "tabs", id: "right", panels: [right] } },
        ],
      },
    },
  };
}

function layoutAfterSave(document: LayoutDocument, request: LayoutSaveRequest, hash: string): LayoutDocument {
  const raw = request.raw as { root: { children: Array<{ weight: number }> } };
  const root = document.spec.root;
  if (root.node_type !== "split") return { ...document, hash, raw: request.raw };
  return {
    ...document,
    hash,
    raw: request.raw,
    spec: {
      ...document.spec,
      root: {
        ...root,
        children: root.children.map((child, index) => ({ ...child, weight: raw.root.children[index].weight })),
      },
    },
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  hostMock.layoutSave.mockReset();
  hostMock.noteIdentityPath.mockResolvedValue(null);
  localStorage.clear();
  restoreSidebarState(280, false);
  setState({ info: null, vaultKey: null, readOnly: false, error: null, layoutRegistry: null, activeLayoutId: null, workspaceStateLoadedFor: null });
  hostMock.workspaceStateRead.mockResolvedValue({ format_version: 3, sidebar_width: 280, sidebar_hidden: false, active_layout_id: null, active_tabs: {} });
  hostMock.workspaceStateWrite.mockResolvedValue({ format_version: 3, sidebar_width: 280, sidebar_hidden: false, active_layout_id: null, active_tabs: {} });
  dock.resizeCallback = undefined;
  dock.layoutCallback = undefined;
  dock.activePanelCallback = undefined;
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
    expect(dock.api.addPanel).toHaveBeenNthCalledWith(3, expect.objectContaining({ id: "fallback-record", component: "record" }));
    expect(dock.api.layout).toHaveBeenCalledWith(1000, 600);
    expect(fileWidth).toBe(280);

    const sash = root.querySelector<HTMLElement>(".dv-sash")!;
    expect(sash.getAttribute("role")).toBe("separator");
    expect(sash.getAttribute("aria-orientation")).toBe("vertical");
    expect(sash.getAttribute("aria-valuenow")).toBe("280");
    sash.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(fileWidth).toBe(296);
    expect(sash.getAttribute("aria-valuenow")).toBe("296");

    toggleSidebar();
    expect(fileWidth).toBe(0);
    expect(setConstraints).toHaveBeenLastCalledWith({ minimumWidth: 0, maximumWidth: 0 });
    toggleSidebar();
    expect(fileWidth).toBe(296);
  });

  it("renders the existing file tree and note view in their fallback panels", () => {
    mount(1000, 600);
    const createComponent = dock.componentFactory as (input: { name: string }) => { element: HTMLElement; init(options?: { params?: Record<string, unknown> }): void; dispose(): void };
    const fileTree = createComponent({ name: "file-tree" });
    const note = createComponent({ name: "note" });
    const record = createComponent({ name: "record" });
    const view = createComponent({ name: "view" });
    const declaredNote = createComponent({ name: "note" });
    const declaredRecord = createComponent({ name: "record" });
    const unavailableNote = createComponent({ name: "note" });
    const unavailableLayout = createComponent({ name: "layout-placeholder" });
    const content = document.createElement("div");
    root.append(content);
    content.append(
      fileTree.element,
      note.element,
      record.element,
      view.element,
      declaredNote.element,
      declaredRecord.element,
      unavailableNote.element,
      unavailableLayout.element,
    );

    fileTree.init();
    note.init({ params: {} });
    record.init({ params: {} });
    view.init({ params: { source: "Alpha", scope: "whole_vault" } });
    declaredNote.init({ params: { source: "focus", scope: "follows_focus" } });
    declaredRecord.init({ params: { source: "focus", scope: "follows_focus" } });
    unavailableNote.init({ params: { source: "focus", scope: "pinned" } });
    unavailableLayout.init({ params: { message: "This entry is not readable." } });
    expect(content.querySelector(".sidebar")).not.toBeNull();
    expect(content.querySelector(".note-pane")?.textContent).toBe("Note");
    expect(content.querySelector(".record-panel")?.textContent).toBe("Record");
    expect(content.querySelectorAll(".note-pane")).toHaveLength(2);
    expect(content.querySelectorAll(".record-panel")).toHaveLength(2);
    expect([...content.querySelectorAll("[role='status']")].some((message) => message.textContent === "This note panel source or scope is not available yet.")).toBe(true);
    expect(content.querySelector(".saved-view-test-panel")?.getAttribute("data-source")).toBe("Alpha");
    expect(content.querySelector(".saved-view-test-panel")?.getAttribute("data-scope")).toBe("whole_vault");
    expect(content.querySelector(".layout-placeholder h2")?.textContent).toBe("Unavailable panel");
    expect(content.querySelector(".layout-placeholder [role='status']")?.textContent).toBe("This entry is not readable.");

    fileTree.dispose();
    note.dispose();
    record.dispose();
    view.dispose();
    declaredNote.dispose();
    declaredRecord.dispose();
    unavailableNote.dispose();
    unavailableLayout.dispose();
  });

  it("resolves a pinned note panel through its catalog entity ID", async () => {
    hostMock.noteIdentityPath.mockResolvedValueOnce("entry.md");
    mount(1000, 600);
    const createComponent = dock.componentFactory as (input: { name: string }) => { element: HTMLElement; init(options?: { params?: Record<string, unknown> }): void; dispose(): void };
    const note = createComponent({ name: "note" });
    root.append(note.element);
    note.init({ params: { source: "focus", scope: { pinned: "entry-id" } } });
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
    note.init({ params: { source: "focus", scope: { pinned: "entry-id" } } });
    await new Promise((resolve) => setTimeout(resolve, 0));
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
    note.init({ params: { source: "focus", scope: { pinned: "entry-id" } } });
    await new Promise((resolve) => setTimeout(resolve, 0));

    setState("noteIdentityVersion", 1);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(note.element.querySelector(".note-pane")?.getAttribute("data-path")).toBe("group/entry.md");

    resolveOldPath("entry.md");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(note.element.querySelector(".note-pane")?.getAttribute("data-path")).toBe("group/entry.md");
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

  it("loads and saves sidebar preferences for the active vault", async () => {
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 3, sidebar_width: 360, sidebar_hidden: true, active_layout_id: null, active_tabs: {} });
    setState({ vaultKey: "Alpha", readOnly: false });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(hostMock.workspaceStateRead).toHaveBeenCalledOnce();
    expect(sidebarWidth()).toBe(360);
    expect(sidebarHidden()).toBe(true);
    expect(fileWidth).toBe(0);

    toggleSidebar();
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).toHaveBeenCalledWith("Alpha", {
      format_version: 3,
      sidebar_width: 360,
      sidebar_hidden: false,
      active_layout_id: null,
      active_tabs: {},
    });
  });

  it("serializes preference writes so an older resize cannot finish last", async () => {
    setState({ vaultKey: "Alpha", readOnly: false });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    let finishFirst!: () => void;
    const firstWrite = new Promise<void>((resolve) => { finishFirst = resolve; });
    hostMock.workspaceStateWrite.mockImplementationOnce(() => firstWrite).mockResolvedValue({
      format_version: 3,
      sidebar_width: 320,
      sidebar_hidden: false,
      active_layout_id: null,
      active_tabs: {},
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
      format_version: 3,
      sidebar_width: 320,
      sidebar_hidden: false,
      active_layout_id: null,
      active_tabs: {},
    });
  });

  it("does not persist workspace changes in read-only mode or after a failed state read", async () => {
    setState({ vaultKey: "Alpha", readOnly: true });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const document = declaredLayout("Alpha");
    setState("layoutRegistry", { layouts: [document], diagnostics: [] });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(state.activeLayoutId).toBe(document.spec.id);
    toggleSidebar();
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).not.toHaveBeenCalled();

    dispose?.();
    root.remove();
    hostMock.workspaceStateRead.mockRejectedValue(new Error("state is unreadable"));
    setState({ vaultKey: "Bravo", readOnly: false, layoutRegistry: null, activeLayoutId: null });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));
    toggleSidebar();
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).not.toHaveBeenCalled();
  });

  it("projects the selected registry layout, reloads a refreshed document, and returns to fallback", async () => {
    const first = declaredLayout("Alpha");
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 3, sidebar_width: 280, sidebar_hidden: false, active_layout_id: first.spec.id, active_tabs: {} });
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

    const edited = declaredLayout("Bravo");
    setState("layoutRegistry", { layouts: [edited], diagnostics: [] });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(2);
    expect(dock.api.fromJSON.mock.calls[1][0].panels["panel-note"].title).toBe("Bravo");

    setState("activeLayoutId", null);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(3);
    expect(dock.api.fromJSON.mock.calls[2][0].panels).toEqual({});
  });

  it("returns to the code fallback when the selected layout becomes unreadable", async () => {
    const document = declaredLayout("Alpha");
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 3,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: {},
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
    expect(dock.api.fromJSON.mock.calls[1][0].panels).toEqual({});
    expect(state.activeLayoutId).toBeNull();
    expect(state.notice).toContain("no longer available");
    expect(hostMock.layoutSave).not.toHaveBeenCalled();
  });

  it("debounces split resizing and saves normalized weights against the loaded revision", async () => {
    const document = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 3, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {} });
    hostMock.layoutSave.mockImplementation(async (request: LayoutSaveRequest) =>
      layoutAfterSave(document, request, "saved-hash"));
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
    await new Promise((resolve) => setTimeout(resolve, 260));

    expect(hostMock.layoutSave).toHaveBeenCalledTimes(1);
    const request = hostMock.layoutSave.mock.calls[0][0] as LayoutSaveRequest;
    expect(request.id).toBe("alpha");
    expect(request.expected_hash).toBe("initial-hash");
    const weights = (request.raw as { root: { children: Array<{ weight: number }> } }).root.children.map((child) => child.weight);
    expect(weights[0]).toBeCloseTo(0.7, 10);
    expect(weights[1]).toBeCloseTo(0.3, 10);
    expect(state.layoutRegistry?.layouts[0].hash).toBe("saved-hash");
    const savedRoot = state.layoutRegistry?.layouts[0].spec.root;
    expect(savedRoot?.node_type).toBe("split");
    if (savedRoot?.node_type === "split") {
      expect(savedRoot.children[0].weight).toBeCloseTo(0.7, 10);
      expect(savedRoot.children[1].weight).toBeCloseTo(0.3, 10);
    }
  });

  it("reports a stale layout revision without replacing the loaded declaration", async () => {
    const document = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 3, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {} });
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
    await new Promise((resolve) => setTimeout(resolve, 260));

    expect(hostMock.layoutSave).toHaveBeenCalledTimes(1);
    expect(state.layoutRegistry?.layouts[0].hash).toBe("initial-hash");
    expect(state.notice).toContain("changed before its resized weights could be saved");
  });

  it("keeps read-only layout resizing in memory", async () => {
    const document = resizableLayout();
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 3, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {} });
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
    await new Promise((resolve) => setTimeout(resolve, 260));

    expect(hostMock.layoutSave).not.toHaveBeenCalled();
  });

  it("restores a device-local layout after the registry arrives", async () => {
    const document = declaredLayout("Alpha");
    hostMock.workspaceStateRead.mockResolvedValue({ format_version: 3, sidebar_width: 280, sidebar_hidden: false, active_layout_id: document.spec.id, active_tabs: {} });
    setState({ vaultKey: "Alpha", readOnly: false, layoutRegistry: null, activeLayoutId: null });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(state.activeLayoutId).toBe(document.spec.id);
    expect(state.workspaceStateLoadedFor).toBe("Alpha");
    expect(dock.api.fromJSON).not.toHaveBeenCalled();

    setState("layoutRegistry", { layouts: [document], diagnostics: [] });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(dock.api.fromJSON).toHaveBeenCalledTimes(1);
    expect(dock.api.fromJSON.mock.calls[0][0].panels["panel-note"].title).toBe("Alpha");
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
    expect(dock.api.addPanel).toHaveBeenCalledWith(expect.objectContaining({ id: "fallback-file-tree" }));
    expect(hostMock.workspaceStateWrite).not.toHaveBeenCalled();
  });

  it("returns to fallback when a stored layout is gone and several remain", async () => {
    const layouts = [declaredLayout("Alpha"), declaredLayout("Bravo", "bravo")];
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 3,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: "removed-layout",
      active_tabs: {},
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
    expect(dock.api.addPanel).toHaveBeenCalledWith(expect.objectContaining({ id: "fallback-file-tree" }));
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

  it("restores and persists the active panel for each declared tab group", async () => {
    const document = tabbedLayout("Alpha");
    const activeTabs = { [document.spec.id]: { root: "panel-record" } };
    hostMock.workspaceStateRead.mockResolvedValue({
      format_version: 3,
      sidebar_width: 280,
      sidebar_hidden: false,
      active_layout_id: document.spec.id,
      active_tabs: activeTabs,
    });
    setState({
      vaultKey: "Alpha",
      readOnly: false,
      layoutRegistry: { layouts: [document], diagnostics: [] },
    });
    mount(1000, 600);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(dock.api.fromJSON.mock.calls[0][0].grid.root.data.activeView).toBe("panel-record");
    dock.activePanelCallback?.({ panel: { id: "panel-note", group: { id: "root" } }, origin: "api" });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(hostMock.workspaceStateWrite).not.toHaveBeenCalled();

    dock.activePanelCallback?.({ panel: { id: "panel-note", group: { id: "root" } }, origin: "user" });
    await new Promise((resolve) => setTimeout(resolve, 250));
    expect(hostMock.workspaceStateWrite).toHaveBeenCalledWith("Alpha", expect.objectContaining({
      active_tabs: { [document.spec.id]: { root: "panel-note" } },
    }));
  });
});
