import type { CanvasNode, GraphCanvas, SavedViewEdge } from "../../host";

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

  const left = viewport.left - overscan;
  const top = viewport.top - overscan;
  const right = viewport.left + viewport.width + overscan;
  const bottom = viewport.top + viewport.height + overscan;
  const positioned: PositionedCanvasEdge[] = [];
  for (const edge of edges) {
    const source = uniqueNodesByPath.get(normalizeCanvasPath(edge.source));
    const target = uniqueNodesByPath.get(normalizeCanvasPath(edge.target));
    if (!source || !target) continue;

    const sourceX = source.x - bounds.left + source.width / 2;
    const sourceY = source.y - bounds.top + source.height / 2;
    const targetX = target.x - bounds.left + target.width / 2;
    const targetY = target.y - bounds.top + target.height / 2;
    const dx = targetX - sourceX;
    const dy = targetY - sourceY;
    if (dx === 0 && dy === 0) continue;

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
    ) continue;

    positioned.push({
      edge,
      source,
      target,
      x1,
      y1,
      x2,
      y2,
      labelX: (x1 + x2) / 2,
      labelY: (y1 + y2) / 2,
    });
  }
  return positioned;
}

export function normalizeCanvasPath(path: string): string {
  return path.replace(/\\/g, "/").replace(/^(?:\.\/)+/, "");
}
