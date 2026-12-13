import type { SerializedDockview } from "dockview";
import type { LayoutDiagnostic, LayoutDocument, LayoutNode } from "../../host";
import { normalizeWeights, resolveSplitWeights } from "./splitWeights";
import type { LayoutSplitWeights } from "./layoutProjection";

type RuntimeNode = { type: string; size?: number; data?: unknown };
type RuntimeBranch = RuntimeNode & { type: "branch"; data: RuntimeNode[] };

export type LayoutWeightCapture =
  | { ok: true; changed: boolean; weights: LayoutSplitWeights }
  | { ok: false; diagnostic: LayoutDiagnostic };

function diagnostic(path: string, code: string, message: string): LayoutDiagnostic {
  return { path, code, message };
}

function record(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined;
}

function branch(value: unknown): RuntimeBranch | undefined {
  const candidate = record(value);
  if (candidate?.type !== "branch" || !Array.isArray(candidate.data)) return undefined;
  return candidate as RuntimeBranch;
}

function sameTopology(expectedValue: unknown, actualValue: unknown): boolean {
  const expected = record(expectedValue);
  const actual = record(actualValue);
  if (!expected || !actual || expected.type !== actual.type) return false;
  if (expected.type === "branch") {
    const expectedChildren = expected.data;
    const actualChildren = actual.data;
    if (!Array.isArray(expectedChildren) || !Array.isArray(actualChildren) || expectedChildren.length !== actualChildren.length) return false;
    return expectedChildren.every((child, index) => sameTopology(child, actualChildren[index]));
  }
  if (expected.type !== "leaf") return false;
  const expectedData = record(expected.data);
  const actualData = record(actual.data);
  if (!expectedData || !actualData || expectedData.id !== actualData.id) return false;
  const expectedViews = expectedData.views;
  const actualViews = actualData.views;
  if (!Array.isArray(expectedViews) || !Array.isArray(actualViews)) return false;
  return expectedViews.length === actualViews.length &&
    expectedViews.every((view, index) => view === actualViews[index]);
}

function flattenedCount(node: LayoutNode, direction: "row" | "column"): number {
  if (node.node_type === "tabs") return node.panels.length === 0 ? 0 : 1;
  if (node.node_type === "placeholder") return 1;
  if (node.direction !== direction) return node.children.some((child) => flattenedCount(child.node, node.direction) > 0) ? 1 : 0;
  return node.children.reduce((count, child) => count + flattenedCount(child.node, direction), 0);
}

function declaredWeights(weights: Array<number | null>): number[] | undefined {
  if (weights.length === 0) return undefined;
  return resolveSplitWeights(weights);
}

type CaptureContext = { changed: boolean; weights: LayoutSplitWeights };

function captureSplit(
  node: Extract<LayoutNode, { node_type: "split" }>,
  runtime: unknown,
  startIndex: number,
  path: string,
  current: Readonly<LayoutSplitWeights>,
  context: CaptureContext,
): LayoutDiagnostic | undefined {
  const runtimeBranch = branch(runtime);
  if (!runtimeBranch) {
    return diagnostic(path, "layout_snapshot_mismatch", "The resized split no longer matches the declared layout tree.");
  }

  const visibleChildren: Array<{ node: LayoutNode; span: number; weight: number | null; weightKey: string; index: number }> = [];
  let totalSpan = 0;
  for (const [index, child] of node.children.entries()) {
    const span = flattenedCount(child.node, node.direction);
    if (span === 0) continue;
    if (span < 0) return diagnostic(path, "layout_split_empty", "An empty split cannot save resized weights.");
    visibleChildren.push({
      node: child.node,
      span,
      weight: child.weight,
      weightKey: child.node.id ?? `${path}/children/${index}`,
      index,
    });
    totalSpan += span;
  }
  if (visibleChildren.length === 0) {
    return diagnostic(path, "layout_split_empty", "An empty split cannot save resized weights.");
  }
  if (startIndex < 0 || startIndex + totalSpan > runtimeBranch.data.length) {
    return diagnostic(path, "layout_snapshot_mismatch", "The resized split no longer matches the declared layout tree.");
  }

  const segments: RuntimeNode[][] = [];
  let offset = startIndex;
  const sizes: number[] = [];
  for (const child of visibleChildren) {
    const segment = runtimeBranch.data.slice(offset, offset + child.span);
    if (segment.length !== child.span || segment.some((item) => !Number.isFinite(item.size) || (item.size ?? 0) <= 0)) {
      return diagnostic(path, "layout_snapshot_size_invalid", "A split with a zero or invalid size cannot update workspace weights.");
    }
    segments.push(segment);
    sizes.push(segment.reduce((sum, item) => sum + (item.size as number), 0));
    offset += child.span;
  }

  const overrides = current[node.id] ?? {};
  const currentWeights = declaredWeights(visibleChildren.map(({ weight, weightKey }) => overrides[weightKey] ?? weight));
  if (!currentWeights) {
    return diagnostic(path, "layout_split_empty", "A split without children cannot save resized weights.");
  }
  if (visibleChildren.length > 1) {
    const liveWeights = normalizeWeights(sizes);
    const totalSize = sizes.reduce((sum, size) => sum + size, 0);
    const onePixel = 1 / totalSize;
    const wasResized = liveWeights.some((weight, index) => Math.abs(weight - currentWeights[index]) > onePixel + Number.EPSILON);
    if (wasResized) {
      const next = { ...overrides };
      visibleChildren.forEach(({ weightKey }, index) => { next[weightKey] = liveWeights[index]; });
      context.weights[node.id] = next;
      context.changed = true;
    }
  }

  offset = startIndex;
  for (const [visibleIndex, child] of visibleChildren.entries()) {
    if (child.node.node_type !== "split") {
      offset += child.span;
      continue;
    }
    const nestedPath = `${path}/children/${child.index}`;
    const nestedRuntime = child.node.direction === node.direction ? runtimeBranch : segments[visibleIndex][0];
    const nestedStart = child.node.direction === node.direction ? offset : 0;
    const nestedError = captureSplit(child.node, nestedRuntime, nestedStart, nestedPath, current, context);
    if (nestedError) return nestedError;
    offset += child.span;
  }
  return undefined;
}

/** Captures user-resized Dockview proportions into device-local workspace state. */
export function captureLayoutWeights(
  document: LayoutDocument,
  expected: SerializedDockview,
  snapshot: SerializedDockview,
  areaId = "root",
  current: Readonly<LayoutSplitWeights> = {},
): LayoutWeightCapture {
  if (expected.grid.orientation !== snapshot.grid.orientation || !sameTopology(expected.grid.root, snapshot.grid.root)) {
    return {
      ok: false,
      diagnostic: diagnostic("/root", "layout_snapshot_mismatch", "The workspace structure changed while split sizes were being captured."),
    };
  }
  const node = areaId === "root" ? document.spec.root : document.spec.docks.find((dock) => dock.id === areaId)?.root;
  const path = areaId === "root" ? "/root" : `/docks/${areaId}`;
  const weights = Object.fromEntries(
    Object.entries(current).map(([splitId, children]) => [splitId, { ...children }]),
  );
  if (!node) return { ok: false, diagnostic: diagnostic(path, "layout_raw_mismatch", "The retained layout area is missing.") };
  if (node.node_type !== "split") return { ok: true, changed: false, weights };

  const context: CaptureContext = { changed: false, weights };
  const error = captureSplit(node, snapshot.grid.root, 0, path, current, context);
  if (error) return { ok: false, diagnostic: error };
  return { ok: true, changed: context.changed, weights: context.weights };
}
