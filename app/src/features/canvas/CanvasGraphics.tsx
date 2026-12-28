import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import type { CanvasNode } from "../../host";
import type { CanvasWorldBounds, CanvasViewport, PositionedCanvasEdge } from "./viewport";
import {
  canvasEdgeSegments,
  canvasMiniMapLayout,
  canvasMiniMapLines,
  canvasMinimapToWorld,
  createWebGpuLineRenderers,
  drawCanvasEdgeLabels,
  drawCanvasEdges,
  drawCanvasMiniMap,
  type CanvasDrawStyle,
  type CanvasGraphicLine,
  type CanvasMiniMapDrawStyle,
  type WebGpuLineRenderers,
} from "./graphics";

export type CanvasRendererMode = "dom" | "canvas2d" | "webgpu";

const MAP_WIDTH = 224;
const MAP_HEIGHT = 144;
const MAP_GAP = 8;

export function CanvasGraphics(props: {
  edges: readonly PositionedCanvasEdge[];
  nodes: readonly CanvasNode[];
  bounds: CanvasWorldBounds;
  viewport: CanvasViewport;
  /** Canvas zoom: the world layer is scaled by this, and the edge and viewport sizes are in
   *  world units. Defaults to 1. */
  zoom?: number;
  onRendererMode: (mode: CanvasRendererMode) => void;
  onNavigate: (left: number, top: number) => void;
}) {
  let edgeCanvas!: HTMLCanvasElement;
  let gpuEdgeCanvas!: HTMLCanvasElement;
  let minimapCanvas!: HTMLCanvasElement;
  let gpuMinimapCanvas!: HTMLCanvasElement;
  let edgeColorSwatch!: HTMLSpanElement;
  let labelColorSwatch!: HTMLSpanElement;
  let surfaceColorSwatch!: HTMLSpanElement;
  let viewportColorSwatch!: HTMLSpanElement;
  let gpuRenderers: WebGpuLineRenderers | null = null;
  let gpuDeviceLost = false;
  let disposed = false;

  const [mode, setMode] = createSignal<CanvasRendererMode>("dom");
  const zoom = () => props.zoom ?? 1;
  // The minimap keeps its screen size at every zoom, so it is sized from the screen viewport.
  // It takes at most a third of each side, and a canvas too small for that goes without one.
  const miniMapSize = createMemo(() => {
    const availableWidth = props.viewport.width * zoom() / 3;
    const availableHeight = props.viewport.height * zoom() / 3;
    const width = Math.min(MAP_WIDTH, availableWidth, availableHeight * MAP_WIDTH / MAP_HEIGHT);
    const fittedWidth = width < 128 ? 0 : width;
    return { width: fittedWidth, height: fittedWidth * MAP_HEIGHT / MAP_WIDTH };
  });
  const miniMapLayout = createMemo(() => canvasMiniMapLayout(
    props.nodes,
    props.bounds,
    props.viewport,
    miniMapSize().width,
    miniMapSize().height,
  ));
  const miniMapPosition = createMemo(() => ({
    left: props.viewport.left + Math.max(MAP_GAP, props.viewport.width * zoom() - miniMapSize().width - MAP_GAP) / zoom(),
    top: props.viewport.top + Math.max(MAP_GAP, props.viewport.height * zoom() - miniMapSize().height - MAP_GAP) / zoom(),
  }));

  createEffect(() => props.onRendererMode(mode()));

  onMount(() => {
    const edgeContext = safe2dContext(edgeCanvas);
    const minimapContext = safe2dContext(minimapCanvas);
    if (!edgeContext || !minimapContext) {
      setMode("dom");
      return;
    }

    setMode("canvas2d");
    void createWebGpuLineRenderers([gpuEdgeCanvas, gpuMinimapCanvas], undefined, () => {
      if (disposed) return;
      gpuDeviceLost = true;
      gpuRenderers?.destroy();
      gpuRenderers = null;
      setMode("canvas2d");
    }).then((renderers) => {
      if (!renderers) return;
      if (disposed || gpuDeviceLost) {
        renderers.destroy();
        return;
      }
      gpuRenderers = renderers;
      setMode("webgpu");
    });

    onCleanup(() => {
      disposed = true;
      gpuRenderers?.destroy();
      gpuRenderers = null;
    });
  });

  createEffect(() => {
    const currentMode = mode();
    if (currentMode === "dom") return;
    const edges = props.edges;
    const viewport = props.viewport;
    const layout = miniMapLayout();
    if (viewport.width <= 0 || viewport.height <= 0) return;

    // Edge canvases sit in the scaled world, so their backing follows the zoom too; the
    // minimap is counter-scaled and keeps the device ratio.
    const mapRatio = pixelRatio();
    const ratio = clamp(mapRatio * zoom(), 0.1, 4);
    prepareCanvas(edgeCanvas, viewport.width, viewport.height, ratio);
    prepareCanvas(gpuEdgeCanvas, viewport.width, viewport.height, ratio);
    if (layout) {
      prepareCanvas(minimapCanvas, layout.width, layout.height, mapRatio);
      prepareCanvas(gpuMinimapCanvas, layout.width, layout.height, mapRatio);
    }
    const edgeContext = safe2dContext(edgeCanvas);
    const minimapContext = layout ? safe2dContext(minimapCanvas) : null;
    if (!edgeContext || (layout && !minimapContext)) {
      setMode("dom");
      return;
    }

    const style = readEdgeStyle(edgeCanvas, edgeColorSwatch, labelColorSwatch, surfaceColorSwatch, zoom());
    const minimapStyle = readMiniMapStyle(edgeColorSwatch, viewportColorSwatch);
    try {
      if (currentMode === "webgpu") {
        if (!gpuRenderers) {
          setMode("canvas2d");
          return;
        }
        edgeContext.setTransform(ratio, 0, 0, ratio, 0, 0);
        drawCanvasEdgeLabels(edgeContext, edges, viewport, style);
        const edgeLines = canvasEdgeSegments(edges, viewport.left, viewport.top, style.edgeColor, style.arrowLength, style.arrowWidth)
          .map((line) => scaleLine(line, ratio));
        const [edgeRenderer, minimapRenderer] = gpuRenderers.renderers;
        if (!edgeRenderer) throw new Error("WebGPU edge renderer is unavailable.");
        edgeRenderer.draw(edgeLines);
        if (layout) {
          if (!minimapRenderer || !minimapContext) throw new Error("WebGPU minimap renderer is unavailable.");
          const minimapLines = canvasMiniMapLines(layout, minimapStyle.nodeColor, minimapStyle.viewportColor)
            .map((line) => scaleLine(line, mapRatio));
          minimapRenderer.draw(minimapLines);
          minimapContext.clearRect(0, 0, layout.width, layout.height);
        }
      } else {
        edgeContext.setTransform(ratio, 0, 0, ratio, 0, 0);
        drawCanvasEdges(edgeContext, edges, viewport, style);
        if (layout && minimapContext) {
          minimapContext.setTransform(mapRatio, 0, 0, mapRatio, 0, 0);
          drawCanvasMiniMap(minimapContext, layout, minimapStyle);
        }
      }
    } catch {
      gpuRenderers?.destroy();
      gpuRenderers = null;
      setMode(currentMode === "webgpu" ? "canvas2d" : "dom");
    }
  });

  const moveToMinimapPoint = (x: number, y: number) => {
    const layout = miniMapLayout();
    if (!layout) return;
    const world = canvasMinimapToWorld(layout, props.bounds, x, y);
    const left = world.x - props.bounds.left - props.viewport.width / 2;
    const top = world.y - props.bounds.top - props.viewport.height / 2;
    props.onNavigate(
      clamp(left, 0, Math.max(0, props.bounds.width - props.viewport.width)),
      clamp(top, 0, Math.max(0, props.bounds.height - props.viewport.height)),
    );
  };

  return (
    <>
      <canvas
        class="spatial-canvas-renderer-layer spatial-canvas-webgpu-edge-layer"
        ref={gpuEdgeCanvas}
        aria-hidden="true"
        style={{ left: `${props.viewport.left}px`, top: `${props.viewport.top}px`, width: `${props.viewport.width}px`, height: `${props.viewport.height}px` }}
      />
      <canvas
        class="spatial-canvas-renderer-layer spatial-canvas-edge-layer"
        ref={edgeCanvas}
        aria-hidden="true"
        style={{ left: `${props.viewport.left}px`, top: `${props.viewport.top}px`, width: `${props.viewport.width}px`, height: `${props.viewport.height}px` }}
      />
      <button
        type="button"
        class="spatial-canvas-minimap"
        data-renderer={mode()}
        hidden={!miniMapLayout()}
        aria-label="Canvas minimap. Click to center the view; use arrow keys to pan."
        style={{
          left: `${miniMapPosition().left}px`,
          top: `${miniMapPosition().top}px`,
          width: `${miniMapSize().width}px`,
          height: `${miniMapSize().height}px`,
          transform: zoom() === 1 ? undefined : `scale(${1 / zoom()})`,
          "transform-origin": zoom() === 1 ? undefined : "0 0",
        }}
        onClick={(event) => {
          const rect = event.currentTarget.getBoundingClientRect();
          const layout = miniMapLayout();
          if (!layout || rect.width <= 0 || rect.height <= 0) return;
          const x = (event.clientX - rect.left) * (layout.width / rect.width);
          const y = (event.clientY - rect.top) * (layout.height / rect.height);
          moveToMinimapPoint(x, y);
        }}
        onKeyDown={(event) => {
          let left = props.viewport.left;
          let top = props.viewport.top;
          if (event.key === "ArrowLeft") left -= Math.max(1, Math.floor(props.viewport.width * 0.8));
          else if (event.key === "ArrowRight") left += Math.max(1, Math.floor(props.viewport.width * 0.8));
          else if (event.key === "ArrowUp") top -= Math.max(1, Math.floor(props.viewport.height * 0.8));
          else if (event.key === "ArrowDown") top += Math.max(1, Math.floor(props.viewport.height * 0.8));
          else return;
          event.preventDefault();
          props.onNavigate(
            clamp(left, 0, Math.max(0, props.bounds.width - props.viewport.width)),
            clamp(top, 0, Math.max(0, props.bounds.height - props.viewport.height)),
          );
        }}
      >
        <canvas class="spatial-canvas-minimap-canvas" ref={minimapCanvas} aria-hidden="true" />
        <canvas class="spatial-canvas-minimap-webgpu" ref={gpuMinimapCanvas} aria-hidden="true" />
        <Show when={miniMapLayout()}>
          {(layout) => (
            <Show when={mode() === "dom"}>
              <svg
                class="spatial-canvas-minimap-dom"
                viewBox={`0 0 ${layout().width} ${layout().height}`}
                aria-hidden="true"
              >
                <For each={layout().nodes}>
                  {(node) => (
                    <rect
                      data-canvas-minimap-node={node.id}
                      class="spatial-canvas-minimap-node"
                      x={node.x}
                      y={node.y}
                      width={node.width}
                      height={node.height}
                    />
                  )}
                </For>
                <rect
                  class="spatial-canvas-minimap-viewport"
                  x={layout().viewport.x}
                  y={layout().viewport.y}
                  width={layout().viewport.width}
                  height={layout().viewport.height}
                />
              </svg>
            </Show>
          )}
        </Show>
      </button>
      <span class="spatial-canvas-renderer-swatch spatial-canvas-edge-color" ref={edgeColorSwatch} aria-hidden="true" />
      <span class="spatial-canvas-renderer-swatch spatial-canvas-label-color" ref={labelColorSwatch} aria-hidden="true" />
      <span class="spatial-canvas-renderer-swatch spatial-canvas-surface-color" ref={surfaceColorSwatch} aria-hidden="true" />
      <span class="spatial-canvas-renderer-swatch spatial-canvas-viewport-color" ref={viewportColorSwatch} aria-hidden="true" />
    </>
  );

}

function safe2dContext(canvas: HTMLCanvasElement): CanvasRenderingContext2D | null {
  try {
    return canvas.getContext("2d");
  } catch {
    return null;
  }
}

function prepareCanvas(canvas: HTMLCanvasElement, width: number, height: number, ratio: number) {
  const backingWidth = Math.max(1, Math.ceil(width * ratio));
  const backingHeight = Math.max(1, Math.ceil(height * ratio));
  if (canvas.width !== backingWidth) canvas.width = backingWidth;
  if (canvas.height !== backingHeight) canvas.height = backingHeight;
  return { width, height, backingWidth, backingHeight };
}

function readEdgeStyle(
  canvas: HTMLCanvasElement,
  edgeSwatch: HTMLElement,
  labelSwatch: HTMLElement,
  surfaceSwatch: HTMLElement,
  zoom: number,
): CanvasDrawStyle {
  return {
    edgeColor: readColor(edgeSwatch),
    labelColor: readColor(labelSwatch),
    surfaceColor: readColor(surfaceSwatch),
    labelFont: typeof getComputedStyle === "function" ? getComputedStyle(canvas).font : "",
    // One screen pixel at every zoom, as the SVG edges draw with a non-scaling stroke.
    lineWidth: 1 / zoom,
    arrowLength: 6,
    arrowWidth: 3,
  };
}

function readMiniMapStyle(
  nodeSwatch: HTMLElement,
  viewportSwatch: HTMLElement,
): CanvasMiniMapDrawStyle {
  return {
    nodeColor: readColor(nodeSwatch),
    viewportColor: readColor(viewportSwatch),
    lineWidth: 1,
  };
}

function readColor(element: HTMLElement): string {
  return typeof getComputedStyle === "function" ? getComputedStyle(element).color : "";
}

function scaleLine(line: CanvasGraphicLine, ratio: number): CanvasGraphicLine {
  return {
    ...line,
    x1: line.x1 * ratio,
    y1: line.y1 * ratio,
    x2: line.x2 * ratio,
    y2: line.y2 * ratio,
  };
}

function pixelRatio(): number {
  if (typeof window === "undefined" || !Number.isFinite(window.devicePixelRatio)) return 1;
  return clamp(window.devicePixelRatio || 1, 1, 2);
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(value, max));
}
