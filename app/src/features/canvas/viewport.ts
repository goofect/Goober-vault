import type { CanvasNode, GraphCanvas } from "../../host";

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
