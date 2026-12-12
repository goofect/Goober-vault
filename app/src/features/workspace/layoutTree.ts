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
  if (type === "split") {
    const direction = text(node?.direction);
    const children = Array.isArray(node?.children)
      ? node.children.flatMap((child, index) => {
        const childNode = object(child)?.node;
        return childNode === undefined
          ? []
          : [layoutNode(childNode, `${key}/children/${index}`, [...targetPath, "children", index, "node"], key)];
      })
      : [];
    return {
      key,
      label: direction ? `Split (${direction})` : "Split",
      kind: "split",
      targetPath,
      parentKey,
      children,
    };
  }
  if (type === "tabs") {
    const panels = Array.isArray(node?.panels)
      ? node.panels.map((panel, index) => panelNode(panel, `${key}/panels/${index}`, [...targetPath, "panels", index], key))
      : [];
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
  if (Array.isArray(document.docks)) {
    document.docks.forEach((value, index) => {
      const dock = object(value);
      const id = text(dock?.id);
      result.push({
        key: `docks/${index}`,
        label: id ? `Dock: ${id}` : `Dock ${index + 1}`,
        kind: "dock",
        targetPath: ["docks", index],
        children: dock?.root === undefined
          ? []
          : [layoutNode(dock.root, `docks/${index}/root`, ["docks", index, "root"], `docks/${index}`)],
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
