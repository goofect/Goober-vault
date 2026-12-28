import type { CanvasNode } from "../../host";
import type { CanvasWorldBounds, CanvasViewport, PositionedCanvasEdge } from "./viewport";
import { edgeArrows } from "./viewport";

export interface CanvasGraphicLine {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  color: string;
  opacity?: number;
}

export const CANVAS_MINIMAP_NODE_OPACITY = 0.45;

export interface CanvasMiniMapRect {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface CanvasMiniMapLayout {
  width: number;
  height: number;
  scale: number;
  offsetX: number;
  offsetY: number;
  nodes: CanvasMiniMapRect[];
  viewport: Omit<CanvasMiniMapRect, "id">;
}

export interface CanvasDrawStyle {
  edgeColor: string;
  labelColor: string;
  surfaceColor: string;
  labelFont: string;
  lineWidth: number;
  arrowLength: number;
  arrowWidth: number;
}

export interface CanvasMiniMapDrawStyle {
  nodeColor: string;
  viewportColor: string;
  lineWidth: number;
}

export function canvasEdgeSegments(
  edges: readonly PositionedCanvasEdge[],
  scrollLeft: number,
  scrollTop: number,
  color: string,
  arrowLength = 6,
  arrowWidth = 3,
): CanvasGraphicLine[] {
  const segments: CanvasGraphicLine[] = [];
  for (const edge of edges) {
    const x1 = edge.x1 - scrollLeft;
    const y1 = edge.y1 - scrollTop;
    const x2 = edge.x2 - scrollLeft;
    const y2 = edge.y2 - scrollTop;
    segments.push({ x1, y1, x2, y2, color });

    const arrows = edgeArrows(edge);
    const head = (tipX: number, tipY: number, angle: number) => {
      const backX = tipX - Math.cos(angle) * arrowLength;
      const backY = tipY - Math.sin(angle) * arrowLength;
      const sideX = Math.sin(angle) * arrowWidth;
      const sideY = -Math.cos(angle) * arrowWidth;
      segments.push({ x1: tipX, y1: tipY, x2: backX + sideX, y2: backY + sideY, color });
      segments.push({ x1: tipX, y1: tipY, x2: backX - sideX, y2: backY - sideY, color });
    };
    const angle = Math.atan2(y2 - y1, x2 - x1);
    if (arrows.end) head(x2, y2, angle);
    if (arrows.start) head(x1, y1, angle + Math.PI);
  }
  return segments;
}

export function canvasMiniMapLayout(
  nodes: readonly CanvasNode[],
  bounds: CanvasWorldBounds,
  viewport: CanvasViewport,
  width: number,
  height: number,
  padding = 8,
): CanvasMiniMapLayout | null {
  if (
    nodes.length === 0
    || !Number.isFinite(width)
    || !Number.isFinite(height)
    || width <= 0
    || height <= 0
    || !Number.isFinite(padding)
    || !Number.isFinite(bounds.left)
    || !Number.isFinite(bounds.top)
    || !Number.isFinite(bounds.width)
    || !Number.isFinite(bounds.height)
    || bounds.width <= 0
    || bounds.height <= 0
    || !Number.isFinite(viewport.left)
    || !Number.isFinite(viewport.top)
    || !Number.isFinite(viewport.width)
    || !Number.isFinite(viewport.height)
    || viewport.width < 0
    || viewport.height < 0
    || nodes.some((node) => [node.x, node.y, node.width, node.height].some((value) => !Number.isFinite(value)) || node.width < 0 || node.height < 0)
  ) return null;

  padding = Math.max(0, padding);
  const availableWidth = width - 2 * padding;
  const availableHeight = height - 2 * padding;
  if (availableWidth <= 0 || availableHeight <= 0) return null;

  const scale = Math.min(availableWidth / bounds.width, availableHeight / bounds.height);
  if (!Number.isFinite(scale) || scale <= 0) return null;
  const mapWidth = bounds.width * scale;
  const mapHeight = bounds.height * scale;
  const offsetX = (width - mapWidth) / 2;
  const offsetY = (height - mapHeight) / 2;
  const mapRight = offsetX + mapWidth;
  const mapBottom = offsetY + mapHeight;
  const projectedNodes = nodes.map((node) => ({
    id: node.id,
    x: offsetX + (node.x - bounds.left) * scale,
    y: offsetY + (node.y - bounds.top) * scale,
    width: Math.max(0, node.width * scale),
    height: Math.max(0, node.height * scale),
  }));
  const viewportWidth = Math.min(mapWidth, Math.max(0, viewport.width * scale));
  const viewportHeight = Math.min(mapHeight, Math.max(0, viewport.height * scale));
  const viewportX = clamp(offsetX + viewport.left * scale, offsetX, mapRight - viewportWidth);
  const viewportY = clamp(offsetY + viewport.top * scale, offsetY, mapBottom - viewportHeight);

  return {
    width,
    height,
    scale,
    offsetX,
    offsetY,
    nodes: projectedNodes,
    viewport: { x: viewportX, y: viewportY, width: viewportWidth, height: viewportHeight },
  };
}

export function canvasMinimapToWorld(
  layout: CanvasMiniMapLayout,
  bounds: CanvasWorldBounds,
  x: number,
  y: number,
): { x: number; y: number } {
  const pointX = Number.isFinite(x) ? x : layout.offsetX;
  const pointY = Number.isFinite(y) ? y : layout.offsetY;
  return {
    x: bounds.left + clamp((pointX - layout.offsetX) / layout.scale, 0, bounds.width),
    y: bounds.top + clamp((pointY - layout.offsetY) / layout.scale, 0, bounds.height),
  };
}

/** True when no written note supports the edge: its only origin is `inferred`. */
export function isInferredEdge(edge: PositionedCanvasEdge): boolean {
  return edge.edge.origins.length > 0 && edge.edge.origins.every((origin) => origin === "inferred");
}

export function drawCanvasEdges(
  context: CanvasRenderingContext2D,
  edges: readonly PositionedCanvasEdge[],
  viewport: CanvasViewport,
  style: CanvasDrawStyle,
): void {
  context.clearRect(0, 0, viewport.width, viewport.height);
  context.lineWidth = style.lineWidth;
  context.lineCap = "round";
  context.strokeStyle = style.edgeColor;
  context.fillStyle = style.labelColor;
  context.font = style.labelFont;

  for (const edge of edges) {
    // An edge only the declared rules imply is dashed, so it reads as implied, not written.
    context.setLineDash(isInferredEdge(edge) ? [style.lineWidth * 4, style.lineWidth * 3] : []);
    for (const segment of canvasEdgeSegments(
      [edge],
      viewport.left,
      viewport.top,
      style.edgeColor,
      style.arrowLength,
      style.arrowWidth,
    )) {
      context.beginPath();
      context.moveTo(segment.x1, segment.y1);
      context.lineTo(segment.x2, segment.y2);
      context.stroke();
    }
    context.setLineDash([]);

    const labelX = edge.labelX - viewport.left;
    const labelY = edge.labelY - viewport.top - 4;
    context.lineWidth = Math.max(style.lineWidth * 3, 1);
    context.strokeStyle = style.surfaceColor;
    context.strokeText(edge.label ?? edge.edge.predicate, labelX, labelY);
    context.fillStyle = style.labelColor;
    context.fillText(edge.label ?? edge.edge.predicate, labelX, labelY);
    context.lineWidth = style.lineWidth;
    context.strokeStyle = style.edgeColor;
  }
}

export function drawCanvasEdgeLabels(
  context: CanvasRenderingContext2D,
  edges: readonly PositionedCanvasEdge[],
  viewport: CanvasViewport,
  style: CanvasDrawStyle,
): void {
  context.clearRect(0, 0, viewport.width, viewport.height);
  context.font = style.labelFont;
  context.lineWidth = Math.max(style.lineWidth * 3, 1);
  context.strokeStyle = style.surfaceColor;
  context.fillStyle = style.labelColor;
  for (const edge of edges) {
    context.strokeText(edge.label ?? edge.edge.predicate, edge.labelX - viewport.left, edge.labelY - viewport.top - 4);
    context.fillText(edge.label ?? edge.edge.predicate, edge.labelX - viewport.left, edge.labelY - viewport.top - 4);
  }
}

export function canvasMiniMapLines(
  layout: CanvasMiniMapLayout,
  nodeColor: string,
  viewportColor: string,
): CanvasGraphicLine[] {
  const lines: CanvasGraphicLine[] = [];
  for (const node of layout.nodes) {
    if (node.width <= 0 || node.height <= 0) continue;
    lines.push(...rectangleLines(node, nodeColor).map((line) => ({
      ...line,
      opacity: CANVAS_MINIMAP_NODE_OPACITY,
    })));
  }
  lines.push(...rectangleLines(layout.viewport, viewportColor).map((line) => ({ ...line, opacity: 1 })));
  return lines;
}

export function drawCanvasMiniMap(
  context: CanvasRenderingContext2D,
  layout: CanvasMiniMapLayout,
  style: CanvasMiniMapDrawStyle,
): void {
  context.clearRect(0, 0, layout.width, layout.height);
  context.fillStyle = style.nodeColor;
  context.globalAlpha = CANVAS_MINIMAP_NODE_OPACITY;
  for (const node of layout.nodes) {
    if (node.width <= 0 || node.height <= 0) continue;
    context.fillRect(node.x, node.y, node.width, node.height);
  }
  context.globalAlpha = 1;
  context.lineWidth = style.lineWidth;
  context.strokeStyle = style.viewportColor;
  context.setLineDash([style.lineWidth * 2, style.lineWidth]);
  context.strokeRect(layout.viewport.x, layout.viewport.y, layout.viewport.width, layout.viewport.height);
  context.setLineDash([]);
}

export function buildGpuLineVertices(
  lines: readonly CanvasGraphicLine[],
  width: number,
  height: number,
): Float32Array {
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0 || lines.length === 0) {
    return new Float32Array();
  }
  const values: number[] = [];
  for (const line of lines) {
    if (![line.x1, line.y1, line.x2, line.y2].every(Number.isFinite)) continue;
    const color = parseCssColor(line.color);
    if (!color) continue;
    const opacity = Number.isFinite(line.opacity) ? clamp(line.opacity!, 0, 1) : 1;
    const alpha = color[3] * opacity;
    const premultipliedColor: [number, number, number, number] = [
      color[0] * alpha,
      color[1] * alpha,
      color[2] * alpha,
      alpha,
    ];
    appendGpuVertex(values, line.x1, line.y1, width, height, premultipliedColor);
    appendGpuVertex(values, line.x2, line.y2, width, height, premultipliedColor);
  }
  return new Float32Array(values);
}

export interface WebGpuLineRenderer {
  draw(lines: readonly CanvasGraphicLine[]): void;
  destroy(): void;
}

export interface WebGpuLineRenderers {
  renderers: WebGpuLineRenderer[];
  destroy(): void;
}

interface WebGpuBuffer {
  destroy(): void;
}

interface WebGpuPass {
  setPipeline(pipeline: unknown): void;
  setVertexBuffer(slot: number, buffer: WebGpuBuffer): void;
  draw(vertexCount: number): void;
  end(): void;
}

interface WebGpuEncoder {
  beginRenderPass(descriptor: Record<string, unknown>): WebGpuPass;
  finish(): unknown;
}

interface WebGpuCanvasTexture {
  createView(): unknown;
}

interface WebGpuCanvasContext {
  configure(options: { device: WebGpuDevice; format: string; alphaMode: "premultiplied" }): void;
  getCurrentTexture(): WebGpuCanvasTexture;
}

interface WebGpuDevice {
  readonly queue: {
    writeBuffer(buffer: WebGpuBuffer, offset: number, data: Float32Array): void;
    submit(commands: unknown[]): void;
  };
  readonly lost: Promise<{ reason?: string; message?: string }>;
  createShaderModule(descriptor: { code: string }): unknown;
  createRenderPipeline(descriptor: Record<string, unknown>): unknown;
  createBuffer(descriptor: { size: number; usage: number }): WebGpuBuffer;
  createCommandEncoder(): WebGpuEncoder;
  destroy(): void;
}

interface WebGpuAdapter {
  requestDevice(): Promise<WebGpuDevice>;
}

export interface WebGpuApi {
  requestAdapter(): Promise<WebGpuAdapter | null>;
  getPreferredCanvasFormat(): string;
}

export async function createWebGpuLineRenderers(
  canvases: readonly HTMLCanvasElement[],
  api: WebGpuApi | undefined = currentWebGpuApi(),
  onLost?: () => void,
): Promise<WebGpuLineRenderers | null> {
  if (!api || canvases.length === 0) return null;
  let device: WebGpuDevice | undefined;
  const renderers: WebGpuLineRenderer[] = [];
  try {
    const adapter = await api.requestAdapter();
    if (!adapter) return null;
    device = await adapter.requestDevice();
    const format = api.getPreferredCanvasFormat();
    const shader = device.createShaderModule({
      code: `
        struct VertexOut {
          @builtin(position) position: vec4f,
          @location(0) color: vec4f,
        }

        @vertex fn vertex_main(
          @location(0) position: vec2f,
          @location(1) color: vec4f,
        ) -> VertexOut {
          var output: VertexOut;
          output.position = vec4f(position, 0.0, 1.0);
          output.color = color;
          return output;
        }

        @fragment fn fragment_main(input: VertexOut) -> @location(0) vec4f {
          return input.color;
        }
      `,
    });
    const pipeline = device.createRenderPipeline({
      layout: "auto",
      vertex: {
        module: shader,
        entryPoint: "vertex_main",
        buffers: [{
          arrayStride: 24,
          attributes: [
            { shaderLocation: 0, offset: 0, format: "float32x2" },
            { shaderLocation: 1, offset: 8, format: "float32x4" },
          ],
        }],
      },
      fragment: { module: shader, entryPoint: "fragment_main", targets: [{ format }] },
      primitive: { topology: "line-list" },
    });

    for (const canvas of canvases) {
      const context = webGpuContext(canvas);
      if (!context) throw new Error("WebGPU canvas context is unavailable.");
      context.configure({ device, format, alphaMode: "premultiplied" });
      renderers.push(createGpuLineRenderer(canvas, context, device, pipeline));
    }
    void device.lost.then(() => onLost?.());
    return {
      renderers,
      destroy() {
        for (const renderer of renderers) renderer.destroy();
        device?.destroy();
      },
    };
  } catch {
    for (const renderer of renderers) renderer.destroy();
    device?.destroy();
    return null;
  }
}

function createGpuLineRenderer(
  canvas: HTMLCanvasElement,
  context: WebGpuCanvasContext,
  device: WebGpuDevice,
  pipeline: unknown,
): WebGpuLineRenderer {
  let buffer: WebGpuBuffer | undefined;
  let bufferSize = 0;
  let destroyed = false;
  return {
    draw(lines) {
      if (destroyed) throw new Error("WebGPU canvas renderer was destroyed.");
      const vertices = buildGpuLineVertices(lines, canvas.width, canvas.height);
      if (lines.length > 0 && vertices.length === 0) {
        throw new Error("Canvas colors could not be read by the WebGPU renderer.");
      }
      if (vertices.byteLength > bufferSize) {
        buffer?.destroy();
        bufferSize = Math.max(24, nextPowerOfTwo(vertices.byteLength));
        buffer = device.createBuffer({ size: bufferSize, usage: 0x20 | 0x08 });
      }
      if (vertices.length > 0 && buffer) device.queue.writeBuffer(buffer, 0, vertices);

      const encoder = device.createCommandEncoder();
      const pass = encoder.beginRenderPass({
        colorAttachments: [{
          view: context.getCurrentTexture().createView(),
          clearValue: { r: 0, g: 0, b: 0, a: 0 },
          loadOp: "clear",
          storeOp: "store",
        }],
      });
      if (vertices.length > 0 && buffer) {
        pass.setPipeline(pipeline);
        pass.setVertexBuffer(0, buffer);
        pass.draw(vertices.length / 6);
      }
      pass.end();
      device.queue.submit([encoder.finish()]);
    },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      buffer?.destroy();
    },
  };
}

function drawCanvasEdgeRectangle(rectangle: Omit<CanvasMiniMapRect, "id">, color: string): CanvasGraphicLine[] {
  const left = rectangle.x;
  const top = rectangle.y;
  const right = left + rectangle.width;
  const bottom = top + rectangle.height;
  return [
    { x1: left, y1: top, x2: right, y2: top, color },
    { x1: right, y1: top, x2: right, y2: bottom, color },
    { x1: right, y1: bottom, x2: left, y2: bottom, color },
    { x1: left, y1: bottom, x2: left, y2: top, color },
  ];
}

function rectangleLines(rectangle: Omit<CanvasMiniMapRect, "id">, color: string): CanvasGraphicLine[] {
  return drawCanvasEdgeRectangle(rectangle, color);
}

function currentWebGpuApi(): WebGpuApi | undefined {
  if (typeof navigator === "undefined") return undefined;
  const api = (navigator as Navigator & { gpu?: WebGpuApi }).gpu;
  return api && typeof api.requestAdapter === "function" && typeof api.getPreferredCanvasFormat === "function"
    ? api
    : undefined;
}

function webGpuContext(canvas: HTMLCanvasElement): WebGpuCanvasContext | null {
  const getContext = canvas.getContext as unknown as (kind: string) => WebGpuCanvasContext | null;
  return getContext.call(canvas, "webgpu");
}

function parseCssColor(color: string): [number, number, number, number] | null {
  const hex = color.trim().match(/^#([\da-f]{3,8})$/i)?.[1];
  if (hex) {
    const expanded = hex.length === 3 || hex.length === 4
      ? [...hex].map((value) => `${value}${value}`).join("")
      : hex;
    if (expanded.length === 6 || expanded.length === 8) {
      const red = Number.parseInt(expanded.slice(0, 2), 16) / 255;
      const green = Number.parseInt(expanded.slice(2, 4), 16) / 255;
      const blue = Number.parseInt(expanded.slice(4, 6), 16) / 255;
      const alpha = expanded.length === 8 ? Number.parseInt(expanded.slice(6, 8), 16) / 255 : 1;
      return [red, green, blue, alpha];
    }
    return null;
  }

  const rgb = color.trim().match(/^rgba?\(\s*([\d.]+)%?\s*,\s*([\d.]+)%?\s*,\s*([\d.]+)%?\s*(?:,\s*([\d.]+)\s*)?\)$/i);
  if (!rgb) return null;
  const channels = [rgb[1], rgb[2], rgb[3]].map((channel) => Number(channel));
  if (channels.some((channel) => !Number.isFinite(channel))) return null;
  const alpha = rgb[4] === undefined ? 1 : Number(rgb[4]);
  if (!Number.isFinite(alpha)) return null;
  const percent = /%/.test(color.slice(0, color.indexOf(")")));
  return [
    clamp(percent ? channels[0]! / 100 : channels[0]! / 255, 0, 1),
    clamp(percent ? channels[1]! / 100 : channels[1]! / 255, 0, 1),
    clamp(percent ? channels[2]! / 100 : channels[2]! / 255, 0, 1),
    clamp(alpha, 0, 1),
  ];
}

function appendGpuVertex(
  values: number[],
  x: number,
  y: number,
  width: number,
  height: number,
  color: readonly [number, number, number, number],
): void {
  values.push((x / width) * 2 - 1, 1 - (y / height) * 2, ...color);
}

function nextPowerOfTwo(value: number): number {
  let capacity = 1;
  while (capacity < value) capacity *= 2;
  return capacity;
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(value, max));
}
