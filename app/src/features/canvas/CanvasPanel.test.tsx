// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render } from "solid-js/web";
import { createSignal } from "solid-js";
import type { GraphCanvas, QueryRow, SavedViewDocument, SavedViewEdge, SavedViewResult } from "../../host";
import { handleVaultEvent, setState, state } from "../../state/vault";

const hostMock = vi.hoisted(() => ({
  savedViewRead: vi.fn(),
  savedViewRun: vi.fn(),
  savedViewWriteBack: vi.fn(),
  canvasCardsMove: vi.fn(),
  canvasCardsEdit: vi.fn(),
  canvasExport: vi.fn(),
  noteRead: vi.fn(),
  askYesNo: vi.fn(),
  vaultSnapshot: vi.fn(),
  noteIdentityPath: vi.fn(),
  blockIdentityPath: vi.fn(),
  embedLoad: vi.fn(),
}));
const mirrorMock = vi.hoisted(() => ({ mountLiveMirror: vi.fn() }));
const editorRegistryMock = vi.hoisted(() => ({ editorSessionFor: vi.fn(), registerFlush: () => () => {}, trackClosing: () => {} }));

vi.mock("../../host", () => ({ host: hostMock, errorText: (error: unknown) => String(error) }));
vi.mock("../../host/api/canvas", () => ({ canvasApi: hostMock }));
vi.mock("../editor/mirror", () => mirrorMock);
vi.mock("../editor/registry", () => editorRegistryMock);

import { CanvasPanel } from "./CanvasPanel";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
let observedSize = { width: 400, height: 300 };

function node(id: string, x: number, fields: Record<string, unknown> = {}) {
  return {
    id,
    type: "file",
    x,
    y: 0,
    width: 100,
    height: 80,
    file: "Alpha.md",
    ...fields,
  };
}

function documentWith(
  nodes: ReturnType<typeof node>[],
  positions: NonNullable<GraphCanvas["positions"]> = {},
  options: { edgePredicates?: string[]; onConnect?: SavedViewDocument["view"]["on_connect"] } = {},
): SavedViewDocument {
  const view = {
    id: "spatial",
    name: "Spatial",
    kind: "graph",
    source: "notes",
    fields: [],
    sort: [],
    group_by: null,
    column_field: null,
    tree: null,
    edge_predicates: options.edgePredicates ?? [],
    rules: [],
    on_drop: null,
    on_connect: options.onConnect ?? null,
    nodes,
    edges: [],
    positions,
  };
  return { view: view as unknown as SavedViewDocument["view"], hash: "revision" };
}

function queryResult(rows: QueryRow[], next_cursor: string | null = null): SavedViewResult {
  return {
    view_id: "spatial",
    fields: [],
    default_fields: [],
    available_fields: [],
    total: rows.length,
    page: { rows, next_cursor },
    groups: [],
    edges: [],
  };
}

function nodeStyleRow(entity_id: string, note: string, surface: string, block_id: string | null = null): QueryRow {
  return {
    entity_id,
    note,
    modified: null,
    block_id,
    kind: null,
    properties: [],
    formulas: {},
    rules: { styles: [{ target: "node", set: { surface } }], diagnostics: [] },
  };
}

function mount(viewId = "spatial") {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <CanvasPanel viewId={viewId} vaultKey="vault" vaultRoot="/vault" />, root);
}

function pointerEvent(type: string, pointerId = 1, clientX = 0, clientY = 0) {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperties(event, {
    pointerId: { value: pointerId },
    button: { value: 0 },
    clientX: { value: clientX },
    clientY: { value: clientY },
  });
  return event;
}

function useNotePaths() {
  hostMock.noteIdentityPath.mockImplementation(async (id: string) => {
    if (id === "note-first") return "Alpha.md";
    if (id === "note-second") return "Bravo.md";
    return null;
  });
  hostMock.blockIdentityPath.mockResolvedValue(null);
}

async function focusCard(id = "first") {
  await vi.waitFor(() => expect(root.querySelector(`[data-canvas-node-id="${id}"] .spatial-canvas-card-session`)).not.toBeNull());
  root.querySelector<HTMLElement>(`[data-canvas-node-id="${id}"] .spatial-canvas-card-session`)?.focus();
}

async function publishFileChange(path: string) {
  await handleVaultEvent({
    type: "file_changed",
    path,
    revision: { size: 0, mtime_ms: null, hash: "0".repeat(64) },
  });
}

async function publishIndexUpdate() {
  await handleVaultEvent({
    type: "index_updated",
    added: 0,
    changed: 1,
    removed: 0,
    renamed: 0,
    full: false,
    ms: 0,
  });
}

async function publishFileRename(from: string, to: string) {
  await handleVaultEvent({ type: "file_renamed", from, to, in_app: true });
}

async function settle() {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

class TestResizeObserver {
  constructor(private readonly callback: ResizeObserverCallback) {}
  observe(target: Element) {
    Object.defineProperties(target, {
      clientWidth: { configurable: true, value: observedSize.width },
      clientHeight: { configurable: true, value: observedSize.height },
    });
    this.callback([{
      target,
      contentRect: { width: observedSize.width, height: observedSize.height },
    } as ResizeObserverEntry], this as unknown as ResizeObserver);
  }
  disconnect() {}
  unobserve() {}
}

beforeEach(() => {
  observedSize = { width: 400, height: 300 };
  vi.stubGlobal("ResizeObserver", TestResizeObserver);
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => setTimeout(() => callback(0), 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
  hostMock.savedViewRead.mockResolvedValue(documentWith([node("first", 0, { canonical_id: "note-first" })]));
  hostMock.savedViewRun.mockResolvedValue({
    view_id: "spatial",
    fields: [],
    default_fields: [],
    available_fields: [],
    page: { rows: [], next_cursor: null },
    groups: [],
    edges: [],
  } satisfies SavedViewResult);
  hostMock.savedViewWriteBack.mockResolvedValue({
    outcome: "saved",
    revision: { size: 0, mtime_ms: null, hash: "0".repeat(64) },
  });
  hostMock.noteRead.mockResolvedValue({
    path: "Alpha.md",
    text: "",
    revision: { size: 5, mtime_ms: 1, hash: "source" },
    note_entity_id: "note-first",
    lossy: false,
    vault_read_only: false,
  });
  hostMock.askYesNo.mockResolvedValue(true);
  hostMock.vaultSnapshot.mockResolvedValue({ info: null, entries: [], diagnostics: [] });
  hostMock.noteIdentityPath.mockResolvedValue("Alpha.md");
  hostMock.blockIdentityPath.mockResolvedValue("Alpha.md");
  hostMock.embedLoad.mockImplementation(async (target: string) => ({
    target: { path: target.split("#")[0]!, line: null, fragment_missing: false },
    note: { html: '<p data-sourcepos="1:1-1:12">Static card</p>' },
    slice: null,
  }));
  editorRegistryMock.editorSessionFor.mockReturnValue(undefined);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  setState("indexVersion", 0);
  setState("noteIdentityVersion", 0);
  setState("lastFileRename", null);
  setState("filePathVersion", {});
  mirrorMock.mountLiveMirror.mockResolvedValue(vi.fn());
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root?.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("CanvasPanel", () => {
  it("applies node rules from every saved-view page to the matching canonical note card", async () => {
    const resultPage = (rows: QueryRow[], next_cursor: string | null): SavedViewResult => ({
      view_id: "spatial",
      fields: [],
      default_fields: [],
      available_fields: [],
      total: 3,
      page: { rows, next_cursor },
      groups: [],
      edges: [],
    });
    const cardRule: QueryRow = {
      entity_id: "Bravo.md",
      note: "Bravo.md",
      modified: null,
      block_id: null,
      kind: null,
      properties: [],
      formulas: {},
      rules: {
        styles: [{ target: "card", set: { surface: "rgb(0, 200, 0)" } }],
        diagnostics: [],
      },
    };
    const nodeRule: QueryRow = {
      entity_id: "Moved/Alpha.md",
      note: "Moved/Alpha.md",
      modified: null,
      block_id: null,
      kind: null,
      properties: [],
      formulas: {},
      rules: {
        styles: [{
          target: "node",
          set: {
            surface: "rgb(240, 240, 240)",
            style_tag: ["canvas-node", "selected-design"],
            ink: "rgb(10, 10, 10)",
            border: "rgb(200, 0, 0)",
            opacity: 0.5,
            strikethrough: true,
            badge_text: "P1",
            badge_icon: '"★"',
          },
        }],
        diagnostics: [],
      },
    };
    const blockNodeRule: QueryRow = {
      entity_id: "block-canonical",
      note: "Moved/Alpha.md",
      modified: null,
      block_id: "block-canonical",
      kind: null,
      properties: [],
      formulas: {},
      rules: {
        styles: [{ target: "node", set: { surface: "rgb(0, 0, 200)", badge_text: "Block" } }],
        diagnostics: [],
      },
    };
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("styled", 0, { file: "Old/Alpha.md", canonical_id: "note-styled" }),
      node("plain", 200, { file: "Bravo.md", canonical_id: "note-plain" }),
      node("block-styled", 300, { file: "Old/Alpha.md", subpath: "#^block-canonical", canonical_id: "block-canonical" }),
    ]));
    hostMock.embedLoad.mockImplementation(() => new Promise(() => {}));
    hostMock.noteIdentityPath.mockImplementation(async (id: string) => id === "note-styled" ? "Moved/Alpha.md" : "Bravo.md");
    hostMock.blockIdentityPath.mockResolvedValue("Moved/Alpha.md");
    hostMock.savedViewRun.mockImplementation(async (request: { cursor: string | null }) => request.cursor
      ? resultPage([nodeRule, blockNodeRule], null)
      : resultPage([cardRule], "Bravo.md"));
    mount();

    await vi.waitFor(() => expect(hostMock.savedViewRun).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(root.querySelector<HTMLElement>('[data-canvas-node-id="styled"]')?.style.backgroundColor)
      .toBe("rgb(240, 240, 240)"));
    const styled = root.querySelector<HTMLElement>('[data-canvas-node-id="styled"]')!;
    const plain = root.querySelector<HTMLElement>('[data-canvas-node-id="plain"]')!;
    const blockStyled = root.querySelector<HTMLElement>('[data-canvas-node-id="block-styled"]')!;

    expect(styled.getAttribute("data-style")).toBe("canvas-node selected-design");
    expect(styled.style.borderColor).toBe("rgb(200, 0, 0)");
    expect(styled.style.borderWidth).toBe("1px");
    expect(styled.style.opacity).toBe("0.5");
    expect(styled.querySelector(".spatial-canvas-card-label")?.getAttribute("style")).toContain("line-through");
    expect(styled.querySelector(".spatial-canvas-card-rule-badge")?.textContent).toBe("P1");
    expect(styled.querySelector(".spatial-canvas-card-rule-icon")?.getAttribute("style"))
      .toContain("--canvas-rule-badge-icon");
    expect(blockStyled.style.backgroundColor).toBe("rgb(0, 0, 200)");
    expect(blockStyled.hasAttribute("data-style")).toBe(false);
    expect(blockStyled.querySelector(".spatial-canvas-card-rule-badge")?.textContent).toBe("Block");
    expect(plain.style.backgroundColor).toBe("");
    expect(plain.hasAttribute("data-style")).toBe(false);
    expect(plain.querySelector(".spatial-canvas-card-rule-badge")).toBeNull();
    expect(hostMock.savedViewRun).toHaveBeenCalledTimes(2);
    expect(hostMock.noteIdentityPath).toHaveBeenCalledWith("note-styled");
    expect(hostMock.blockIdentityPath).toHaveBeenCalledWith("block-canonical");
  });

  it("clears a previous node style when the refreshed result has no matching rows", async () => {
    hostMock.savedViewRun
      .mockResolvedValueOnce(queryResult([nodeStyleRow("Alpha.md", "Alpha.md", "rgb(0, 200, 0)")]))
      .mockResolvedValueOnce(queryResult([]));
    mount();

    const card = await vi.waitFor(() => {
      const element = root.querySelector<HTMLElement>('[data-canvas-node-id="first"]');
      expect(element?.style.backgroundColor).toBe("rgb(0, 200, 0)");
      return element!;
    });

    setState("indexVersion", 1);

    await vi.waitFor(() => expect(hostMock.savedViewRun).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(card.style.backgroundColor).toBe(""));
  });

  it("discards partial node styles when a later saved-view page fails", async () => {
    hostMock.savedViewRun
      .mockResolvedValueOnce(queryResult([nodeStyleRow("Alpha.md", "Alpha.md", "rgb(0, 200, 0)")], "next"))
      .mockRejectedValueOnce(new Error("query row limit exceeded"));
    mount();

    await vi.waitFor(() => expect(root.textContent).toContain("Canvas styles could not be loaded: Error: query row limit exceeded"));

    expect(root.querySelector<HTMLElement>('[data-canvas-node-id="first"]')?.style.backgroundColor).toBe("");
  });

  it("keeps the newest node styles when saved-view refreshes overlap", async () => {
    let resolveOlder!: (result: SavedViewResult) => void;
    let resolveNewer!: (result: SavedViewResult) => void;
    hostMock.savedViewRun
      .mockImplementationOnce(() => new Promise<SavedViewResult>((resolve) => { resolveOlder = resolve; }))
      .mockImplementationOnce(() => new Promise<SavedViewResult>((resolve) => { resolveNewer = resolve; }));
    mount();
    await vi.waitFor(() => expect(hostMock.savedViewRun).toHaveBeenCalledTimes(1));

    setState("indexVersion", 1);
    await vi.waitFor(() => expect(hostMock.savedViewRun).toHaveBeenCalledTimes(2));
    resolveNewer(queryResult([nodeStyleRow("Alpha.md", "Alpha.md", "rgb(0, 200, 0)")]));
    await vi.waitFor(() => expect(root.querySelector<HTMLElement>('[data-canvas-node-id="first"]')?.style.backgroundColor)
      .toBe("rgb(0, 200, 0)"));

    resolveOlder(queryResult([nodeStyleRow("Alpha.md", "Alpha.md", "rgb(200, 0, 0)")]));
    await settle();

    expect(root.querySelector<HTMLElement>('[data-canvas-node-id="first"]')?.style.backgroundColor).toBe("rgb(0, 200, 0)");
  });

  it("keeps declared edges and a DOM minimap when canvas rendering is unavailable", async () => {
    const edge: SavedViewEdge = {
      predicate: "declared relation",
      source: "Alpha.md",
      target: "Bravo.md",
      origins: ["authored"],
    };
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ]));
    hostMock.savedViewRun.mockResolvedValue({ edges: [edge] });
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-edge-predicate="declared relation"]')).not.toBeNull());
    expect(root.querySelector(".spatial-canvas-world")?.getAttribute("data-edge-renderer")).toBe("dom");
    expect(root.querySelector(".spatial-canvas-minimap")?.getAttribute("aria-label"))
      .toContain("arrow keys");
    expect(root.querySelector('[data-canvas-minimap-node="first"]')).not.toBeNull();
  });

  it("draws edges and minimap nodes with Canvas2D when WebGPU is unavailable", async () => {
    const edge: SavedViewEdge = {
      predicate: "declared relation",
      source: "Alpha.md",
      target: "Bravo.md",
      origins: ["authored"],
    };
    const context = {
      clearRect: vi.fn(),
      setTransform: vi.fn(),
      setLineDash: vi.fn(),
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke: vi.fn(),
      strokeText: vi.fn(),
      fillText: vi.fn(),
      fillRect: vi.fn(),
      strokeRect: vi.fn(),
    } as unknown as CanvasRenderingContext2D;
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ]));
    hostMock.savedViewRun.mockResolvedValue({ edges: [edge] });
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(((kind: string) => kind === "2d" ? context : null) as HTMLCanvasElement["getContext"]);
    mount();

    await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-world")?.getAttribute("data-edge-renderer")).toBe("canvas2d"));
    expect(context.fillText).toHaveBeenCalledWith("declared relation", expect.any(Number), expect.any(Number));
    expect(context.fillRect).toHaveBeenCalled();
    expect(root.querySelector(".spatial-canvas-minimap-dom")).toBeNull();
  });

  it("keeps Canvas2D edges when the minimap does not fit the viewport", async () => {
    observedSize = { width: 100, height: 300 };
    const edge: SavedViewEdge = {
      predicate: "declared relation",
      source: "Alpha.md",
      target: "Bravo.md",
      origins: ["authored"],
    };
    const context = {
      clearRect: vi.fn(),
      setTransform: vi.fn(),
      setLineDash: vi.fn(),
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke: vi.fn(),
      strokeText: vi.fn(),
      fillText: vi.fn(),
      fillRect: vi.fn(),
      strokeRect: vi.fn(),
    } as unknown as CanvasRenderingContext2D;
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ]));
    hostMock.savedViewRun.mockResolvedValue({ edges: [edge] });
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(((kind: string) => kind === "2d" ? context : null) as HTMLCanvasElement["getContext"]);
    mount();

    await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-world")?.getAttribute("data-edge-renderer")).toBe("canvas2d"));
    await vi.waitFor(() => expect(context.fillText).toHaveBeenCalledWith("declared relation", expect.any(Number), expect.any(Number)));
    const minimap = root.querySelector<HTMLElement>(".spatial-canvas-minimap")!;
    expect(minimap.hidden).toBe(true);
    expect(getComputedStyle(minimap).display).toBe("none");
  });

  it("gives the minimap a third of a canvas at most", async () => {
    observedSize = { width: 600, height: 300 };
    mount();

    await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-minimap")?.hasAttribute("hidden")).toBe(false));
    const minimap = root.querySelector<HTMLElement>(".spatial-canvas-minimap")!;

    expect(Number.parseFloat(minimap.style.height)).toBeLessThanOrEqual(100);
    expect(Number.parseFloat(minimap.style.width)).toBeLessThanOrEqual(200);
  });

  it("draws no minimap over a small canvas", async () => {
    observedSize = { width: 360, height: 400 };
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("first", 0)]));
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());
    expect(root.querySelector<HTMLElement>(".spatial-canvas-minimap")!.hidden).toBe(true);
  });

  it("uses WebGPU for edge and minimap lines when the device is available", async () => {
    const edge: SavedViewEdge = {
      predicate: "declared relation",
      source: "Alpha.md",
      target: "Bravo.md",
      origins: ["authored"],
    };
    const context2d = {
      clearRect: vi.fn(),
      setTransform: vi.fn(),
      strokeText: vi.fn(),
      fillText: vi.fn(),
    } as unknown as CanvasRenderingContext2D;
    const pass = {
      setPipeline: vi.fn(),
      setVertexBuffer: vi.fn(),
      draw: vi.fn(),
      end: vi.fn(),
    };
    const queue = { writeBuffer: vi.fn(), submit: vi.fn() };
    const device = {
      queue,
      lost: new Promise<never>(() => {}),
      createShaderModule: vi.fn(() => ({})),
      createRenderPipeline: vi.fn(() => ({})),
      createBuffer: vi.fn(() => ({ destroy: vi.fn() })),
      createCommandEncoder: vi.fn(() => ({ beginRenderPass: () => pass, finish: () => ({}) })),
      destroy: vi.fn(),
    };
    const gpuContext = {
      configure: vi.fn(),
      getCurrentTexture: () => ({ createView: () => ({}) }),
    };
    vi.stubGlobal("navigator", {
      gpu: {
        requestAdapter: vi.fn().mockResolvedValue({ requestDevice: async () => device }),
        getPreferredCanvasFormat: () => "bgra8unorm",
      },
    });
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(((kind: string) => {
      if (kind === "2d") return context2d;
      return kind === "webgpu" ? gpuContext : null;
    }) as HTMLCanvasElement["getContext"]);
    vi.spyOn(window, "getComputedStyle").mockImplementation(() => ({
      color: "rgb(10, 20, 30)",
      font: "12px system-ui",
    }) as CSSStyleDeclaration);
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ]));
    hostMock.savedViewRun.mockResolvedValue({ edges: [edge] });
    mount();

    await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-world")?.getAttribute("data-edge-renderer")).toBe("webgpu"));
    expect(root.querySelector(".spatial-canvas-minimap")?.getAttribute("data-renderer")).toBe("webgpu");
    expect(gpuContext.configure).toHaveBeenCalledTimes(2);
    expect(queue.writeBuffer).toHaveBeenCalledTimes(2);
    expect(queue.submit).toHaveBeenCalledTimes(2);
    expect(root.querySelector('[data-canvas-edge-predicate="declared relation"]')).not.toBeNull();
  });

  it("keeps Canvas2D selected when device loss races WebGPU setup", async () => {
    const context2d = {
      clearRect: vi.fn(),
      setTransform: vi.fn(),
      setLineDash: vi.fn(),
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke: vi.fn(),
      strokeText: vi.fn(),
      fillText: vi.fn(),
      fillRect: vi.fn(),
      strokeRect: vi.fn(),
    } as unknown as CanvasRenderingContext2D;
    const device = {
      queue: { writeBuffer: vi.fn(), submit: vi.fn() },
      lost: Promise.resolve({ reason: "destroyed" }),
      createShaderModule: vi.fn(() => ({})),
      createRenderPipeline: vi.fn(() => ({})),
      createBuffer: vi.fn(() => ({ destroy: vi.fn() })),
      createCommandEncoder: vi.fn(() => ({ beginRenderPass: vi.fn(() => ({
        setPipeline: vi.fn(),
        setVertexBuffer: vi.fn(),
        draw: vi.fn(),
        end: vi.fn(),
      })), finish: () => ({}) })),
      destroy: vi.fn(),
    };
    const gpuContext = {
      configure: vi.fn(),
      getCurrentTexture: () => ({ createView: () => ({}) }),
    };
    vi.stubGlobal("navigator", {
      gpu: {
        requestAdapter: vi.fn().mockResolvedValue({ requestDevice: async () => device }),
        getPreferredCanvasFormat: () => "bgra8unorm",
      },
    });
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(((kind: string) => {
      if (kind === "2d") return context2d;
      return kind === "webgpu" ? gpuContext : null;
    }) as HTMLCanvasElement["getContext"]);
    vi.spyOn(window, "getComputedStyle").mockImplementation(() => ({
      color: "rgb(10, 20, 30)",
      font: "12px system-ui",
    }) as CSSStyleDeclaration);
    mount();

    await vi.waitFor(() => expect(device.destroy).toHaveBeenCalledOnce());
    expect(root.querySelector(".spatial-canvas-world")?.getAttribute("data-edge-renderer")).toBe("canvas2d");
  });

  it("releases a WebGPU device that resolves after the canvas unmounts", async () => {
    const context2d = {
      clearRect: vi.fn(),
      setTransform: vi.fn(),
      setLineDash: vi.fn(),
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke: vi.fn(),
      strokeText: vi.fn(),
      fillText: vi.fn(),
      fillRect: vi.fn(),
      strokeRect: vi.fn(),
    } as unknown as CanvasRenderingContext2D;
    const pass = {
      setPipeline: vi.fn(),
      setVertexBuffer: vi.fn(),
      draw: vi.fn(),
      end: vi.fn(),
    };
    const device = {
      queue: { writeBuffer: vi.fn(), submit: vi.fn() },
      lost: new Promise<never>(() => {}),
      createShaderModule: vi.fn(() => ({})),
      createRenderPipeline: vi.fn(() => ({})),
      createBuffer: vi.fn(() => ({ destroy: vi.fn() })),
      createCommandEncoder: vi.fn(() => ({ beginRenderPass: () => pass, finish: () => ({}) })),
      destroy: vi.fn(),
    };
    let resolveDevice!: (value: typeof device) => void;
    const pendingDevice = new Promise<typeof device>((resolve) => { resolveDevice = resolve; });
    const requestDevice = vi.fn(() => pendingDevice);
    const gpuContext = {
      configure: vi.fn(),
      getCurrentTexture: () => ({ createView: () => ({}) }),
    };
    vi.stubGlobal("navigator", {
      gpu: {
        requestAdapter: vi.fn().mockResolvedValue({ requestDevice }),
        getPreferredCanvasFormat: () => "bgra8unorm",
      },
    });
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(((kind: string) => {
      if (kind === "2d") return context2d;
      return kind === "webgpu" ? gpuContext : null;
    }) as HTMLCanvasElement["getContext"]);
    vi.spyOn(window, "getComputedStyle").mockImplementation(() => ({
      color: "rgb(10, 20, 30)",
      font: "12px system-ui",
    }) as CSSStyleDeclaration);
    mount();

    await vi.waitFor(() => expect(requestDevice).toHaveBeenCalledOnce());
    const unmount = dispose;
    dispose = undefined;
    unmount?.();
    resolveDevice(device);

    await vi.waitFor(() => expect(device.destroy).toHaveBeenCalledOnce());
  });

  it("falls back to SVG when a Canvas2D draw fails", async () => {
    const edge: SavedViewEdge = {
      predicate: "declared relation",
      source: "Alpha.md",
      target: "Bravo.md",
      origins: ["authored"],
    };
    const context = {
      clearRect: vi.fn(() => { throw new Error("context lost"); }),
    } as unknown as CanvasRenderingContext2D;
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ]));
    hostMock.savedViewRun.mockResolvedValue({ edges: [edge] });
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(((kind: string) => kind === "2d" ? context : null) as HTMLCanvasElement["getContext"]);
    mount();

    await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-world")?.getAttribute("data-edge-renderer")).toBe("dom"));
    expect(root.querySelector('[data-canvas-edge-predicate="declared relation"]')).not.toBeNull();
  });

  it("lets keyboard users pan from the minimap without smooth scrolling", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 900, { file: "Bravo.md", canonical_id: "note-second" }),
    ]));
    mount();
    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());

    const viewport = root.querySelector<HTMLElement>(".spatial-canvas-viewport")!;
    const minimap = root.querySelector<HTMLButtonElement>(".spatial-canvas-minimap")!;
    const event = new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true });
    minimap.dispatchEvent(event);

    expect(event.defaultPrevented).toBe(true);
    await vi.waitFor(() => expect(viewport.scrollLeft).toBeGreaterThan(0));
  });

  it("uses canonical positions for display and viewport culling", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("anchor", 0, { type: "text", text: "Anchor" }),
      node("first", 100, { canonical_id: "note-first" }),
    ], {
      "note-first": { x: 900, y: 40, width: 100, height: 80 },
    }));
    mount();
    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="anchor"]')).not.toBeNull());

    const viewport = root.querySelector<HTMLElement>(".spatial-canvas-viewport")!;
    expect(root.querySelector('[data-canvas-node-id="first"]')).toBeNull();

    Object.defineProperty(viewport, "scrollLeft", { configurable: true, value: 700 });
    viewport.dispatchEvent(new Event("scroll"));
    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());

    const card = root.querySelector<HTMLElement>('[data-canvas-node-id="first"]')!;
    expect(card.dataset.scopeId).toBe("canvas-card");
    expect(card.style.left).toBe("900px");
    expect(card.style.top).toBe("40px");
  });

  it("draws the core-selected edges when the view uses its default predicate set", async () => {
    const edge: SavedViewEdge = {
      predicate: "relation",
      source: "./Alpha.md",
      target: "Bravo.md",
      origins: ["authored"],
    };
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ]));
    hostMock.savedViewRun.mockResolvedValue({ edges: [edge] });
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-edge-predicate="relation"]')).not.toBeNull());
    expect(hostMock.savedViewRun).toHaveBeenCalledWith({
      id: "spatial",
      focused_note: null,
      cursor: null,
      page_size: 1000,
    });
    expect(root.querySelector('[data-canvas-edge-predicate="relation"]')?.getAttribute("aria-label"))
      .toContain("relation");
    expect(root.querySelector<SVGSVGElement>(".spatial-canvas-edges")?.style.width).toBe("300px");
  });

  it("refreshes projected edges when the index changes", async () => {
    const edge: SavedViewEdge = {
      predicate: "relation",
      source: "Alpha.md",
      target: "Bravo.md",
      origins: ["authored"],
    };
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { edgePredicates: ["relation"] }));
    hostMock.savedViewRun.mockResolvedValueOnce({ edges: [] }).mockResolvedValueOnce({ edges: [edge] });
    mount();
    await vi.waitFor(() => expect(hostMock.savedViewRun).toHaveBeenCalledTimes(1));

    setState("indexVersion", 1);

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-edge-predicate="relation"]')).not.toBeNull());
    expect(hostMock.savedViewRun).toHaveBeenCalledTimes(2);
  });

  it("reprojects edges when a canonical endpoint's path is renamed", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ]));
    hostMock.savedViewRun.mockResolvedValue({ edges: [{
      predicate: "relation",
      source: "Moved\\Alpha.md",
      target: "Bravo.md",
      origins: ["authored"],
    }] });
    mount();

    await vi.waitFor(() => expect(hostMock.savedViewRun).toHaveBeenCalledTimes(1));
    expect(root.querySelector('[data-canvas-edge-predicate="relation"]')).toBeNull();

    await publishFileRename("Alpha.md", "Moved\\Alpha.md");
    await publishIndexUpdate();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-edge-predicate="relation"]')).not.toBeNull());
  });

  it("connects cards through the keyboard target action using canonical note paths", async () => {
    useNotePaths();
    editorRegistryMock.editorSessionFor.mockReturnValue({ status: () => ({ kind: "clean" }) });
    const revision = { size: 5, mtime_ms: 1, hash: "source" };
    hostMock.noteRead.mockResolvedValue({
      path: "Alpha.md",
      text: "",
      revision,
      note_entity_id: "note-first",
      lossy: false,
      vault_read_only: false,
    });
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: null, prompt_predicates: ["relation"] } }));
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!.click();

    await vi.waitFor(() => expect(hostMock.savedViewWriteBack).toHaveBeenCalledTimes(1));
    expect(editorRegistryMock.editorSessionFor).toHaveBeenCalledWith("vault", "Alpha.md");
    expect(root.querySelector('[aria-label="Relation"]')).toBeNull();
    expect(hostMock.savedViewWriteBack).toHaveBeenCalledWith({
      action: "connect",
      view_id: "spatial",
      source_path: "Alpha.md",
      target_path: "Bravo.md",
      base: revision,
      target: { scope: "file" },
      predicate: "relation",
      replace_of: null,
      replace_app_revision: null,
    });
  });

  it("does not connect a source note with unsaved editor changes", async () => {
    useNotePaths();
    editorRegistryMock.editorSessionFor.mockReturnValue({ status: () => ({ kind: "dirty" }) });
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: "relation", prompt_predicates: [] } }));
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!.click();

    await vi.waitFor(() => expect(root.textContent).toContain("Save Alpha.md first"));
    expect(editorRegistryMock.editorSessionFor).toHaveBeenCalledWith("vault", "Alpha.md");
    expect(hostMock.savedViewWriteBack).not.toHaveBeenCalled();
  });

  it("writes a block-scoped connection from the dragged origin block", async () => {
    hostMock.noteIdentityPath.mockImplementation(async (id: string) => id === "note-second" ? "Bravo.md" : null);
    hostMock.blockIdentityPath.mockImplementation(async (id: string) => id === "block-first" ? "Alpha.md" : null);
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "block-first", subpath: "#^block-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: "relation", prompt_predicates: [] } }));
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    const source = root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!;
    source.dispatchEvent(pointerEvent("pointerdown"));
    window.dispatchEvent(pointerEvent("pointermove", 1, 260, 42));
    expect(root.querySelector<SVGLineElement>(".spatial-canvas-edge-preview")?.getAttribute("x2")).toBe("260");
    root.querySelector<HTMLElement>('[data-canvas-node-id="second"]')!.dispatchEvent(pointerEvent("pointerup", 1, 250, 40));

    await vi.waitFor(() => expect(hostMock.savedViewWriteBack).toHaveBeenCalledTimes(1));
    expect(hostMock.savedViewWriteBack).toHaveBeenCalledWith(expect.objectContaining({
      action: "connect",
      source_path: "Alpha.md",
      target_path: "Bravo.md",
      target: { scope: "block", block_id: "block-first" },
    }));
  });

  it("asks for a predicate when the view declares multiple connect choices", async () => {
    useNotePaths();
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: null, prompt_predicates: ["relation", "other_relation"] } }));
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!.click();

    const select = root.querySelector<HTMLSelectElement>('[aria-label="Relation"]')!;
    expect(Array.from(select.options).map((option) => option.value)).toEqual(["relation", "other_relation"]);
    expect(root.querySelector('[aria-label="Choose a relation"]')!.textContent).toContain("Alpha.md → Bravo.md");
    select.value = "other_relation";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect cards"]')!.click();

    await vi.waitFor(() => expect(hostMock.savedViewWriteBack).toHaveBeenCalledTimes(1));
    expect(hostMock.savedViewWriteBack).toHaveBeenCalledWith(expect.objectContaining({ predicate: "other_relation" }));
  });

  it("confirms a cardinality-one replacement with the value and revision returned by core", async () => {
    useNotePaths();
    const existing = "[[Old]]";
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: "relation", prompt_predicates: [] } }));
    hostMock.savedViewWriteBack
      .mockResolvedValueOnce({ outcome: "confirmation_required", existing, app_revision: ["head-1"] })
      .mockResolvedValueOnce({ outcome: "saved", revision: { size: 0, mtime_ms: null, hash: "saved" } });
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!.click();

    await vi.waitFor(() => expect(hostMock.askYesNo).toHaveBeenCalledTimes(1));
    expect(hostMock.askYesNo.mock.calls[0]?.[0]).toContain(existing);
    expect(hostMock.savedViewWriteBack).toHaveBeenNthCalledWith(2, expect.objectContaining({
      replace_of: existing,
      replace_app_revision: ["head-1"],
    }));
  });

  it("names failed domain and range sides and confirms before connecting", async () => {
    useNotePaths();
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: "relation", prompt_predicates: [] } }));
    hostMock.savedViewWriteBack
      .mockResolvedValueOnce({ outcome: "domain_range_confirmation_required", failed_sides: ["domain", "range"] })
      .mockResolvedValueOnce({ outcome: "saved", revision: { size: 5, mtime_ms: 1, hash: "saved" } });
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!.click();

    await vi.waitFor(() => expect(hostMock.askYesNo).toHaveBeenCalledTimes(1));
    expect(hostMock.askYesNo.mock.calls[0]?.[0]).toContain("source note");
    expect(hostMock.askYesNo.mock.calls[0]?.[0]).toContain("domain");
    expect(hostMock.askYesNo.mock.calls[0]?.[0]).toContain("target note");
    expect(hostMock.askYesNo.mock.calls[0]?.[0]).toContain("range");
    await vi.waitFor(() => expect(hostMock.savedViewWriteBack).toHaveBeenCalledTimes(2));
    expect(hostMock.savedViewWriteBack).toHaveBeenNthCalledWith(2, expect.objectContaining({
      confirmed_domain_range: ["domain", "range"],
    }));
  });

  it("does not retry a connection when the domain or range confirmation is declined", async () => {
    useNotePaths();
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: "relation", prompt_predicates: [] } }));
    hostMock.savedViewWriteBack.mockResolvedValueOnce({
      outcome: "domain_range_confirmation_required",
      failed_sides: ["domain"],
    });
    hostMock.askYesNo.mockResolvedValue(false);
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!.click();

    await vi.waitFor(() => expect(root.textContent).toContain("Connection cancelled."));
    expect(hostMock.askYesNo.mock.calls[0]?.[0]).toContain("source note");
    expect(hostMock.savedViewWriteBack).toHaveBeenCalledTimes(1);
  });

  it("rechecks the source session before writing a confirmed replacement", async () => {
    useNotePaths();
    const sourceStatus: { current: { kind: "clean" | "dirty" } } = { current: { kind: "clean" } };
    editorRegistryMock.editorSessionFor.mockReturnValue({ status: () => sourceStatus.current });
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: "relation", prompt_predicates: [] } }));
    hostMock.savedViewWriteBack.mockResolvedValueOnce({
      outcome: "confirmation_required",
      existing: "[[Old]]",
      app_revision: ["head-1"],
    });
    let confirmReplacement: ((confirmed: boolean) => void) | undefined;
    hostMock.askYesNo.mockImplementation(() => new Promise<boolean>((resolve) => {
      confirmReplacement = resolve;
    }));
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!.click();

    await vi.waitFor(() => expect(hostMock.askYesNo).toHaveBeenCalledTimes(1));
    sourceStatus.current = { kind: "dirty" };
    confirmReplacement?.(true);

    await vi.waitFor(() => expect(root.textContent).toContain("Save Alpha.md first"));
    expect(hostMock.savedViewWriteBack).toHaveBeenCalledTimes(1);
  });

  it("shows a stale connection conflict without retrying the write", async () => {
    useNotePaths();
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: "relation", prompt_predicates: [] } }));
    hostMock.savedViewWriteBack.mockResolvedValue({
      outcome: "conflict",
      disk: null,
      reason: "The source changed.",
    });
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!.click();

    await vi.waitFor(() => expect(root.textContent).toContain("The source changed."));
    expect(hostMock.savedViewWriteBack).toHaveBeenCalledTimes(1);
  });

  it("does not send duplicate connection actions while the first write is pending", async () => {
    useNotePaths();
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: "relation", prompt_predicates: [] } }));
    let completeWrite: ((result: unknown) => void) | undefined;
    hostMock.savedViewWriteBack.mockImplementation(() => new Promise((resolve) => {
      completeWrite = resolve;
    }));
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    const targetAction = root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!;
    targetAction.click();
    targetAction.dispatchEvent(new MouseEvent("click", { bubbles: true }));

    await vi.waitFor(() => expect(hostMock.savedViewWriteBack).toHaveBeenCalledTimes(1));
    expect(root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')?.disabled).toBe(true);
    expect(hostMock.savedViewWriteBack).toHaveBeenCalledTimes(1);

    completeWrite?.({
      outcome: "saved",
      revision: { size: 0, mtime_ms: null, hash: "saved" },
    });
    await vi.waitFor(() => expect(root.textContent).toContain("Connection saved."));
  });

  it("reports a card whose canonical note no longer resolves without writing", async () => {
    hostMock.noteIdentityPath.mockResolvedValue(null);
    hostMock.blockIdentityPath.mockResolvedValue(null);
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
    ], {}, { onConnect: { predicate: "relation", prompt_predicates: [] } }));
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect from Alpha.md"]')!.click();
    root.querySelector<HTMLButtonElement>('button[aria-label="Connect to Bravo.md"]')!.click();

    await vi.waitFor(() => expect(root.textContent).toContain("A selected card no longer resolves"));
    expect(hostMock.savedViewWriteBack).not.toHaveBeenCalled();
  });

  it("shows an empty-canvas message without drawing edges or connect controls", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([]));
    hostMock.savedViewRun.mockResolvedValue({ edges: [{
      predicate: "relation",
      source: "Alpha.md",
      target: "Bravo.md",
      origins: ["authored"],
    }] });
    mount();

    await vi.waitFor(() => expect(root.textContent).toContain("This canvas has no cards."));
    expect(root.querySelector(".spatial-canvas-edges")).toBeNull();
    expect(root.querySelector(".spatial-canvas-connect-control")).toBeNull();
    expect(hostMock.savedViewWriteBack).not.toHaveBeenCalled();
  });

  it("reports an invalid declared canvas instead of showing connect controls", async () => {
    hostMock.savedViewRead.mockRejectedValue(new Error("invalid on_connect declaration"));
    mount();

    await vi.waitFor(() => expect(root.textContent).toContain("Canvas could not be loaded"));
    expect(root.textContent).toContain("invalid on_connect declaration");
    expect(root.querySelector(".spatial-canvas-connect-control")).toBeNull();
    expect(hostMock.savedViewWriteBack).not.toHaveBeenCalled();
  });

  it("keeps the cards visible and reports an edge-query failure", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
    ], {}, { edgePredicates: ["relation"] }));
    hostMock.savedViewRun.mockRejectedValue(new Error("offline"));
    mount();

    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());
    await vi.waitFor(() => {
      expect(root.textContent).toContain("Canvas connections could not be loaded");
      expect(root.textContent).toContain("offline");
    });
  });

  it("mounts a live editor only while focused and restores its selection after blur", async () => {
    const selection = { ranges: [{ anchor: 4, head: 9 }], mainIndex: 0 };
    const states: Array<{ selection?: unknown; scrollTop?: number; scrollLeft?: number } | undefined> = [];
    const cleanup = vi.fn();
    mirrorMock.mountLiveMirror.mockImplementation(async (options: { viewState?: { selection?: unknown; scrollTop?: number; scrollLeft?: number } }) => {
      states.push(options.viewState);
      if (options.viewState && !options.viewState.selection) {
        options.viewState.selection = selection;
        options.viewState.scrollTop = 38;
        options.viewState.scrollLeft = 12;
      }
      return cleanup;
    });
    mount();
    await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Static card"));
    expect(mirrorMock.mountLiveMirror).not.toHaveBeenCalled();

    const card = root.querySelector<HTMLElement>(".spatial-canvas-card-session")!;
    card.focus();
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));
    expect(root.querySelector<HTMLElement>(".cm-lp-embed-live")?.hidden).toBe(false);

    const outside = document.createElement("button");
    document.body.append(outside);
    outside.focus();
    await vi.waitFor(() => expect(cleanup).toHaveBeenCalledTimes(1));
    expect(root.querySelector<HTMLElement>(".cm-lp-embed-live")?.hidden).toBe(true);
    expect(root.querySelector<HTMLElement>(".cm-lp-embed-static")?.hidden).toBe(false);

    card.focus();
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(2));
    expect(states[1]).toBe(states[0]);
    expect(states[1]?.selection).toEqual(selection);
    expect(states[1]?.scrollTop).toBe(38);
    expect(states[1]?.scrollLeft).toBe(12);
    outside.remove();
  });

  it("activates a card on primary pointer down", async () => {
    mount();
    await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Static card"));
    expect(mirrorMock.mountLiveMirror).not.toHaveBeenCalled();

    root.querySelector<HTMLElement>(".spatial-canvas-card-session")!.dispatchEvent(
      new MouseEvent("pointerdown", { bubbles: true, button: 0 }),
    );
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    expect(root.querySelector<HTMLElement>(".cm-lp-embed-live")?.hidden).toBe(false);
  });

  it("preserves caret and selection when a culled card mounts again", async () => {
    const selection = { ranges: [{ anchor: 4, head: 9 }], mainIndex: 0 };
    const firstCleanup = vi.fn();
    mirrorMock.mountLiveMirror.mockImplementation(async (options: { viewState?: { selection?: unknown; scrollTop?: number; scrollLeft?: number }; content: { path: string } }) => {
      if (options.viewState && !options.viewState.selection) {
        options.viewState.selection = selection;
        options.viewState.scrollTop = 38;
        options.viewState.scrollLeft = 12;
      }
      return options.content.path === "note-first.md" ? firstCleanup : vi.fn();
    });
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("next", 1_000, { canonical_id: "note-next" }),
    ]));
    hostMock.noteIdentityPath.mockImplementation(async (id: string) => `${id}.md`);
    mount();
    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());
    await focusCard();
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    const viewport = root.querySelector<HTMLElement>(".spatial-canvas-viewport")!;
    Object.defineProperty(viewport, "scrollLeft", { configurable: true, value: 1_000 });
    viewport.dispatchEvent(new Event("scroll"));
    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).toBeNull());
    expect(firstCleanup).toHaveBeenCalledTimes(1);

    Object.defineProperty(viewport, "scrollLeft", { configurable: true, value: 0 });
    viewport.dispatchEvent(new Event("scroll"));
    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());
    await focusCard();
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(2));
    expect(mirrorMock.mountLiveMirror.mock.calls[1]?.[0].viewState).toBe(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].viewState);
    expect(mirrorMock.mountLiveMirror.mock.calls[1]?.[0].viewState.selection).toEqual(selection);
    expect(mirrorMock.mountLiveMirror.mock.calls[1]?.[0].viewState.scrollTop).toBe(38);
    expect(mirrorMock.mountLiveMirror.mock.calls[1]?.[0].viewState.scrollLeft).toBe(12);
  });

  it("retries an unavailable note identity after the rename is published", async () => {
    hostMock.noteIdentityPath.mockResolvedValueOnce(null).mockResolvedValue("Moved/Alpha.md");
    mount();
    await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-card [role=status]")?.textContent).toMatch(/unavailable/i));
    await focusCard();

    setState("noteIdentityVersion", state.noteIdentityVersion + 1);
    await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Static card"));

    expect(hostMock.noteIdentityPath).toHaveBeenCalledTimes(2);
    expect(hostMock.embedLoad).toHaveBeenCalledWith("Moved/Alpha.md", "Moved/Alpha.md");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content.path).toBe("Moved/Alpha.md");
  });

  it("keeps a focused canonical note session through an in-app rename", async () => {
    const cleanup = vi.fn();
    hostMock.noteIdentityPath.mockResolvedValueOnce("Old/Alpha.md").mockResolvedValue("Moved/Alpha.md");
    mirrorMock.mountLiveMirror.mockResolvedValue(cleanup);
    mount();
    await focusCard();
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content.path).toBe("Old/Alpha.md");

    await publishFileRename("Old/Alpha.md", "Moved/Alpha.md");
    await vi.waitFor(() => expect(hostMock.embedLoad).toHaveBeenLastCalledWith("Moved/Alpha.md", "Moved/Alpha.md"));
    await settle();

    expect(hostMock.noteIdentityPath).toHaveBeenCalledTimes(2);
    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1);
    expect(cleanup).not.toHaveBeenCalled();
    expect(root.querySelector<HTMLElement>(".cm-lp-embed-live")?.hidden).toBe(false);
  });

  it("keeps a focused block session through an in-app rename of its source note", async () => {
    const cleanup = vi.fn();
    hostMock.blockIdentityPath.mockResolvedValueOnce("Old/Alpha.md").mockResolvedValue("Moved/Alpha.md");
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("block-card", 0, {
      subpath: "#^block-current",
      canonical_id: "block-current",
    })]));
    mirrorMock.mountLiveMirror.mockResolvedValue(cleanup);
    mount();
    await focusCard("block-card");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content.path).toBe("Old/Alpha.md");

    await publishFileRename("Old/Alpha.md", "Moved/Alpha.md");
    await vi.waitFor(() => expect(hostMock.embedLoad).toHaveBeenLastCalledWith("Moved/Alpha.md#^block-current", "Moved/Alpha.md"));
    await settle();

    expect(hostMock.blockIdentityPath).toHaveBeenCalledTimes(2);
    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1);
    expect(cleanup).not.toHaveBeenCalled();
    expect(root.querySelector<HTMLElement>(".cm-lp-embed-live")?.hidden).toBe(false);
  });

  it("keeps a focused block session through a rapid in-app rename chain", async () => {
    const cleanup = vi.fn();
    let finishFirstRename!: (path: string) => void;
    const firstRename = new Promise<string>((resolve) => { finishFirstRename = resolve; });
    hostMock.blockIdentityPath
      .mockResolvedValueOnce("Old/Alpha.md")
      .mockReturnValueOnce(firstRename)
      .mockResolvedValueOnce("New/Alpha.md")
      .mockResolvedValueOnce("Final/Alpha.md")
      .mockResolvedValue("New/Alpha.md");
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("block-card", 0, {
      subpath: "#^block-current",
      canonical_id: "block-current",
    })]));
    mirrorMock.mountLiveMirror.mockResolvedValue(cleanup);
    mount();
    await focusCard("block-card");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    await publishFileRename("Old/Alpha.md", "Mid/Alpha.md");
    await vi.waitFor(() => expect(hostMock.blockIdentityPath).toHaveBeenCalledTimes(2));
    await publishFileRename("Mid/Alpha.md", "New/Alpha.md");
    await vi.waitFor(() => expect(hostMock.blockIdentityPath).toHaveBeenCalledTimes(3));

    finishFirstRename("Mid/Alpha.md");
    await vi.waitFor(() => expect(hostMock.embedLoad).toHaveBeenLastCalledWith(
      "New/Alpha.md#^block-current",
      "New/Alpha.md",
    ));
    await settle();

    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1);
    expect(cleanup).not.toHaveBeenCalled();
    expect(root.querySelector<HTMLElement>(".cm-lp-embed-live")?.hidden).toBe(false);

    await publishFileRename("New/Alpha.md", "Final/Alpha.md");
    await vi.waitFor(() => expect(hostMock.embedLoad).toHaveBeenLastCalledWith(
      "Final/Alpha.md#^block-current",
      "Final/Alpha.md",
    ));
    await settle();

    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1);
    expect(cleanup).not.toHaveBeenCalled();
  });

  it("re-resolves a loaded block card after an index update moves it to another note", async () => {
    const oldPathCleanup = vi.fn();
    hostMock.blockIdentityPath.mockResolvedValueOnce("Old/Alpha.md").mockResolvedValue("Moved/Alpha.md");
    mirrorMock.mountLiveMirror.mockResolvedValueOnce(oldPathCleanup).mockResolvedValue(vi.fn());
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("block-card", 0, {
      subpath: "#^block-current",
      canonical_id: "block-current",
    })]));
    mount();
    await focusCard("block-card");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content.path).toBe("Old/Alpha.md");

    await publishFileChange("Old/Alpha.md");
    await publishIndexUpdate();
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(2));

    expect(hostMock.blockIdentityPath).toHaveBeenCalledTimes(2);
    expect(oldPathCleanup).toHaveBeenCalledTimes(1);
    expect(hostMock.embedLoad).toHaveBeenNthCalledWith(2, "Moved/Alpha.md#^block-current", "Moved/Alpha.md");
    expect(mirrorMock.mountLiveMirror.mock.calls[1]?.[0].content.path).toBe("Moved/Alpha.md");
  });

  it("keeps a focused block session through unrelated index updates and renames", async () => {
    const cleanup = vi.fn();
    hostMock.blockIdentityPath.mockResolvedValue("Alpha.md");
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("block-card", 0, {
      subpath: "#^block-current",
      canonical_id: "block-current",
    })]));
    mirrorMock.mountLiveMirror.mockResolvedValue(cleanup);
    mount();
    await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Static card"));
    await focusCard("block-card");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    await publishFileChange("Other.md");
    await publishIndexUpdate();
    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1);
    expect(hostMock.blockIdentityPath).toHaveBeenCalledTimes(1);
    expect(cleanup).not.toHaveBeenCalled();
    expect(root.querySelector<HTMLElement>(".cm-lp-embed-live")?.hidden).toBe(false);

    await publishFileRename("Other.md", "Moved/Other.md");
    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1);
    expect(hostMock.blockIdentityPath).toHaveBeenCalledTimes(1);
    expect(cleanup).not.toHaveBeenCalled();
    expect(root.querySelector<HTMLElement>(".cm-lp-embed-live")?.hidden).toBe(false);
  });

  it("ignores an older card load that finishes after an identity refresh", async () => {
    let finishOldLoad!: (content: {
      target: { path: string; line: null; fragment_missing: false };
      note: { html: string };
      slice: null;
    }) => void;
    const oldLoad = new Promise<{
      target: { path: string; line: null; fragment_missing: false };
      note: { html: string };
      slice: null;
    }>((resolve) => { finishOldLoad = resolve; });
    hostMock.noteIdentityPath.mockResolvedValueOnce("Old/Alpha.md").mockResolvedValue("Moved/Alpha.md");
    hostMock.embedLoad.mockImplementationOnce(() => oldLoad);
    mount();
    await focusCard();
    await vi.waitFor(() => expect(hostMock.embedLoad).toHaveBeenCalledWith("Old/Alpha.md", "Old/Alpha.md"));

    setState("noteIdentityVersion", state.noteIdentityVersion + 1);
    await vi.waitFor(() => expect(hostMock.embedLoad).toHaveBeenCalledWith("Moved/Alpha.md", "Moved/Alpha.md"));
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    finishOldLoad({
      target: { path: "Old/Alpha.md", line: null, fragment_missing: false },
      note: { html: "<p>Old card</p>" },
      slice: null,
    });
    await settle();

    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content.path).toBe("Moved/Alpha.md");
    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1);
    expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Static card");
    expect(root.querySelector(".cm-lp-embed-static")?.textContent).not.toContain("Old card");
  });

  it("retries a block card after its renamed target is published", async () => {
    hostMock.blockIdentityPath.mockResolvedValueOnce("Old/Alpha.md").mockResolvedValue("Moved/Alpha.md");
    hostMock.embedLoad.mockResolvedValueOnce(null).mockResolvedValue({
      target: { path: "Moved/Alpha.md", line: 4, fragment_missing: false },
      note: { html: '<p data-sourcepos="4:1-4:12">Static block</p>' },
      slice: {
        block_id: "block-current",
        anchor: "authored-anchor",
        heading_path: null,
        line: 4,
        ordinal: 2,
        ambiguous: false,
      },
    });
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("block-card", 0, {
      subpath: "#^block-current",
      canonical_id: "block-current",
    })]));
    mount();
    await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-card [role=status]")?.textContent).toMatch(/unavailable/i));
    await focusCard("block-card");

    setState("noteIdentityVersion", state.noteIdentityVersion + 1);
    await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Static block"));

    expect(hostMock.embedLoad).toHaveBeenNthCalledWith(2, "Moved/Alpha.md#^block-current", "Moved/Alpha.md");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content.path).toBe("Moved/Alpha.md");
  });

  it("renders only an unanchored block card's resolved list item before mounting its focused mirror", async () => {
    hostMock.blockIdentityPath.mockResolvedValue("Alpha.md");
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("unanchored", 0, {
      subpath: "#^block-unanchored",
      canonical_id: "block-unanchored",
    })]));
    hostMock.embedLoad.mockResolvedValue({
      target: { path: "Alpha.md", line: 2, fragment_missing: false },
      note: {
        html: [
          '<ul data-sourcepos="1:1-4:14">',
          '<li data-sourcepos="1:3-1:12"><p data-sourcepos="1:5-1:12">First item</p></li>',
          '<li data-sourcepos="2:3-3:14"><p data-sourcepos="2:5-2:13">Target item</p>',
          '<ul data-sourcepos="3:5-3:14"><li data-sourcepos="3:7-3:14">Nested child</li></ul></li>',
          '<li data-sourcepos="4:3-4:11"><p data-sourcepos="4:5-4:11">Last item</p></li>',
          '</ul>',
        ].join(""),
      },
      slice: {
        block_id: "block-unanchored",
        anchor: null,
        heading_path: null,
        line: 2,
        ordinal: 1,
        ambiguous: false,
      },
    });
    mount();
    await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Target item"));

    const staticCard = root.querySelector<HTMLElement>(".cm-lp-embed-static")!;
    const list = staticCard.firstElementChild!;
    expect(list.children).toHaveLength(1);
    expect(staticCard.textContent).toBe("Target itemNested child");
    expect(staticCard.textContent).not.toContain("First item");
    expect(staticCard.textContent).not.toContain("Last item");

    await focusCard("unanchored");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content).toMatchObject({
      path: "Alpha.md",
      blockId: "block-unanchored",
      anchor: null,
      headingPath: null,
      line: 2,
      ordinal: 1,
    });
  });

  it("keeps an unanchored heading card's section in static mode", async () => {
    hostMock.blockIdentityPath.mockResolvedValue("Alpha.md");
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("heading", 0, {
      subpath: "#^heading-canonical",
      canonical_id: "heading-canonical",
    })]));
    hostMock.embedLoad.mockResolvedValue({
      target: { path: "Alpha.md", line: 2, fragment_missing: false },
      note: {
        html: [
          '<h2 data-sourcepos="2:1-2:9">Heading</h2>',
          '<p data-sourcepos="3:1-3:12">Section body</p>',
          '<h2 data-sourcepos="5:1-5:8">Other</h2>',
          '<p data-sourcepos="6:1-6:12">Other body</p>',
        ].join(""),
      },
      slice: {
        block_id: "heading-canonical",
        anchor: null,
        heading_path: null,
        line: 2,
        ordinal: 0,
        ambiguous: false,
      },
    });
    mount();
    await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Heading"));

    const staticCard = root.querySelector<HTMLElement>(".cm-lp-embed-static")!;
    expect(staticCard.textContent).toContain("Section body");
    expect(staticCard.textContent).not.toContain("Other body");

    await focusCard("heading");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content).toMatchObject({
      path: "Alpha.md",
      blockId: "heading-canonical",
      line: 2,
      ordinal: 0,
      anchor: null,
      headingPath: null,
    });
  });

  it("seeds a block card's own identity into live mirror ancestors", async () => {
    hostMock.blockIdentityPath.mockResolvedValue("Alpha.md");
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("block-card", 0, {
      subpath: "#^one",
      canonical_id: "one",
    })]));
    hostMock.embedLoad.mockResolvedValue({
      target: { path: "Alpha.md", line: 1, fragment_missing: false },
      note: { html: "<p>Block content</p>" },
      slice: {
        block_id: "one",
        anchor: "one",
        heading_path: null,
        line: 1,
        ambiguous: false,
      },
    });
    mount();
    await focusCard("block-card");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].ancestors).toEqual(new Set([
      "Alpha.md",
      "Alpha.md#^one",
    ]));
  });

  it("follows a renamed heading by canonical ID in the static and live card views", async () => {
    hostMock.blockIdentityPath.mockResolvedValue("Alpha.md");
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("heading-card", 0, {
      subpath: "#Heading",
      canonical_id: "heading-canonical",
    })]));
    hostMock.embedLoad.mockImplementation(async (target: string) => target === "Alpha.md#^heading-canonical"
      ? {
        target: { path: "Alpha.md", line: 2, fragment_missing: false },
        note: {
          html: '<h2 data-sourcepos="2:1-2:9">Renamed</h2><p data-sourcepos="3:1-3:12">Section body</p><h2 data-sourcepos="5:1-5:8">Other</h2><p data-sourcepos="6:1-6:12">Other body</p>',
        },
        slice: {
          block_id: "heading-canonical",
          anchor: null,
          heading_path: null,
          line: 2,
          ordinal: 0,
          ambiguous: false,
        },
      }
      : {
        target: { path: "Alpha.md", line: null, fragment_missing: true },
        note: null,
        slice: null,
      });
    mount();
    await focusCard("heading-card");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    expect(hostMock.embedLoad).toHaveBeenCalledWith("Alpha.md#^heading-canonical", "Alpha.md");
    expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Section body");
    expect(root.querySelector(".cm-lp-embed-static")?.textContent).not.toContain("Other body");
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content).toMatchObject({
      path: "Alpha.md",
      blockId: "heading-canonical",
      headingPath: "Heading",
    });
  });

  it("mounts only cards intersecting the viewport and binds visible note cards by canonical identity", async () => {
    const firstCleanup = vi.fn();
    hostMock.savedViewRead.mockResolvedValue(documentWith(
      Array.from({ length: 2_000 }, (_, index) => node(`node-${index}`, index * 1_000, {
        canonical_id: `note-${index}`,
      })),
    ));
    hostMock.noteIdentityPath.mockImplementation(async (id: string) => `${id}.md`);
    mirrorMock.mountLiveMirror.mockResolvedValue(firstCleanup);
    mount();
    await focusCard("node-0");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    const viewport = root.querySelector<HTMLElement>(".spatial-canvas-viewport")!;
    viewport.dispatchEvent(new Event("scroll"));
    await settle();

    expect(root.querySelectorAll(".spatial-canvas-card")).toHaveLength(1);
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content.path).toBe("note-0.md");

    Object.defineProperty(viewport, "scrollLeft", { configurable: true, value: 1_500_000 });
    viewport.dispatchEvent(new Event("scroll"));
    await settle();
    await settle();

    expect(root.querySelectorAll(".spatial-canvas-card")).toHaveLength(1);
    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1);
    expect(firstCleanup).toHaveBeenCalledTimes(1);
  });

  it("disposes a mirror that finishes mounting after its card leaves the viewport", async () => {
    const pending = new Map<string, (dispose: () => void) => void>();
    const firstCleanup = vi.fn();
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("next", 1_000, { canonical_id: "note-next" }),
    ]));
    hostMock.noteIdentityPath.mockImplementation(async (id: string) => `${id}.md`);
    mirrorMock.mountLiveMirror.mockImplementation((options: { content: { path: string } }) =>
      new Promise((resolve) => pending.set(options.content.path, resolve)),
    );
    mount();
    await focusCard("first");
    await vi.waitFor(() => expect(pending.has("note-first.md")).toBe(true));

    const viewport = root.querySelector<HTMLElement>(".spatial-canvas-viewport")!;
    Object.defineProperty(viewport, "scrollLeft", { configurable: true, value: 1_000 });
    viewport.dispatchEvent(new Event("scroll"));
    await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).toBeNull());

    pending.get("note-first.md")?.(firstCleanup);
    await vi.waitFor(() => expect(firstCleanup).toHaveBeenCalledTimes(1));
  });

  it("does not fall back to a stale file path when a canonical note identity is unavailable", async () => {
    hostMock.noteIdentityPath.mockResolvedValue(null);
    hostMock.savedViewRun.mockResolvedValue(queryResult([
      nodeStyleRow("Old/Alpha.md", "Old/Alpha.md", "rgb(200, 0, 0)"),
    ]));
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("missing", 0, {
      canonical_id: "note-missing",
      file: "Old/Alpha.md",
    })]));
    mount();
    await settle();
    await settle();

    expect(mirrorMock.mountLiveMirror).not.toHaveBeenCalled();
    expect(root.querySelector(".spatial-canvas-card [role=status]")?.textContent).toMatch(/unavailable/i);
    expect(root.querySelector<HTMLElement>('[data-canvas-node-id="missing"]')?.style.backgroundColor).toBe("");
  });

  it("keeps a canonical card unavailable when its identity lookup fails", async () => {
    hostMock.noteIdentityPath.mockRejectedValue(new Error("file unavailable"));
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("unreadable", 0, {
      canonical_id: "note-unreadable",
      file: "Old/Alpha.md",
    })]));
    mount();
    await settle();
    await settle();

    expect(mirrorMock.mountLiveMirror).not.toHaveBeenCalled();
    expect(root.querySelector(".spatial-canvas-card [role=status]")?.textContent).toMatch(/unavailable/i);
  });

  it("uses the stored path for an imported file card without a canonical identity", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("unresolved", 0, {
      canonical_id: undefined,
      file: "資料/entry.md",
    })]));
    mount();
    await settle();
    await settle();

    expect(hostMock.noteIdentityPath).not.toHaveBeenCalled();
    expect(hostMock.embedLoad).toHaveBeenCalledWith("資料/entry.md", "資料/entry.md");
    expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Static card");
    await focusCard("unresolved");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content.path).toBe("資料/entry.md");
  });

  it("keeps a missing path-only file card unavailable", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("missing-file", 0, {
      canonical_id: undefined,
      file: "remote/entry.md",
    })]));
    hostMock.embedLoad.mockResolvedValue(null);
    mount();
    await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-card [role=status]")?.textContent).toMatch(/unavailable/i));

    expect(hostMock.noteIdentityPath).not.toHaveBeenCalled();
    expect(mirrorMock.mountLiveMirror).not.toHaveBeenCalled();
  });

  it("resolves a block card by its canonical block ID before mounting the shared session mirror", async () => {
    hostMock.blockIdentityPath.mockResolvedValue("Moved/Alpha.md");
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("block-card", 0, {
      subpath: "#^authored-anchor",
      canonical_id: "block-alias",
      file: "Old/Alpha.md",
    })]));
    hostMock.embedLoad.mockResolvedValue({
      target: { path: "Moved/Alpha.md", line: 4, fragment_missing: false },
      note: { html: '<p data-sourcepos="4:1-4:10">Block content</p>' },
      slice: {
        block_id: "block-current",
        anchor: "authored-anchor",
        heading_path: null,
        line: 4,
        ambiguous: false,
      },
    });
    mount();
    await focusCard("block-card");
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    expect(hostMock.blockIdentityPath).toHaveBeenCalledWith("block-alias");
    expect(hostMock.embedLoad).toHaveBeenCalledWith("Moved/Alpha.md#^block-alias", "Moved/Alpha.md");
    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledWith(expect.objectContaining({
      content: expect.objectContaining({
        path: "Moved/Alpha.md",
        blockId: "block-current",
        anchor: "authored-anchor",
      }),
      vaultKey: "vault",
      scope: "/vault",
    }));
  });

  it("does not fall back to a stale file path when a canonical block identity is unavailable", async () => {
    hostMock.blockIdentityPath.mockResolvedValue(null);
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("missing-block", 0, {
      subpath: "#^old-anchor",
      canonical_id: "block-missing",
      file: "Old/Alpha.md",
    })]));
    mount();
    await settle();
    await settle();

    expect(hostMock.embedLoad).not.toHaveBeenCalled();
    expect(mirrorMock.mountLiveMirror).not.toHaveBeenCalled();
    expect(root.querySelector(".spatial-canvas-card [role=status]")?.textContent).toMatch(/unavailable/i);
  });

  it("keeps an evicted block unavailable when loading its current path fails", async () => {
    hostMock.blockIdentityPath.mockResolvedValue("Moved/Alpha.md");
    hostMock.embedLoad.mockRejectedValue(new Error("file unavailable"));
    hostMock.savedViewRun.mockResolvedValue(queryResult([
      nodeStyleRow("block-current", "Moved/Alpha.md", "rgb(0, 0, 200)", "block-current"),
    ]));
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("evicted", 0, {
      subpath: "#^block-current",
      canonical_id: "block-current",
      file: "Old/Alpha.md",
    })]));
    mount();
    await settle();
    await settle();

    expect(hostMock.embedLoad).toHaveBeenCalledWith("Moved/Alpha.md#^block-current", "Moved/Alpha.md");
    expect(mirrorMock.mountLiveMirror).not.toHaveBeenCalled();
    expect(root.querySelector(".spatial-canvas-card [role=status]")?.textContent).toMatch(/file unavailable/i);
    expect(root.querySelector<HTMLElement>('[data-canvas-node-id="evicted"]')?.style.backgroundColor).toBe("rgb(0, 0, 200)");
  });

  it("does not mount a live mirror for a non-note card", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("attachment", 0, {
      canonical_id: undefined,
      file: "media/item.png",
    })]));
    hostMock.embedLoad.mockResolvedValue({
      target: { path: "media/item.png", line: null, fragment_missing: false },
      note: null,
      slice: null,
    });
    mount();
    await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-static")?.textContent).toMatch(/attachments are not shown/i));

    root.querySelector<HTMLElement>(".spatial-canvas-card-session")?.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
    await settle();

    expect(mirrorMock.mountLiveMirror).not.toHaveBeenCalled();
  });

  it("shows a status message when the saved canvas cannot be loaded", async () => {
    hostMock.savedViewRead.mockRejectedValue(new Error("unavailable"));
    mount();
    await settle();

    expect(root.querySelector("[role=status]")?.textContent).toMatch(/canvas/i);
    expect(root.querySelector(".spatial-canvas-viewport")).toBeNull();
  });

  it("keeps a card visible with an error message when its session cannot mount", async () => {
    mirrorMock.mountLiveMirror.mockRejectedValue(new Error("session unavailable"));
    mount();
    await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-static")?.textContent).toContain("Static card"));
    await focusCard();
    await vi.waitFor(() => expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1));

    expect(root.querySelector(".spatial-canvas-card [role=status]")?.textContent).toMatch(/could not be loaded/i);
  });

  it("reports an unavailable viewport instead of leaving an empty pane", async () => {
    observedSize = { width: 0, height: 0 };
    hostMock.savedViewRead.mockResolvedValue(documentWith([]));
    mount();
    await settle();

    expect(root.querySelector("[role=status]")?.textContent).toMatch(/viewport/i);
  });

  it("shows the empty-canvas state when a measured canvas has no nodes", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([]));
    mount();
    await vi.waitFor(() => expect(root.querySelector("[role=status]")?.textContent).toMatch(/no cards/i));

    expect(root.querySelector(".spatial-canvas-card")).toBeNull();
  });

  it("does not mount a card whose identity lookup finishes after it leaves the viewport", async () => {
    const pending = new Map<string, (path: string | null) => void>();
    hostMock.savedViewRead.mockResolvedValue(documentWith([
      node("first", 0, { canonical_id: "note-first" }),
      node("next", 1_000, { canonical_id: "note-next" }),
    ]));
    hostMock.noteIdentityPath.mockImplementation((id: string) => new Promise((resolve) => {
      pending.set(id, resolve);
    }));
    mount();
    await settle();
    await settle();

    const viewport = root.querySelector<HTMLElement>(".spatial-canvas-viewport")!;
    Object.defineProperty(viewport, "scrollLeft", { configurable: true, value: 700 });
    viewport.dispatchEvent(new Event("scroll"));
    await settle();
    await settle();

    await focusCard("next");
    pending.get("note-next")?.("Next.md");
    await settle();
    await settle();
    pending.get("note-first")?.("First.md");
    await settle();

    expect(mirrorMock.mountLiveMirror).toHaveBeenCalledTimes(1);
    expect(mirrorMock.mountLiveMirror.mock.calls[0]?.[0].content.path).toBe("Next.md");
  });

  it("keeps a newer canvas when an older saved-view request resolves last", async () => {
    const pending = new Map<string, (document: SavedViewDocument) => void>();
    hostMock.savedViewRead.mockImplementation((id: string) => new Promise((resolve) => {
      pending.set(id, resolve);
    }));
    root = document.createElement("div");
    document.body.append(root);
    const [viewId, setViewId] = createSignal("older");
    dispose = render(() => <CanvasPanel viewId={viewId()} vaultKey="vault" vaultRoot="/vault" />, root);
    await settle();

    setViewId("newer");
    await settle();
    pending.get("newer")?.(documentWith([node("newer-card", 0, { type: "text", text: "new" })]));
    await settle();
    pending.get("older")?.(documentWith([node("older-card", 0, { type: "text", text: "old" })]));
    await settle();

    expect(root.querySelector('[data-canvas-node-id="newer-card"]')).not.toBeNull();
    expect(root.querySelector('[data-canvas-node-id="older-card"]')).toBeNull();
  });

  it("normalizes stored coordinates so the first card remains visible when the origin is far away", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([node("offset", 40_000, { y: -80_000 })]));
    mount();
    await settle();
    await settle();

    const card = root.querySelector<HTMLElement>(".spatial-canvas-card");
    expect(card).not.toBeNull();
    expect(card?.style.left).toBe("0px");
    expect(card?.style.top).toBe("0px");
  });

  describe("zoom and arranging cards", () => {
    function keyDown(target: Element, key: string, init: KeyboardEventInit = {}) {
      const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
      target.dispatchEvent(event);
      return event;
    }

    it("zooms the world layer and culls cards in world units", async () => {
      hostMock.savedViewRead.mockResolvedValue(documentWith([
        node("first", 0, { canonical_id: "note-first" }),
        node("second", 1200, { file: "Bravo.md", canonical_id: "note-second" }),
      ]));
      mount();
      await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());
      // 400 px wide at 100%: the card at 1200 is outside the viewport and its overscan.
      expect(root.querySelector('[data-canvas-node-id="second"]')).toBeNull();

      const zoomOut = root.querySelector<HTMLButtonElement>('[aria-label="Zoom out"]')!;
      for (let step = 0; step < 6; step++) zoomOut.click();
      const world = root.querySelector<HTMLElement>(".spatial-canvas-world")!;
      expect(world.dataset.zoom).toBe("0.25");
      expect(world.style.transform).toBe("scale(0.25)");
      expect(root.querySelector<HTMLElement>(".spatial-canvas-sizer")!.style.width).toBe(`${1300 * 0.25}px`);
      await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
      expect(root.querySelector('[aria-label^="Zoom 25%"]')).not.toBeNull();
      expect(zoomOut.disabled).toBe(true);

      const viewport = root.querySelector<HTMLElement>(".spatial-canvas-viewport")!;
      expect(keyDown(viewport, "0").defaultPrevented).toBe(true);
      expect(world.dataset.zoom).toBe("1");
      keyDown(viewport, "+");
      expect(world.dataset.zoom).toBe("1.1");
    });

    it("zooms with Ctrl and the wheel or a trackpad pinch, and leaves plain scrolling alone", async () => {
      mount();
      await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-world")).not.toBeNull());
      const viewport = root.querySelector<HTMLElement>(".spatial-canvas-viewport")!;
      const plain = new WheelEvent("wheel", { deltaY: 100, bubbles: true, cancelable: true });
      viewport.dispatchEvent(plain);
      expect(plain.defaultPrevented).toBe(false);
      const pinch = new WheelEvent("wheel", { deltaY: -100, ctrlKey: true, bubbles: true, cancelable: true });
      viewport.dispatchEvent(pinch);
      expect(pinch.defaultPrevented).toBe(true);
      expect(Number(root.querySelector<HTMLElement>(".spatial-canvas-world")!.dataset.zoom)).toBeGreaterThan(1);
    });

    it("moves the top left card on screen and leaves the others, and the space, where they were", async () => {
      hostMock.savedViewRead.mockResolvedValue(documentWith([
        node("first", 0, { canonical_id: "note-first" }),
        node("second", 200, { y: 100, file: "Bravo.md", canonical_id: "note-second" }),
      ]));
      hostMock.canvasCardsMove.mockReturnValue(new Promise(() => {}));
      mount();
      await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
      const card = (id: string) => root.querySelector<HTMLElement>(`[data-canvas-node-id="${id}"]`)!;
      const place = (id: string) => [card(id).style.left, card(id).style.top];
      const press = (id: string, key: string) => keyDown(card(id).querySelector(".spatial-canvas-move-control")!, key);

      press("first", "ArrowRight");
      press("first", "ArrowDown");
      expect(place("first")).toEqual(["16px", "16px"]);
      expect(place("second")).toEqual(["200px", "100px"]);

      // Moving the far card inwards must not shrink the space and pull a scrolled view along.
      press("second", "ArrowLeft");
      expect(root.querySelector<HTMLElement>(".spatial-canvas-sizer")!.style.width).toBe("300px");

      root.querySelector<HTMLButtonElement>('[aria-label="Zoom to fit every card"]')!.click();
      expect(place("first")).toEqual(["0px", "0px"]);
    });

    it("makes room to scroll when a card goes past the left edge, so the others stay put", async () => {
      hostMock.savedViewRead.mockResolvedValue(documentWith([
        node("first", 0, { canonical_id: "note-first" }),
        node("second", 200, { file: "Bravo.md", canonical_id: "note-second" }),
      ]));
      hostMock.canvasCardsMove.mockReturnValue(new Promise(() => {}));
      mount();
      await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="second"]')).not.toBeNull());
      const sizer = root.querySelector<HTMLElement>(".spatial-canvas-sizer")!;
      const viewportElement = root.querySelector<HTMLElement>(".spatial-canvas-viewport")!;
      expect(sizer.style.minWidth).toBe("");

      keyDown(root.querySelector('[data-canvas-node-id="first"] .spatial-canvas-move-control')!, "ArrowLeft");
      // 16px of new world on the left needs 16px of scroll range beyond the view.
      expect(sizer.style.minWidth).toBe(`${16 + viewportElement.clientWidth}px`);

      root.querySelector<HTMLButtonElement>('[aria-label="Zoom to fit every card"]')!.click();
      expect(sizer.style.minWidth).toBe("");
    });

    it("drags a card by its move control and saves only its new coordinates", async () => {
      hostMock.savedViewRead.mockResolvedValue(documentWith([node("first", 0, { canonical_id: "note-first" })]));
      hostMock.canvasCardsMove.mockImplementation(async (request: { moves: Array<{ node_id: string; x: number; y: number }> }) => ({
        ...documentWith([node("first", 0, { canonical_id: "note-first" })], {
          "note-first": { x: request.moves[0]!.x, y: request.moves[0]!.y, width: 100, height: 80 },
        }),
        hash: "after-move",
      }));
      mount();
      await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());
      const handle = root.querySelector<HTMLElement>(".spatial-canvas-move-control")!;
      handle.dispatchEvent(pointerEvent("pointerdown", 7, 10, 10));
      window.dispatchEvent(pointerEvent("pointermove", 7, 60, 40));
      const card = root.querySelector<HTMLElement>('[data-canvas-node-id="first"]')!;
      expect(card.style.transform).toBe("translate(50px, 30px)");
      window.dispatchEvent(pointerEvent("pointerup", 7, 60, 40));

      await vi.waitFor(() => expect(hostMock.canvasCardsMove).toHaveBeenCalledTimes(1));
      expect(hostMock.canvasCardsMove).toHaveBeenCalledWith({
        view_id: "spatial",
        expected_hash: "revision",
        moves: [{ node_id: "first", x: 50, y: 30 }],
      });
      expect(card.style.transform).toBe("");
      expect(hostMock.savedViewWriteBack).not.toHaveBeenCalled();
    });

    it("moves a card with the arrow keys as one save, with the hash from the last save", async () => {
      hostMock.savedViewRead.mockResolvedValue(documentWith([
        node("anchor", 0, { type: "text", text: "Anchor" }),
        node("first", 200, { canonical_id: "note-first" }),
      ]));
      hostMock.canvasCardsMove.mockImplementation(async () => ({ ...documentWith([
        node("anchor", 0, { type: "text", text: "Anchor" }),
        node("first", 200, { canonical_id: "note-first" }),
      ], { "note-first": { x: 280, y: 16, width: 100, height: 80 } }), hash: "second" }));
      mount();
      await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"] .spatial-canvas-move-control')).not.toBeNull());
      const handle = root.querySelector<HTMLElement>('[data-canvas-node-id="first"] .spatial-canvas-move-control')!;
      const cardBefore = root.querySelector('[data-canvas-node-id="first"]');
      keyDown(handle, "ArrowRight");
      keyDown(handle, "ArrowRight", { shiftKey: true });
      keyDown(handle, "ArrowDown");
      // Shown at once, before the save, on the same element: focus and a live editor stay.
      expect(root.querySelector<HTMLElement>('[data-canvas-node-id="first"]')!.style.left).toBe("280px");
      expect(root.querySelector('[data-canvas-node-id="first"]')).toBe(cardBefore);

      await vi.waitFor(() => expect(hostMock.canvasCardsMove).toHaveBeenCalledTimes(1));
      expect(hostMock.canvasCardsMove.mock.calls[0]![0]).toEqual({
        view_id: "spatial",
        expected_hash: "revision",
        moves: [{ node_id: "first", x: 280, y: 16 }],
      });
      keyDown(root.querySelector<HTMLElement>('[data-canvas-node-id="first"] .spatial-canvas-move-control')!, "ArrowLeft");
      await vi.waitFor(() => expect(hostMock.canvasCardsMove).toHaveBeenCalledTimes(2));
      expect(hostMock.canvasCardsMove.mock.calls[1]![0]).toMatchObject({ expected_hash: "second", moves: [{ node_id: "first", x: 264, y: 16 }] });
    });

    it("shows the saved file again when the canvas changed on disk", async () => {
      hostMock.savedViewRead
        .mockResolvedValueOnce(documentWith([node("first", 0, { canonical_id: "note-first" })]))
        .mockResolvedValueOnce({
          ...documentWith([node("first", 0, { canonical_id: "note-first" })], {
            "note-first": { x: 0, y: 120, width: 100, height: 80 },
          }),
          hash: "disk",
        });
      hostMock.canvasCardsMove.mockRejectedValue({ code: "stale_plan", message: "changed" });
      mount();
      await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-move-control")).not.toBeNull());
      const handle = root.querySelector<HTMLElement>(".spatial-canvas-move-control")!;
      handle.dispatchEvent(pointerEvent("pointerdown", 3, 0, 0));
      window.dispatchEvent(pointerEvent("pointerup", 3, 40, 0));

      await vi.waitFor(() => expect(root.textContent).toContain("The canvas changed on disk, so the move was not saved."));
      await vi.waitFor(() => expect(root.querySelector<HTMLElement>('[data-canvas-node-id="first"]')!.style.top).toBe("120px"));
      expect(hostMock.savedViewRead).toHaveBeenCalledTimes(2);
    });
  });

  describe("adding, removing and exporting cards", () => {
    const saved = (nodes: ReturnType<typeof node>[], hash: string) => ({ ...documentWith(nodes), hash });

    it("adds the open note at the centre of the view", async () => {
      setState("current", "Bravo.md");
      hostMock.canvasCardsEdit.mockResolvedValue(saved([
        node("first", 0, { canonical_id: "note-first" }),
        node("added", 400, { file: "Bravo.md", canonical_id: "note-second" }),
      ], "after-add"));
      mount();
      await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());
      root.querySelector<HTMLButtonElement>(".spatial-canvas-edit button")!.click();

      await vi.waitFor(() => expect(hostMock.canvasCardsEdit).toHaveBeenCalledTimes(1));
      // The 400 by 300 view is centred on (200, 150); a note card is 400 by 400.
      expect(hostMock.canvasCardsEdit).toHaveBeenCalledWith({
        view_id: "spatial",
        expected_hash: "revision",
        add: [{ kind: "note", path: "Bravo.md", x: 0, y: -50 }],
        remove: [],
        texts: [],
      });
      await vi.waitFor(() => expect(root.textContent).toContain("Added Bravo.md to the canvas."));
      setState("current", null);
    });

    it("adds a text card from the form and closes it", async () => {
      hostMock.canvasCardsEdit.mockResolvedValue(saved([
        node("first", 0, { canonical_id: "note-first" }),
        node("text", 200, { type: "text", text: "Item", file: undefined }),
      ], "after-text"));
      mount();
      await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="first"]')).not.toBeNull());
      const addText = Array.from(root.querySelectorAll<HTMLButtonElement>(".spatial-canvas-edit button")).find((button) => button.textContent === "Add text")!;
      addText.click();
      const textarea = root.querySelector<HTMLTextAreaElement>(".spatial-canvas-text-form textarea")!;
      textarea.value = "  Item  ";
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
      root.querySelector<HTMLFormElement>(".spatial-canvas-text-form")!.requestSubmit();

      await vi.waitFor(() => expect(hostMock.canvasCardsEdit).toHaveBeenCalledTimes(1));
      expect(hostMock.canvasCardsEdit.mock.calls[0]![0].add).toEqual([{ kind: "text", text: "Item", x: 70, y: 90 }]);
      await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-text-form")).toBeNull());
      await vi.waitFor(() => expect(root.querySelector('[data-canvas-node-id="text"]')).not.toBeNull());
    });

    it("saves a text card's new text when the box loses focus", async () => {
      const textNode = (text: string) => node("text", 200, { type: "text", text, file: undefined });
      hostMock.savedViewRead.mockResolvedValue(saved([textNode("Item")], "revision"));
      hostMock.canvasCardsEdit.mockResolvedValue(saved([textNode("Changed")], "after-edit"));
      mount();
      await vi.waitFor(() => expect(root.querySelector('[aria-label="Edit card text"]')).not.toBeNull());
      root.querySelector<HTMLButtonElement>('[aria-label="Edit card text"]')!.click();
      const box = root.querySelector<HTMLTextAreaElement>('[aria-label="Card text"]')!;
      box.value = "Changed";
      box.dispatchEvent(new Event("input", { bubbles: true }));
      box.dispatchEvent(new FocusEvent("blur"));

      await vi.waitFor(() => expect(hostMock.canvasCardsEdit).toHaveBeenCalledTimes(1));
      expect(hostMock.canvasCardsEdit.mock.calls[0]![0].texts).toEqual([{ node_id: "text", text: "Changed" }]);
      await vi.waitFor(() => expect(root.querySelector('[aria-label="Card text"]')).toBeNull());
      expect(root.textContent).toContain("Changed");
    });

    it("removes a card only after the person confirms", async () => {
      hostMock.canvasCardsEdit.mockResolvedValue(saved([], "after-remove"));
      hostMock.askYesNo.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
      mount();
      await vi.waitFor(() => expect(root.querySelector(".spatial-canvas-remove-control")).not.toBeNull());
      root.querySelector<HTMLButtonElement>(".spatial-canvas-remove-control")!.click();
      await settle();
      expect(hostMock.canvasCardsEdit).not.toHaveBeenCalled();
      expect(hostMock.askYesNo.mock.calls[0]![0]).toContain("The note stays in the vault.");

      root.querySelector<HTMLButtonElement>(".spatial-canvas-remove-control")!.click();
      await vi.waitFor(() => expect(hostMock.canvasCardsEdit).toHaveBeenCalledWith({
        view_id: "spatial",
        expected_hash: "revision",
        add: [],
        remove: ["first"], texts: [],
      }));
      await vi.waitFor(() => expect(root.textContent).toContain("This canvas has no cards."));
    });

    it("exports to a new file and says where", async () => {
      hostMock.canvasExport.mockResolvedValue("Spatial 2.canvas");
      mount();
      await vi.waitFor(() => expect(root.querySelector('[aria-label="Export as an Obsidian canvas"]')).not.toBeNull());
      root.querySelector<HTMLButtonElement>('[aria-label="Export as an Obsidian canvas"]')!.click();
      await vi.waitFor(() => expect(root.textContent).toContain("Exported to Spatial 2.canvas."));
      expect(hostMock.canvasExport).toHaveBeenCalledWith("spatial");
    });
  });
});

describe("an empty canvas over a view with a source", () => {
  it("offers to add the matching notes, and adds each once", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentWith([]));
    hostMock.savedViewRun.mockResolvedValue(queryResult([
      nodeStyleRow("a", "Alpha.md", "x"),
      nodeStyleRow("b", "Bravo.md", "x"),
      nodeStyleRow("b2", "Bravo.md", "x", "block"),
    ]));
    hostMock.canvasCardsEdit.mockResolvedValue(documentWith([node("first", 0)]));
    mount();
    const button = () => [...root.querySelectorAll("button")].find((each) => each.textContent?.trim() === "Add matching notes");
    await vi.waitFor(() => expect(button()).toBeDefined());
    expect(hostMock.canvasCardsEdit).not.toHaveBeenCalled();
    button()!.click();
    await vi.waitFor(() => expect(hostMock.canvasCardsEdit).toHaveBeenCalledWith(expect.objectContaining({
      add: [{ kind: "note", path: "Alpha.md", x: 0, y: 0 }, { kind: "note", path: "Bravo.md", x: 440, y: 0 }],
    })));
  });
});
