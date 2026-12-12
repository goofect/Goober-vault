export interface LayoutOutlineNode {
  key: string;
  label: string;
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

function panelNode(value: unknown, key: string): LayoutOutlineNode {
  const panel = object(value);
  const name = text(panel?.name) ?? text(panel?.id) ?? "Panel";
  const kind = text(panel?.kind);
  return { key, label: kind ? `${name} (${kind})` : name, children: [] };
}

function layoutNode(value: unknown, key: string): LayoutOutlineNode {
  const node = object(value);
  const type = text(node?.type);
  if (type === "split") {
    const direction = text(node?.direction);
    const children = Array.isArray(node?.children)
      ? node.children.flatMap((child, index) => {
        const childNode = object(child)?.node;
        return childNode === undefined ? [] : [layoutNode(childNode, `${key}/children/${index}`)];
      })
      : [];
    return {
      key,
      label: direction ? `Split (${direction})` : "Split",
      children,
    };
  }
  if (type === "tabs") {
    const panels = Array.isArray(node?.panels)
      ? node.panels.map((panel, index) => panelNode(panel, `${key}/panels/${index}`))
      : [];
    return { key, label: "Tab group", children: panels };
  }
  return { key, label: type ? `Unknown node (${type})` : "Unknown node", children: [] };
}

/** Builds a safe, navigable outline from the JSON draft, including unknown nodes. */
export function layoutOutline(raw: unknown): LayoutOutlineNode[] {
  const document = object(raw);
  if (!document) return [];

  const root = layoutNode(document.root, "root/node");
  const result: LayoutOutlineNode[] = [{ key: "root", label: "Root", children: [root] }];
  if (Array.isArray(document.docks)) {
    document.docks.forEach((value, index) => {
      const dock = object(value);
      const id = text(dock?.id);
      result.push({
        key: `docks/${index}`,
        label: id ? `Dock: ${id}` : `Dock ${index + 1}`,
        children: dock?.root === undefined ? [] : [layoutNode(dock.root, `docks/${index}/root`)],
      });
    });
  }
  return result;
}
