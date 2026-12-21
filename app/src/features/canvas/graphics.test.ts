// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import type { CanvasNode, SavedViewEdge } from "../../host";
import {
  buildGpuLineVertices,
  canvasEdgeSegments,
  canvasMiniMapLines,
  canvasMiniMapLayout,
  canvasMinimapToWorld,
  createWebGpuLineRenderers,
  drawCanvasEdges,
  isInferredEdge,
  type CanvasDrawStyle,
  type WebGpuApi,
} from "./graphics";
import type { CanvasWorldBounds, CanvasViewport, PositionedCanvasEdge } from "./viewport";

function node(id: string, x: number, y: number, width = 40, height = 30): CanvasNode {
  return {
    id,
    type: "file",
    x,
    y,
    width,
    height,
    file: `${id}.md`,
    canonical_id: id,
    label: id,
  };
}

function edge(predicate: string, x1: number, y1: number, x2: number, y2: number): PositionedCanvasEdge {
  const source = node("Alpha", x1 - 20, y1 - 15);
  const target = node("Bravo", x2 - 20, y2 - 15);
  const saved: SavedViewEdge = {
    predicate,
    source: source.file!,
    target: target.file!,
    origins: ["authored"],
  };
  return {
    edge: saved,
    source,
    target,
    x1,
    y1,
    x2,
    y2,
    labelX: (x1 + x2) / 2,
    labelY: (y1 + y2) / 2,
  };
}

describe("canvas graphics", () => {
  it("maps all cards and the current viewport into a bounded minimap", () => {
    const nodes = [node("Alpha", 0, 0, 100, 50), node("Bravo", 200, 100, 100, 50)];
    const bounds: CanvasWorldBounds = { left: 0, top: 0, width: 300, height: 150 };
    const viewport: CanvasViewport = { left: 50, top: 20, width: 100, height: 50 };

    const layout = canvasMiniMapLayout(nodes, bounds, viewport, 320, 180, 10);

    expect(layout).toMatchObject({
      scale: 1,
      offsetX: 10,
      offsetY: 15,
      viewport: { x: 60, y: 35, width: 100, height: 50 },
    });
    expect(layout?.nodes).toEqual([
      { id: "Alpha", x: 10, y: 15, width: 100, height: 50 },
      { id: "Bravo", x: 210, y: 115, width: 100, height: 50 },
    ]);
  });

  it("maps a minimap point back to the matching world point and handles empty bounds", () => {
    const bounds: CanvasWorldBounds = { left: -40, top: 25, width: 200, height: 100 };
    const layout = canvasMiniMapLayout(
      [node("Alpha", -40, 25, 100, 50)],
      bounds,
      { left: 20, top: 10, width: 60, height: 30 },
      220,
      120,
      10,
    );
    expect(layout).not.toBeNull();
    expect(canvasMinimapToWorld(layout!, bounds, layout!.offsetX + 75, layout!.offsetY + 40))
      .toEqual({ x: 35, y: 65 });
    expect(canvasMiniMapLayout([], { left: 0, top: 0, width: 0, height: 0 }, {
      left: 0,
      top: 0,
      width: 100,
      height: 100,
    }, 220, 120)).toBeNull();
    expect(canvasMiniMapLayout([node("Alpha", 0, 0)], bounds, {
      left: 0,
      top: 0,
      width: 10,
      height: 10,
    }, 0, 120)).toBeNull();
    expect(canvasMiniMapLayout([node("Alpha", Number.POSITIVE_INFINITY, 0)], bounds, {
      left: 0,
      top: 0,
      width: 10,
      height: 10,
    }, 220, 120)).toBeNull();
  });

  it("projects each declared edge, arrowhead, and predicate label into the viewport", () => {
    const positioned = edge("related by user", 100, 80, 200, 80);

    const segments = canvasEdgeSegments([positioned], 50, 20, "rgb(10, 20, 30)");

    expect(segments).toHaveLength(3);
    expect(segments[0]).toMatchObject({ x1: 50, y1: 60, x2: 150, y2: 60 });
    expect(segments[1]).toMatchObject({ x1: 150, y1: 60 });
    expect(segments[2]).toMatchObject({ x1: 150, y1: 60 });
    expect(segments.every((segment) => segment.color === "rgb(10, 20, 30)")).toBe(true);
  });

  it("draws the selected predicate label on Canvas2D and emits clip-space WebGPU vertices", () => {
    const positioned = edge("declared predicate", 10, 20, 90, 60);
    const context = {
      clearRect: vi.fn(),
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke: vi.fn(),
      setLineDash: vi.fn(),
      strokeText: vi.fn(),
      fillText: vi.fn(),
      save: vi.fn(),
      restore: vi.fn(),
    } as unknown as CanvasRenderingContext2D;
    const style: CanvasDrawStyle = {
      edgeColor: "rgb(10, 20, 30)",
      labelColor: "rgb(40, 50, 60)",
      surfaceColor: "rgb(255, 255, 255)",
      labelFont: "12px system-ui",
      lineWidth: 1,
      arrowLength: 6,
      arrowWidth: 3,
    };

    drawCanvasEdges(context, [positioned], { left: 0, top: 0, width: 100, height: 80 }, style);

    expect(context.fillText).toHaveBeenCalledWith("declared predicate", 50, 36);
    const vertices = buildGpuLineVertices([
      { x1: 0, y1: 0, x2: 100, y2: 80, color: "rgb(10, 20, 30)" },
    ], 100, 80);
    expect([...vertices.slice(0, 2)]).toEqual([-1, 1]);
    expect(vertices[2]).toBeCloseTo(10 / 255);
    expect(vertices[3]).toBeCloseTo(20 / 255);
    expect(vertices[4]).toBeCloseTo(30 / 255);
    expect(vertices[5]).toBe(1);
    expect([...vertices.slice(6, 8)]).toEqual([1, -1]);
    expect(buildGpuLineVertices([], 0, 80)).toHaveLength(0);
  });

  it("dashes an edge that only the declared rules imply, and no other", () => {
    const written = edge("declared predicate", 10, 20, 90, 60);
    const implied = { ...edge("declared predicate", 10, 20, 90, 60), edge: { ...written.edge, origins: ["inferred"] } };
    const mixed = { ...written, edge: { ...written.edge, origins: ["authored", "inferred"] } };
    const dashes: number[][] = [];
    const context = {
      clearRect: vi.fn(),
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke: vi.fn(),
      setLineDash: vi.fn((pattern: number[]) => dashes.push(pattern)),
      strokeText: vi.fn(),
      fillText: vi.fn(),
    } as unknown as CanvasRenderingContext2D;
    const style: CanvasDrawStyle = {
      edgeColor: "rgb(10, 20, 30)",
      labelColor: "rgb(40, 50, 60)",
      surfaceColor: "rgb(255, 255, 255)",
      labelFont: "12px system-ui",
      lineWidth: 1,
      arrowLength: 6,
      arrowWidth: 3,
    };
    const viewport = { left: 0, top: 0, width: 100, height: 80 };

    expect(isInferredEdge(written)).toBe(false);
    expect(isInferredEdge(mixed)).toBe(false);
    expect(isInferredEdge(implied)).toBe(true);
    drawCanvasEdges(context, [written, implied, mixed], viewport, style);
    expect(dashes).toEqual([[], [], [4, 3], [], [], []]);
  });

  it("keeps Unicode predicate labels intact and clears empty edge input", () => {
    const positioned = edge("relación — 🧭", 10, 20, 90, 60);
    const clearRect = vi.fn();
    const stroke = vi.fn();
    const fillText = vi.fn();
    const context = {
      clearRect,
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke,
      setLineDash: vi.fn(),
      strokeText: vi.fn(),
      fillText,
    } as unknown as CanvasRenderingContext2D;
    const style: CanvasDrawStyle = {
      edgeColor: "rgb(10, 20, 30)",
      labelColor: "rgb(40, 50, 60)",
      surfaceColor: "rgb(255, 255, 255)",
      labelFont: "12px system-ui",
      lineWidth: 1,
      arrowLength: 6,
      arrowWidth: 3,
    };

    drawCanvasEdges(context, [positioned], { left: 0, top: 0, width: 100, height: 80 }, style);
    expect(fillText).toHaveBeenCalledWith("relación — 🧭", 50, 36);

    clearRect.mockClear();
    stroke.mockClear();
    fillText.mockClear();
    drawCanvasEdges(context, [], { left: 0, top: 0, width: 100, height: 80 }, style);
    expect(clearRect).toHaveBeenCalledWith(0, 0, 100, 80);
    expect(stroke).not.toHaveBeenCalled();
    expect(fillText).not.toHaveBeenCalled();
  });

  it("keeps minimap nodes translucent in premultiplied WebGPU output", () => {
    const bounds: CanvasWorldBounds = { left: 0, top: 0, width: 40, height: 30 };
    const layout = canvasMiniMapLayout([node("Alpha", 0, 0)], bounds, {
      left: 0,
      top: 0,
      width: 20,
      height: 20,
    }, 220, 120);
    const lines = canvasMiniMapLines(layout!, "rgb(100, 120, 140)", "rgb(10, 20, 30)");
    const nodeLine = lines[0]!;
    const viewportLine = lines[4]!;

    expect(nodeLine.opacity).toBeCloseTo(0.45);
    expect(viewportLine.opacity).toBe(1);
    const vertices = buildGpuLineVertices([nodeLine], layout!.width, layout!.height);
    expect(vertices[2]).toBeCloseTo((100 / 255) * 0.45);
    expect(vertices[3]).toBeCloseTo((120 / 255) * 0.45);
    expect(vertices[4]).toBeCloseTo((140 / 255) * 0.45);
    expect(vertices[5]).toBeCloseTo(0.45);
  });

  it("falls back cleanly when WebGPU has no adapter", async () => {
    const requestAdapter = vi.fn().mockResolvedValue(null);
    const renderers = await createWebGpuLineRenderers(
      [document.createElement("canvas")],
      { requestAdapter, getPreferredCanvasFormat: () => "bgra8unorm" },
    );

    expect(renderers).toBeNull();
    expect(requestAdapter).toHaveBeenCalledOnce();
  });

  it("draws and releases WebGPU line resources when the device is available", async () => {
    const pipeline = {};
    const pass = {
      setPipeline: vi.fn(),
      setVertexBuffer: vi.fn(),
      draw: vi.fn(),
      end: vi.fn(),
    };
    const createBuffer = vi.fn(() => ({ destroy: vi.fn() }));
    const encoder = { beginRenderPass: vi.fn(() => pass), finish: vi.fn(() => "command") };
    const device = {
      queue: { writeBuffer: vi.fn(), submit: vi.fn() },
      lost: new Promise<never>(() => {}),
      createShaderModule: vi.fn(() => ({})),
      createRenderPipeline: vi.fn(() => pipeline),
      createBuffer,
      createCommandEncoder: vi.fn(() => encoder),
      destroy: vi.fn(),
    };
    const context = {
      configure: vi.fn(),
      getCurrentTexture: () => ({ createView: () => "texture-view" }),
    };
    const canvas = document.createElement("canvas");
    Object.defineProperty(canvas, "getContext", {
      value: vi.fn((kind: string) => kind === "webgpu" ? context : null),
    });
    const api: WebGpuApi = {
      requestAdapter: async () => ({ requestDevice: async () => device }),
      getPreferredCanvasFormat: () => "bgra8unorm",
    };

    const renderers = await createWebGpuLineRenderers([canvas], api);
    expect(renderers).not.toBeNull();
    renderers!.renderers[0]!.draw([
      { x1: 0, y1: 0, x2: 20, y2: 10, color: "rgb(10, 20, 30)" },
    ]);
    renderers!.renderers[0]!.draw([
      { x1: 0, y1: 0, x2: 20, y2: 10, color: "rgb(10, 20, 30)" },
      { x1: 0, y1: 10, x2: 20, y2: 20, color: "rgb(10, 20, 30)" },
      { x1: 0, y1: 20, x2: 20, y2: 30, color: "rgb(10, 20, 30)" },
    ]);
    renderers!.renderers[0]!.draw([]);
    expect(context.configure).toHaveBeenCalledWith({ device, format: "bgra8unorm", alphaMode: "premultiplied" });
    expect(createBuffer).toHaveBeenCalledTimes(2);
    expect(createBuffer.mock.results[0]!.value.destroy).toHaveBeenCalledOnce();
    expect(device.queue.writeBuffer).toHaveBeenCalledTimes(2);
    expect(device.queue.submit).toHaveBeenCalledTimes(3);
    expect(pass.draw).toHaveBeenCalledTimes(2);
    expect(pass.draw).toHaveBeenCalledWith(2);
    renderers!.destroy();
    expect(createBuffer.mock.results[1]!.value.destroy).toHaveBeenCalledOnce();
    expect(device.destroy).toHaveBeenCalledOnce();
  });
});
