import type { SerializedDockview } from "dockview";
import type { LayoutDiagnostic, LayoutDocument, LayoutNode } from "../../host";
import { normalizeWeights, resolveSplitWeights } from "./splitWeights";

type RuntimeNode = { type: string; size?: number; data?: unknown };
type RuntimeBranch = RuntimeNode & { type: "branch"; data: RuntimeNode[] };

export type LayoutWeightCapture =
  | { ok: true; changed: boolean; raw: unknown }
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

type CaptureContext = { changed: boolean };

function captureSplit(
  node: Extract<LayoutNode, { node_type: "split" }>,
  rawNode: Record<string, unknown>,
  runtime: unknown,
  startIndex: number,
  path: string,
  context: CaptureContext,
): LayoutDiagnostic | undefined {
  const runtimeBranch = branch(runtime);
  if (!runtimeBranch) {
    return diagnostic(path, "layout_snapshot_mismatch", "The resized split no longer matches the declared layout tree.");
  }
  const rawChildren = rawNode.children;
  if (!Array.isArray(rawChildren) || rawChildren.length !== node.children.length) {
    return diagnostic(path, "layout_raw_mismatch", "The retained layout data no longer matches the parsed split.");
  }

  const visibleChildren: Array<{ index: number; node: LayoutNode; span: number }> = [];
  let totalSpan = 0;
  for (const [index, child] of node.children.entries()) {
    const span = flattenedCount(child.node, node.direction);
    if (span === 0) continue;
    if (span < 0) return diagnostic(path, "layout_split_empty", "An empty split cannot save resized weights.");
    visibleChildren.push({ index, node: child.node, span });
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
    const span = child.span;
    const segment = runtimeBranch.data.slice(offset, offset + span);
    if (segment.length !== span || segment.some((child) => !Number.isFinite(child.size) || (child.size ?? 0) <= 0)) {
      return diagnostic(path, "layout_snapshot_size_invalid", "A split with a zero or invalid size cannot update declared weights.");
    }
    segments.push(segment);
    sizes.push(segment.reduce((sum, child) => sum + (child.size as number), 0));
    offset += span;
  }

  const currentWeights = declaredWeights(visibleChildren.map(({ index }) => node.children[index].weight));
  if (!currentWeights) {
    return diagnostic(path, "layout_split_empty", "A split without children cannot save resized weights.");
  }
  if (node.children.length > 1) {
    const liveWeights = normalizeWeights(sizes);
    const totalSize = sizes.reduce((sum, size) => sum + size, 0);
    const onePixel = 1 / totalSize;
    const wasResized = liveWeights.some((weight, index) => Math.abs(weight - currentWeights[index]) > onePixel + Number.EPSILON);
    if (wasResized) {
      for (const [visibleIndex, child] of visibleChildren.entries()) {
        const rawChild = record(rawChildren[child.index]);
        if (!rawChild) return diagnostic(`${path}/children/${child.index}`, "layout_raw_mismatch", "The retained layout child is invalid.");
        rawChild.weight = liveWeights[visibleIndex];
      }
      context.changed = true;
    }
  }

  offset = startIndex;
  for (const [visibleIndex, child] of visibleChildren.entries()) {
    if (child.node.node_type !== "split") {
      offset += child.span;
      continue;
    }
    const rawChild = record(rawChildren[child.index]);
    if (!rawChild) {
      return diagnostic(`${path}/children/${child.index}/node`, "layout_raw_mismatch", "The retained nested layout node is invalid.");
    }
    const nestedPath = `${path}/children/${child.index}/node`;
    const nestedRuntime = child.node.direction === node.direction ? runtimeBranch : segments[visibleIndex][0];
    const nestedStart = child.node.direction === node.direction ? offset : 0;
    const nestedError = captureSplit(child.node, rawChild, nestedRuntime, nestedStart, nestedPath, context);
    if (nestedError) return nestedError;
    offset += child.span;
  }
}

/** Captures user-resized Dockview proportions into the retained D81 JSON tree. */
export function captureLayoutWeights(
  document: LayoutDocument,
  expected: SerializedDockview,
  snapshot: SerializedDockview,
  areaId = "root",
): LayoutWeightCapture {
  if (document.read_only) {
    return { ok: false, diagnostic: diagnostic("/", "layout_read_only", "A newer layout format cannot be rewritten.") };
  }
  if (expected.grid.orientation !== snapshot.grid.orientation || !sameTopology(expected.grid.root, snapshot.grid.root)) {
    return {
      ok: false,
      diagnostic: diagnostic("/root", "layout_snapshot_mismatch", "The workspace structure changed while split sizes were being captured."),
    };
  }
  const node = areaId === "root" ? document.spec.root : document.spec.docks.find((dock) => dock.id === areaId)?.root;
  const path = areaId === "root" ? "/root" : `/docks/${areaId}/root`;
  if (!node) return { ok: false, diagnostic: diagnostic(path, "layout_raw_mismatch", "The retained layout area is missing.") };
  if (node.node_type !== "split") {
    return { ok: true, changed: false, raw: document.raw };
  }

  const rawRoot = findRawAreaRoot(document.raw, areaId);
  if (!rawRoot) {
    return { ok: false, diagnostic: diagnostic(path, "layout_raw_mismatch", "The retained layout area is invalid.") };
  }
  let copied: unknown;
  try {
    copied = JSON.parse(JSON.stringify(document.raw)) as unknown;
  } catch {
    return { ok: false, diagnostic: diagnostic("/", "layout_raw_mismatch", "The retained layout data cannot be copied safely.") };
  }
  const copiedRoot = findRawAreaRoot(copied, areaId);
  if (!copiedRoot) {
    return { ok: false, diagnostic: diagnostic(path, "layout_raw_mismatch", "The retained layout area is invalid.") };
  }

  const context = { changed: false };
  const error = captureSplit(node, copiedRoot, snapshot.grid.root, 0, path, context);
  if (error) return { ok: false, diagnostic: error };
  return { ok: true, changed: context.changed, raw: context.changed ? copied : document.raw };
}

function findRawAreaRoot(rawValue: unknown, areaId: string): Record<string, unknown> | undefined {
  const raw = record(rawValue);
  if (!raw) return undefined;
  if (areaId === "root") return record(raw.root);
  if (!Array.isArray(raw.docks)) return undefined;
  const dock = record(raw.docks.find((entry) => record(entry)?.id === areaId));
  return dock ? record(dock.root) : undefined;
}
