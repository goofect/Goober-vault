import type { LayoutNode } from "../../../host";

export function firstDeclaredTabGroup(node: LayoutNode): string | null {
  if (node.node_type === "tabs") return node.panels.length > 0 ? node.id : null;
  if (node.node_type === "split") {
    for (const child of node.children) {
      const group = firstDeclaredTabGroup(child.node);
      if (group) return group;
    }
  }
  return null;
}

export function hasDeclaredTabPanel(node: LayoutNode, groupId: string, panelId: string): boolean {
  if (node.node_type === "tabs") {
    return node.id === groupId && node.panels.some((panel) => panel.kind !== "placeholder" && panel.id === panelId);
  }
  return node.node_type === "split" && node.children.some((child) =>
    hasDeclaredTabPanel(child.node, groupId, panelId));
}
