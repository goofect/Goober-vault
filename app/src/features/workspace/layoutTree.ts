export interface LayoutOutlineNode {
  key: string;
  label: string;
  kind: "root" | "dock" | "split" | "tabs" | "panel" | "unknown";
  targetPath: Array<string | number>;
  parentKey?: string;
  /** True for a dock whose `hidden` member is `true`. */
  hidden?: boolean;
  children: LayoutOutlineNode[];
}

export type LayoutNodeType = "row" | "column" | "tabs";

export interface LayoutTreeEdit {
  raw: unknown;
  selectedKey: string;
}

export interface LayoutTreeCapabilities {
  add: boolean;
  duplicate: boolean;
  moveUp: boolean;
  moveDown: boolean;
  indent: boolean;
  outdent: boolean;
  deleteNode: boolean;
  deletePanel: boolean;
}

const MAX_LAYOUT_EDITOR_DEPTH = 32;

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

function layoutNode(
  value: unknown,
  key: string,
  targetPath: Array<string | number>,
  parentKey: string,
  depth: number,
): LayoutOutlineNode {
  if (depth > MAX_LAYOUT_EDITOR_DEPTH) throw new RangeError("Layout exceeds the editor nesting limit.");
  const node = object(value);
  const type = text(node?.type);
  if (type === "row" || type === "column") {
    const children = Array.isArray(node?.children)
      ? node.children.map((child, index) => layoutNode(
        child,
        `${key}/children/${index}`,
        [...targetPath, "children", index],
        key,
        depth + 1,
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

  try {
    const root = layoutNode(document.root, "root/node", ["root"], "root", 1);
    const result: LayoutOutlineNode[] = [{ key: "root", label: "Root", kind: "root", targetPath: ["root"], children: [root] }];
    if (document.docks && typeof document.docks === "object" && !Array.isArray(document.docks)) {
      Object.entries(document.docks).forEach(([side, value]) => {
        const dock = object(value);
        result.push({
          key: `docks/${side}`,
          label: dock?.hidden === true ? `Dock: ${side} (hidden)` : `Dock: ${side}`,
          hidden: dock?.hidden === true ? true : undefined,
          kind: "dock",
          targetPath: ["docks", side],
          children: dock === null
            ? []
            : [layoutNode(dock, `docks/${side}/tabs`, ["docks", side], `docks/${side}`, 1)],
        });
      });
    }
    return result;
  } catch {
    return [];
  }
}

function findNode(nodes: readonly LayoutOutlineNode[], key: string): LayoutOutlineNode | null {
  for (const node of nodes) {
    if (node.key === key) return node;
    const child = findNode(node.children, key);
    if (child) return child;
  }
  return null;
}

function cloneJson<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function valueAtPath(value: unknown, path: readonly (string | number)[]): unknown {
  let current = value;
  for (const segment of path) {
    if (Array.isArray(current) && typeof segment === "number" && segment >= 0 && segment < current.length) {
      current = current[segment];
    } else if (
      typeof segment === "string" &&
      object(current) &&
      Object.prototype.hasOwnProperty.call(current, segment)
    ) {
      current = (current as Record<string, unknown>)[segment];
    } else {
      return undefined;
    }
  }
  return current;
}

interface NodeArrayContext {
  list: unknown[];
  index: number;
  arrayName: "children" | "tabs";
  ownerPath: Array<string | number>;
}

function nodeArrayContext(raw: unknown, node: LayoutOutlineNode): NodeArrayContext | null {
  const index = node.targetPath.at(-1);
  const arrayName = node.targetPath.at(-2);
  if (
    typeof index !== "number" ||
    !Number.isInteger(index) ||
    (arrayName !== "children" && arrayName !== "tabs")
  ) return null;

  const list = valueAtPath(raw, node.targetPath.slice(0, -1));
  if (!Array.isArray(list) || index < 0 || index >= list.length) return null;

  const ownerPath = node.targetPath.slice(0, -2);
  return { list, index, arrayName, ownerPath };
}

function weightsAtContext(raw: unknown, context: NodeArrayContext): unknown[] | null {
  if (context.arrayName !== "children") return null;
  const owner = object(valueAtPath(raw, context.ownerPath));
  const list = valueAtPath(raw, [...context.ownerPath, context.arrayName]);
  return Array.isArray(list) && Array.isArray(owner?.weights) && owner.weights.length === list.length
    ? owner.weights
    : null;
}

function indexedKey(key: string, index: number): string {
  return key.replace(/\/\d+$/, `/${index}`);
}

function splitAt(raw: unknown, node: LayoutOutlineNode): Record<string, unknown> | null {
  const split = object(valueAtPath(raw, node.targetPath));
  return split?.type === "row" || split?.type === "column" ? split : null;
}

function isPositiveWeight(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value > 0;
}

function typicalWeight(weights: readonly unknown[]): number {
  const usable = weights.filter(isPositiveWeight);
  if (!usable.length) return 1;
  const maximum = usable.reduce((largest, weight) => Math.max(largest, weight), 0);
  const meanShare = usable.reduce((sum, weight) => sum + weight / maximum, 0) / usable.length;
  return maximum * Math.min(1, meanShare);
}

function weightFraction(weights: readonly unknown[] | null, index: number, count: number): number {
  if (weights && weights.every(isPositiveWeight)) {
    const maximum = weights.reduce((largest, weight) => Math.max(largest, weight), 0);
    const total = weights.reduce((sum, weight) => sum + weight / maximum, 0);
    const fraction = (weights[index] / maximum) / total;
    if (Number.isFinite(fraction) && fraction > 0) return fraction;
  }
  return 1 / count;
}

function outdentContext(raw: unknown, node: LayoutOutlineNode): {
  parent: LayoutOutlineNode;
  grandparent: LayoutOutlineNode;
  parentSiblings: NodeArrayContext;
} | null {
  const currentContext = nodeArrayContext(raw, node);
  if (!currentContext || currentContext.arrayName !== "children" || !node.parentKey) return null;
  const outline = layoutOutline(raw);
  const parent = findNode(outline, node.parentKey);
  if (!parent || parent.kind !== "split" || !parent.parentKey) return null;
  const grandparent = findNode(outline, parent.parentKey);
  if (!grandparent || grandparent.kind !== "split") return null;
  const parentValue = object(valueAtPath(raw, parent.targetPath));
  if (
    currentContext.list.length === 1 &&
    parentValue &&
    Object.keys(parentValue).some((member) => !["type", "children", "weights"].includes(member))
  ) return null;
  const parentSiblings = nodeArrayContext(raw, parent);
  if (!parentSiblings || parentSiblings.arrayName !== "children") return null;
  return { parent, grandparent, parentSiblings };
}

export function layoutTreeCapabilities(raw: unknown, key: string): LayoutTreeCapabilities {
  const node = findNode(layoutOutline(raw), key);
  const noActions: LayoutTreeCapabilities = {
    add: false,
    duplicate: false,
    moveUp: false,
    moveDown: false,
    indent: false,
    outdent: false,
    deleteNode: false,
    deletePanel: false,
  };
  if (!node) return noActions;

  const context = nodeArrayContext(raw, node);
  const previous = context && context.arrayName === "children" && context.index > 0
    ? findNode(layoutOutline(raw), indexedKey(node.key, context.index - 1))
    : null;
  const canDelete = Boolean(
    context &&
    node.kind !== "root" &&
    node.kind !== "dock" &&
    node.kind !== "panel" &&
    !(context.arrayName === "children" && context.list.length === 1),
  );

  return {
    add: node.kind === "split" && splitAt(raw, node) !== null,
    duplicate: node.kind !== "root" && node.kind !== "dock" && context !== null,
    moveUp: context !== null && context.index > 0,
    moveDown: context !== null && context.index < context.list.length - 1,
    indent: Boolean(
      context &&
      context.arrayName === "children" &&
      context.index > 0 &&
      context.list.length > 1 &&
      previous?.kind === "split",
    ),
    outdent: outdentContext(raw, node) !== null,
    deleteNode: canDelete,
    deletePanel: node.kind === "panel" && context !== null,
  };
}

export function addLayoutNode(raw: unknown, key: string, type: LayoutNodeType): LayoutTreeEdit | null {
  const node = findNode(layoutOutline(raw), key);
  if (!node || node.kind !== "split") return null;
  const split = splitAt(raw, node);
  if (!split) return null;
  const originalChildren = Array.isArray(split.children) ? split.children : [];
  const added: unknown = type === "tabs"
    ? { tabs: [] }
    : { type, children: [{ tabs: [] }] };
  const copy = cloneJson(raw);
  const copiedSplit = object(valueAtPath(copy, node.targetPath));
  if (!copiedSplit) return null;
  const copiedChildren = Array.isArray(copiedSplit.children) ? copiedSplit.children : [];
  const copiedWeights = Array.isArray(copiedSplit.weights) && copiedSplit.weights.length === originalChildren.length
    ? copiedSplit.weights
    : null;
  copiedChildren.push(added);
  Object.defineProperty(copiedSplit, "children", {
    value: copiedChildren,
    configurable: true,
    enumerable: true,
    writable: true,
  });
  if (copiedWeights) copiedWeights.push(typicalWeight(copiedWeights));
  return { raw: copy, selectedKey: `${node.key}/children/${originalChildren.length}` };
}

function clearDuplicatedPanelIds(value: unknown): void {
  const record = object(value);
  if (!record) return;
  if (record.type === "row" || record.type === "column") {
    if (Array.isArray(record.children)) record.children.forEach(clearDuplicatedPanelIds);
  } else if (Array.isArray(record.tabs)) {
    for (const entry of record.tabs) {
      const panel = object(entry);
      if (panel && Object.prototype.hasOwnProperty.call(panel, "id")) delete panel.id;
    }
  }
}

export function duplicateLayoutNode(raw: unknown, key: string): LayoutTreeEdit | null {
  const node = findNode(layoutOutline(raw), key);
  if (!node || node.kind === "root" || node.kind === "dock") return null;
  const context = nodeArrayContext(raw, node);
  if (!context) return null;

  const copy = cloneJson(raw);
  const list = valueAtPath(copy, node.targetPath.slice(0, -1));
  if (!Array.isArray(list)) return null;
  const duplicate = cloneJson(list[context.index]);
  const weights = weightsAtContext(copy, context);
  if (node.kind === "panel") {
    const panel = object(duplicate);
    if (panel && Object.prototype.hasOwnProperty.call(panel, "id")) delete panel.id;
  } else {
    clearDuplicatedPanelIds(duplicate);
  }
  list.splice(context.index + 1, 0, duplicate);
  if (weights) weights.splice(context.index + 1, 0, weights[context.index]);
  return { raw: copy, selectedKey: indexedKey(node.key, context.index + 1) };
}

export function moveLayoutNode(raw: unknown, key: string, direction: -1 | 1): LayoutTreeEdit | null {
  const node = findNode(layoutOutline(raw), key);
  if (!node || (direction !== -1 && direction !== 1)) return null;
  const context = nodeArrayContext(raw, node);
  const targetIndex = context ? context.index + direction : -1;
  if (!context || targetIndex < 0 || targetIndex >= context.list.length) return null;

  const copy = cloneJson(raw);
  const list = valueAtPath(copy, node.targetPath.slice(0, -1));
  if (!Array.isArray(list)) return null;
  const weights = weightsAtContext(copy, context);
  [list[context.index], list[targetIndex]] = [list[targetIndex], list[context.index]];
  if (weights) [weights[context.index], weights[targetIndex]] = [
    weights[targetIndex],
    weights[context.index],
  ];
  return { raw: copy, selectedKey: indexedKey(node.key, targetIndex) };
}

export function indentLayoutNode(raw: unknown, key: string): LayoutTreeEdit | null {
  const node = findNode(layoutOutline(raw), key);
  if (!node) return null;
  const context = nodeArrayContext(raw, node);
  if (
    !context ||
    context.arrayName !== "children" ||
    context.index === 0 ||
    context.list.length < 2
  ) return null;
  const outline = layoutOutline(raw);
  const previous = findNode(outline, indexedKey(node.key, context.index - 1));
  if (!previous || previous.kind !== "split") return null;
  const target = splitAt(raw, previous);
  if (!target) return null;

  const copy = cloneJson(raw);
  const source = valueAtPath(copy, node.targetPath.slice(0, -1));
  const targetSplit = object(valueAtPath(copy, previous.targetPath));
  if (!Array.isArray(source) || !targetSplit) return null;
  const sourceWeights = weightsAtContext(copy, context);
  const moved = source.splice(context.index, 1)[0];
  if (sourceWeights) sourceWeights.splice(context.index, 1);
  const targetChildren = Array.isArray(targetSplit.children) ? targetSplit.children : [];
  const targetWeights = Array.isArray(targetSplit.weights) && targetSplit.weights.length === targetChildren.length
    ? targetSplit.weights
    : null;
  const index = targetChildren.length;
  targetChildren.push(moved);
  Object.defineProperty(targetSplit, "children", {
    value: targetChildren,
    configurable: true,
    enumerable: true,
    writable: true,
  });
  if (targetWeights) targetWeights.push(typicalWeight(targetWeights));
  return { raw: copy, selectedKey: `${previous.key}/children/${index}` };
}

export function outdentLayoutNode(raw: unknown, key: string): LayoutTreeEdit | null {
  const node = findNode(layoutOutline(raw), key);
  if (!node) return null;
  const details = outdentContext(raw, node);
  if (!details) return null;
  const context = nodeArrayContext(raw, node);
  if (!context) return null;

  const copy = cloneJson(raw);
  const sourceSplit = object(valueAtPath(copy, details.parent.targetPath));
  const grandparentSplit = object(valueAtPath(copy, details.grandparent.targetPath));
  if (!sourceSplit || !grandparentSplit) return null;
  const sourceChildren = sourceSplit.children;
  const grandparentChildren = grandparentSplit.children;
  if (!Array.isArray(sourceChildren) || !Array.isArray(grandparentChildren)) return null;
  const moved = sourceChildren[context.index];
  const sourceWeights = Array.isArray(sourceSplit.weights) && sourceSplit.weights.length === sourceChildren.length
    ? sourceSplit.weights
    : null;
  const grandparentWeights = Array.isArray(grandparentSplit.weights) &&
      grandparentSplit.weights.length === grandparentChildren.length
    ? grandparentSplit.weights
    : null;
  const parentIndex = details.parentSiblings.index;

  if (sourceChildren.length === 1) {
    grandparentChildren.splice(parentIndex, 1, moved);
    return { raw: copy, selectedKey: indexedKey(details.parent.key, parentIndex) };
  }

  const fraction = weightFraction(sourceWeights, context.index, sourceChildren.length);
  sourceChildren.splice(context.index, 1);
  if (sourceWeights) sourceWeights.splice(context.index, 1);
  grandparentChildren.splice(parentIndex + 1, 0, moved);
  if (grandparentWeights) {
    const parentWeight = grandparentWeights[parentIndex];
    if (isPositiveWeight(parentWeight)) {
      grandparentWeights[parentIndex] = parentWeight * (1 - fraction);
      grandparentWeights.splice(parentIndex + 1, 0, parentWeight * fraction);
    } else {
      grandparentWeights.splice(parentIndex + 1, 0, parentWeight);
    }
  }
  return { raw: copy, selectedKey: indexedKey(details.parent.key, parentIndex + 1) };
}

export function deleteLayoutNode(raw: unknown, key: string): LayoutTreeEdit | null {
  const node = findNode(layoutOutline(raw), key);
  if (!node || node.kind === "root" || node.kind === "dock" || node.kind === "panel") return null;
  const context = nodeArrayContext(raw, node);
  if (!context || (context.arrayName === "children" && context.list.length === 1)) return null;

  const copy = cloneJson(raw);
  const list = valueAtPath(copy, node.targetPath.slice(0, -1));
  if (!Array.isArray(list)) return null;
  const weights = weightsAtContext(copy, context);
  list.splice(context.index, 1);
  if (weights) weights.splice(context.index, 1);
  return { raw: copy, selectedKey: node.parentKey ?? "root" };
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
