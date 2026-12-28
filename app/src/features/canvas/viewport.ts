import type { CanvasEdge, CanvasNode, GraphCanvas, SavedViewEdge } from "../../host";

export interface CanvasViewport {
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface CanvasWorldBounds {
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface PositionedCanvasEdge {
  edge: SavedViewEdge;
  source: CanvasNode;
  target: CanvasNode;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  labelX: number;
  labelY: number;
  /** What is written at the middle of the line, when it is not just the predicate. */
  label?: string;
  /** An arrow drawn in the canvas itself, not a relation between notes. */
  drawn?: CanvasEdge;
}

export const CANVAS_CARD_OVERSCAN = 300;

export function effectiveCanvasNodes(
  nodes: readonly CanvasNode[],
  positions: GraphCanvas["positions"],
): CanvasNode[] {
  const canonicalCounts = new Map<string, number>();
  for (const node of nodes) {
    if (node.canonical_id) {
      canonicalCounts.set(node.canonical_id, (canonicalCounts.get(node.canonical_id) ?? 0) + 1);
    }
  }
  return nodes.map((node) => {
    const canonicalId = node.canonical_id;
    const position = canonicalId && canonicalCounts.get(canonicalId) === 1
      ? positions?.[canonicalId]
      : undefined;
    return position ? { ...node, ...position } : node;
  });
}

export function canvasWorldBounds(nodes: readonly CanvasNode[]): CanvasWorldBounds {
  if (nodes.length === 0) return { left: 0, top: 0, width: 0, height: 0 };
  let left = Number.POSITIVE_INFINITY;
  let top = Number.POSITIVE_INFINITY;
  let right = Number.NEGATIVE_INFINITY;
  let bottom = Number.NEGATIVE_INFINITY;
  for (const node of nodes) {
    left = Math.min(left, node.x);
    top = Math.min(top, node.y);
    right = Math.max(right, node.x + node.width);
    bottom = Math.max(bottom, node.y + node.height);
  }
  return { left, top, width: right - left, height: bottom - top };
}

/** The smallest rectangle holding both. An open canvas only grows its world: moving the origin
 *  inwards, or shrinking the space, would move cards on screen that nobody moved. */
export function unionCanvasBounds(a: CanvasWorldBounds, b: CanvasWorldBounds): CanvasWorldBounds {
  const left = Math.min(a.left, b.left);
  const top = Math.min(a.top, b.top);
  return {
    left,
    top,
    width: Math.max(a.left + a.width, b.left + b.width) - left,
    height: Math.max(a.top + a.height, b.top + b.height) - top,
  };
}

export function visibleCanvasNodes(
  nodes: readonly CanvasNode[],
  viewport: CanvasViewport,
  bounds: CanvasWorldBounds,
  overscan = 0,
): CanvasNode[] {
  if (viewport.width <= 0 || viewport.height <= 0) return [];
  const left = viewport.left - overscan;
  const top = viewport.top - overscan;
  const right = viewport.left + viewport.width + overscan;
  const bottom = viewport.top + viewport.height + overscan;
  return nodes.filter((node) => {
    const x = node.x - bounds.left;
    const y = node.y - bounds.top;
    return x + node.width > left && x < right && y + node.height > top && y < bottom;
  });
}

export function visibleCanvasEdges(
  edges: readonly SavedViewEdge[],
  nodes: readonly CanvasNode[],
  viewport: CanvasViewport,
  bounds: CanvasWorldBounds,
  overscan = 0,
): PositionedCanvasEdge[] {
  if (viewport.width <= 0 || viewport.height <= 0) return [];

  const nodesByPath = new Map<string, CanvasNode[]>();
  for (const node of nodes) {
    if (node.type !== "file" || !node.canonical_id || !node.file) continue;
    const path = normalizeCanvasPath(node.file);
    const matches = nodesByPath.get(path);
    if (matches) matches.push(node);
    else nodesByPath.set(path, [node]);
  }
  const uniqueNodesByPath = new Map<string, CanvasNode>();
  for (const [path, matches] of nodesByPath) {
    const noteCards = matches.filter((node) => !node.subpath);
    const node = noteCards.length === 1
      ? noteCards[0]
      : noteCards.length === 0 && matches.length === 1
        ? matches[0]
        : undefined;
    if (node) uniqueNodesByPath.set(path, node);
  }

  const place = edgePlacer(viewport, bounds, overscan);
  return edges.flatMap((edge) => {
    const source = uniqueNodesByPath.get(normalizeCanvasPath(edge.source));
    const target = uniqueNodesByPath.get(normalizeCanvasPath(edge.target));
    return source && target ? place(edge, source, target) : [];
  });
}

/** The arrows drawn in the canvas itself, as Obsidian saves them: card to card, by card ID. */
export function visibleDrawnEdges(
  edges: readonly CanvasEdge[],
  nodes: readonly CanvasNode[],
  viewport: CanvasViewport,
  bounds: CanvasWorldBounds,
  overscan = 0,
): PositionedCanvasEdge[] {
  if (viewport.width <= 0 || viewport.height <= 0) return [];
  const byId = new Map(nodes.map((node) => [node.id, node]));
  const place = edgePlacer(viewport, bounds, overscan);
  return edges.flatMap((drawn) => {
    const source = byId.get(drawn.fromNode);
    const target = byId.get(drawn.toNode);
    if (!source || !target) return [];
    const edge: SavedViewEdge = { source: source.id, target: target.id, predicate: drawn.label ?? "", origins: [] };
    return place(edge, source, target).map((positioned) => ({ ...positioned, drawn }));
  });
}

/** Lines between the same two cards lie on top of each other, so the last one drawn carries
 *  every name and the others none. */
export function joinParallelLabels(edges: readonly PositionedCanvasEdge[]): PositionedCanvasEdge[] {
  const pair = (edge: PositionedCanvasEdge) => JSON.stringify([edge.source.id, edge.target.id].sort());
  const names = new Map<string, Set<string>>();
  for (const edge of edges) {
    const set = names.get(pair(edge)) ?? new Set<string>();
    if (edge.edge.predicate) set.add(edge.edge.predicate);
    names.set(pair(edge), set);
  }
  const last = new Map(edges.map((edge) => [pair(edge), edge]));
  return edges.map((edge) => ({ ...edge, label: last.get(pair(edge)) === edge ? [...names.get(pair(edge))!].join(", ") : "" }));
}

/** Draws each edge from border to border between two cards' centres, dropping those off screen. */
function edgePlacer(viewport: CanvasViewport, bounds: CanvasWorldBounds, overscan: number) {
  const left = viewport.left - overscan;
  const top = viewport.top - overscan;
  const right = viewport.left + viewport.width + overscan;
  const bottom = viewport.top + viewport.height + overscan;
  return (edge: SavedViewEdge, source: CanvasNode, target: CanvasNode): PositionedCanvasEdge[] => {
    const sourceX = source.x - bounds.left + source.width / 2;
    const sourceY = source.y - bounds.top + source.height / 2;
    const targetX = target.x - bounds.left + target.width / 2;
    const targetY = target.y - bounds.top + target.height / 2;
    const dx = targetX - sourceX;
    const dy = targetY - sourceY;
    if (dx === 0 && dy === 0) return [];

    const sourceScale = Math.min(
      Math.abs(dx) === 0 ? Number.POSITIVE_INFINITY : source.width / 2 / Math.abs(dx),
      Math.abs(dy) === 0 ? Number.POSITIVE_INFINITY : source.height / 2 / Math.abs(dy),
    );
    const targetScale = Math.min(
      Math.abs(dx) === 0 ? Number.POSITIVE_INFINITY : target.width / 2 / Math.abs(dx),
      Math.abs(dy) === 0 ? Number.POSITIVE_INFINITY : target.height / 2 / Math.abs(dy),
    );
    const x1 = sourceX + dx * sourceScale;
    const y1 = sourceY + dy * sourceScale;
    const x2 = targetX - dx * targetScale;
    const y2 = targetY - dy * targetScale;
    if (
      Math.max(x1, x2) < left
      || Math.min(x1, x2) > right
      || Math.max(y1, y2) < top
      || Math.min(y1, y2) > bottom
    ) return [];

    return [{ edge, source, target, x1, y1, x2, y2, labelX: (x1 + x2) / 2, labelY: (y1 + y2) / 2 }];
  };
}

/** Which ends of an edge have an arrowhead. JSON Canvas: none at the start and one at the end unless said. */
export function edgeArrows(edge: PositionedCanvasEdge): { start: boolean; end: boolean } {
  return { start: edge.drawn?.fromEnd === "arrow", end: edge.drawn?.toEnd !== "none" };
}

export function normalizeCanvasPath(path: string): string {
  return path.replace(/\\/g, "/").replace(/^(?:\.\/)+/, "");
}

export const CANVAS_ZOOM_MIN = 0.25;
export const CANVAS_ZOOM_MAX = 2;
export const CANVAS_ZOOM_STEPS = [0.25, 0.33, 0.5, 0.67, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2] as const;
/** Arrow keys move a card this far in canvas units; Shift moves four times as far. */
export const CANVAS_MOVE_STEP = 16;

export function clampCanvasZoom(zoom: number): number {
  if (!Number.isFinite(zoom)) return 1;
  return Math.round(Math.min(CANVAS_ZOOM_MAX, Math.max(CANVAS_ZOOM_MIN, zoom)) * 1000) / 1000;
}

/** The next zoom step in a direction, from any current zoom (a pinch leaves it between steps). */
export function nextCanvasZoom(current: number, direction: 1 | -1): number {
  const steps = direction > 0 ? CANVAS_ZOOM_STEPS : [...CANVAS_ZOOM_STEPS].reverse();
  const next = steps.find((step) => direction > 0 ? step > current + 1e-6 : step < current - 1e-6);
  return next ?? (direction > 0 ? CANVAS_ZOOM_MAX : CANVAS_ZOOM_MIN);
}

/** The scroll offset that keeps the world point under `anchor` (pixels from the viewport's
 *  edge) in place when the zoom changes. */
export function zoomedScroll(scroll: number, anchor: number, previous: number, next: number): number {
  return Math.max(0, (scroll + anchor) / previous * next - anchor);
}

/** The largest zoom step at which every card fits the viewport, at most 100%. */
export function fitCanvasZoom(bounds: CanvasWorldBounds, width: number, height: number): number {
  if (bounds.width <= 0 || bounds.height <= 0 || width <= 0 || height <= 0) return 1;
  const fit = Math.min(1, width / bounds.width, height / bounds.height);
  return [...CANVAS_ZOOM_STEPS].reverse().find((step) => step <= fit + 1e-6) ?? CANVAS_ZOOM_MIN;
}

/** The renderer's copy of the core rule in `graph::move_canvas_cards`: a card whose canonical
 *  ID is on no other card moves in `positions`; any other card moves itself. */
export function moveCanvasNode<T extends GraphCanvas>(canvas: T, nodeId: string, x: number, y: number): T {
  const nodes = canvas.nodes ?? [];
  const node = nodes.find((candidate) => candidate.id === nodeId);
  if (!node) return canvas;
  const canonicalId = node.canonical_id;
  const unique = canonicalId && nodes.filter((candidate) => candidate.canonical_id === canonicalId).length === 1;
  if (canonicalId && unique) {
    const previous = canvas.positions?.[canonicalId];
    return {
      ...canvas,
      positions: {
        ...canvas.positions,
        [canonicalId]: { x, y, width: previous?.width ?? node.width, height: previous?.height ?? node.height },
      },
    };
  }
  return { ...canvas, nodes: nodes.map((candidate) => candidate.id === nodeId ? { ...candidate, x, y } : candidate) };
}
