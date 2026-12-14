export type LayoutPreviewNode =
  | { kind: "split"; direction: "row" | "column"; weights: number[]; children: LayoutPreviewNode[] }
  | { kind: "tabs"; panels: string[] }
  | { kind: "unknown" };

export interface LayoutPreview {
  root: LayoutPreviewNode | null;
  docks: Array<{ side: string; node: LayoutPreviewNode }>;
  error?: string;
}

const MAX_PREVIEW_DEPTH = 32;

function object(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

function panelLabel(value: unknown): string {
  const panel = object(value);
  for (const member of ["name", "id", "kind"]) {
    const candidate = panel?.[member];
    if (typeof candidate === "string" && candidate.trim()) return candidate.trim();
  }
  return "Panel";
}

function weightsFor(value: unknown, count: number): number[] {
  const weights = Array.isArray(value) && value.length === count && value.every((weight) =>
    typeof weight === "number" && Number.isFinite(weight) && weight > 0,
  ) ? value as number[] : null;
  if (!weights) return Array.from({ length: count }, () => count ? 1 / count : 1);
  const maximum = weights.reduce((largest, weight) => Math.max(largest, weight), 0);
  const scaledTotal = weights.reduce((sum, weight) => sum + weight / maximum, 0);
  return weights.map((weight) => (weight / maximum) / scaledTotal);
}

function previewNode(value: unknown, depth: number): LayoutPreviewNode {
  if (depth > MAX_PREVIEW_DEPTH) throw new RangeError("Layout preview exceeds the 32-level nesting limit.");
  const node = object(value);
  if (node?.type === "row" || node?.type === "column") {
    const children = Array.isArray(node.children)
      ? node.children.map((child) => previewNode(child, depth + 1))
      : [];
    return {
      kind: "split",
      direction: node.type,
      weights: weightsFor(node.weights, children.length),
      children,
    };
  }
  if (Array.isArray(node?.tabs)) return { kind: "tabs", panels: node.tabs.map(panelLabel) };
  return { kind: "unknown" };
}

/** Projects only the declared spatial structure and labels; panel data remains opaque. */
export function layoutPreview(raw: unknown): LayoutPreview | null {
  const document = object(raw);
  if (!document) return null;
  try {
    const docks = object(document.docks);
    return {
      root: previewNode(document.root, 1),
      docks: docks
        ? Object.entries(docks).map(([side, node]) => ({ side, node: previewNode(node, 1) }))
        : [],
    };
  } catch (error) {
    return {
      root: null,
      docks: [],
      error: error instanceof Error ? error.message : "Layout preview is unavailable.",
    };
  }
}
