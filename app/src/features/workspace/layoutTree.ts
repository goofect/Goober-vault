export interface LayoutOutlineNode {
  key: string;
  label: string;
  kind: "root" | "dock" | "split" | "tabs" | "panel" | "unknown";
  targetPath: Array<string | number>;
  parentKey?: string;
  children: LayoutOutlineNode[];
}

function object(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

function text(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value.trim() : null;
}

function panelNode(value: unknown, key: string, targetPath: Array<string | number>, parentKey: string): LayoutOutlineNode {
  const panel = object(value);
  const name = text(panel?.name) ?? text(panel?.id) ?? "Panel";
  const kind = text(panel?.kind);
  return { key, label: kind ? `${name} (${kind})` : name, kind: "panel", targetPath, parentKey, children: [] };
}

function layoutNode(value: unknown, key: string, targetPath: Array<string | number>, parentKey: string): LayoutOutlineNode {
  const node = object(value);
  const type = text(node?.type);
  if (type === "row" || type === "column") {
    const children = Array.isArray(node?.children)
      ? node.children.map((child, index) => layoutNode(
        child,
        `${key}/children/${index}`,
        [...targetPath, "children", index],
        key,
      ))
      : [];
    return {
      key,
      label: `Split (${type})`,
      kind: "split",
      targetPath,
      parentKey,
      children,
    };
  }
  if (Array.isArray(node?.tabs)) {
    const panels = node.tabs
      .map((panel, index) => panelNode(panel, `${key}/tabs/${index}`, [...targetPath, "tabs", index], key));
    return { key, label: "Tab group", kind: "tabs", targetPath, parentKey, children: panels };
  }
  return { key, label: type ? `Unknown node (${type})` : "Unknown node", kind: "unknown", targetPath, parentKey, children: [] };
}

/** Builds a safe, navigable outline from the JSON draft, including unknown nodes. */
export function layoutOutline(raw: unknown): LayoutOutlineNode[] {
  const document = object(raw);
  if (!document) return [];

  const root = layoutNode(document.root, "root/node", ["root"], "root");
  const result: LayoutOutlineNode[] = [{ key: "root", label: "Root", kind: "root", targetPath: ["root"], children: [root] }];
  if (document.docks && typeof document.docks === "object" && !Array.isArray(document.docks)) {
    Object.entries(document.docks).forEach(([side, value]) => {
      const dock = object(value);
      result.push({
        key: `docks/${side}`,
        label: `Dock: ${side}`,
        kind: "dock",
        targetPath: ["docks", side],
        children: dock === null
          ? []
          : [layoutNode(dock, `docks/${side}/tabs`, ["docks", side], `docks/${side}`)],
      });
    });
  }
  return result;
}

function findNode(nodes: readonly LayoutOutlineNode[], key: string): LayoutOutlineNode | null {
  for (const node of nodes) {
    if (node.key === key) return node;
    const child = findNode(node.children, key);
    if (child) return child;
  }
  return null;
}

/** Removes one selected panel from a JSON draft without changing sibling entries. */
export function removeLayoutPanel(raw: unknown, key: string): { raw: unknown; parentKey: string } | null {
  const node = findNode(layoutOutline(raw), key);
  if (!node || node.kind !== "panel" || !node.parentKey || node.targetPath.length === 0) return null;

  const copy = JSON.parse(JSON.stringify(raw)) as unknown;
  let parent: unknown = copy;
  for (const segment of node.targetPath.slice(0, -1)) {
    if (Array.isArray(parent) && typeof segment === "number") parent = parent[segment];
    else if (typeof segment === "string") {
      const parentObject = object(parent);
      if (!parentObject) return null;
      parent = parentObject[segment];
    } else return null;
  }
  const index = node.targetPath.at(-1);
  if (!Array.isArray(parent) || typeof index !== "number" || !Number.isInteger(index) || index < 0 || index >= parent.length) {
    return null;
  }
  parent.splice(index, 1);
  return { raw: copy, parentKey: node.parentKey };
}
