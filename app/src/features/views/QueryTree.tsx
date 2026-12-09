import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import type { FormulaValue, QueryRow, SavedViewEdge, SavedViewSpec } from "../../host";

type TreeView = Pick<SavedViewSpec, "name" | "fields" | "tree"> & {
  tree: NonNullable<SavedViewSpec["tree"]>;
};

type TreeBranch = {
  row: QueryRow;
  depth: number;
  parent: string | null;
  siblingIndex: number;
  siblingCount: number;
  children: TreeBranch[];
};

type VisibleBranch = Omit<TreeBranch, "children"> & { hasChildren: boolean };

let nextTreeId = 0;

function displayValue(value: unknown): string {
  if (value === null || value === undefined) return "—";
  if (Array.isArray(value)) return value.map(displayValue).join(", ");
  if (typeof value === "object") return JSON.stringify(value) ?? String(value);
  return String(value);
}

function displayFormula(value: FormulaValue): string {
  switch (value.type) {
    case "null": return "—";
    case "list": return value.value.map(displayFormula).join(", ");
    default: return String(value.value);
  }
}

function fieldValue(row: QueryRow, key: string): string {
  const formula = row.formulas[key];
  if (formula) return displayFormula(formula.value);
  const property = row.properties.find((candidate) => candidate.key === key);
  if (!property) return "—";
  return property.conflicted ? "Conflict" : displayValue(property.value);
}

function treeBranches(
  rows: readonly QueryRow[],
  edges: readonly SavedViewEdge[],
  view: TreeView,
  focusedNote: string | null,
): TreeBranch[] {
  if (!focusedNote) return [];
  const rowsByPath = new Map<string, QueryRow>();
  const rowOrder = new Map<string, number>();
  rows.forEach((row, index) => {
    if (!rowsByPath.has(row.note)) {
      rowsByPath.set(row.note, row);
      rowOrder.set(row.note, index);
    }
  });
  if (!rowsByPath.has(focusedNote)) return [];

  const adjacency = new Map<string, Set<string>>();
  const addEdge = (parent: string, child: string) => {
    const children = adjacency.get(parent) ?? new Set<string>();
    children.add(child);
    adjacency.set(parent, children);
  };
  for (const edge of edges) {
    if (edge.predicate !== view.tree.predicate) continue;
    if (view.tree.direction === "down" || view.tree.direction === "any") addEdge(edge.source, edge.target);
    if (view.tree.direction === "up" || view.tree.direction === "any") addEdge(edge.target, edge.source);
  }

  const visited = new Set<string>();
  function build(path: string, depth: number, parent: string | null, siblingIndex: number, siblingCount: number): TreeBranch | null {
    if (visited.has(path)) return null;
    const row = rowsByPath.get(path);
    if (!row) return null;
    visited.add(path);
    const candidates = depth < view.tree.depth
      ? [...(adjacency.get(path) ?? [])]
          .filter((child) => rowsByPath.has(child) && !visited.has(child))
          .sort((left, right) => (rowOrder.get(left) ?? 0) - (rowOrder.get(right) ?? 0))
      : [];
    const children = candidates
      .map((child, index) => build(child, depth + 1, path, index, candidates.length))
      .filter((child): child is TreeBranch => child !== null);
    children.forEach((child, index) => {
      child.siblingIndex = index;
      child.siblingCount = children.length;
    });
    return { row, depth, parent, siblingIndex, siblingCount, children };
  }

  const root = build(focusedNote, 0, null, 0, 1);
  return root ? [root] : [];
}

function flattenVisible(branches: readonly TreeBranch[], collapsed: ReadonlySet<string>): VisibleBranch[] {
  const result: VisibleBranch[] = [];
  function visit(branch: TreeBranch) {
    result.push({
      row: branch.row,
      depth: branch.depth,
      parent: branch.parent,
      siblingIndex: branch.siblingIndex,
      siblingCount: branch.siblingCount,
      hasChildren: branch.children.length > 0,
    });
    if (!collapsed.has(branch.row.entity_id)) branch.children.forEach(visit);
  }
  branches.forEach(visit);
  return result;
}

/** A bounded, keyboard-navigable tree renderer for declared relation views. */
export function QueryTree(props: {
  view: TreeView;
  rows: readonly QueryRow[];
  edges: readonly SavedViewEdge[];
  focusedNote: string | null;
  onOpenEntry?: (row: QueryRow) => void;
}) {
  let scroller!: HTMLDivElement;
  const treeId = `query-tree-${++nextTreeId}`;
  const [activeEntityId, setActiveEntityId] = createSignal<string | null>(null);
  const [collapsed, setCollapsed] = createSignal<ReadonlySet<string>>(new Set());
  let lastFocusedIndex = 0;

  const branches = createMemo(() => treeBranches(props.rows, props.edges, props.view, props.focusedNote));
  const visibleNodes = createMemo(() => flattenVisible(branches(), collapsed()));
  const focusedIndex = createMemo(() =>
    activeEntityId() === null ? -1 : visibleNodes().findIndex((node) => node.row.entity_id === activeEntityId()),
  );
  const activeOptionId = createMemo(() =>
    activeEntityId() ? `${treeId}-item-${encodeURIComponent(activeEntityId()!)}` : undefined,
  );
  const virtual = createVirtualizer({
    get count() { return visibleNodes().length; },
    getScrollElement: () => scroller,
    estimateSize: () => 44,
    overscan: 10,
    getItemKey: (index) => visibleNodes()[index]?.row.entity_id ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = focusedIndex();
      if (active < 0 || indexes.includes(active)) return indexes;
      return [...indexes, active].sort((left, right) => left - right);
    },
  });
  const virtualItems = createMemo(() =>
    virtual.getVirtualItems().filter((item) => item.index < visibleNodes().length),
  );

  createEffect(() => {
    const nodes = visibleNodes();
    const active = activeEntityId();
    if (!nodes.length) {
      if (active !== null) setActiveEntityId(null);
      lastFocusedIndex = 0;
      return;
    }
    const index = active === null ? -1 : nodes.findIndex((node) => node.row.entity_id === active);
    if (index < 0) {
      const nextIndex = Math.min(lastFocusedIndex, nodes.length - 1);
      setActiveEntityId(nodes[nextIndex].row.entity_id);
      lastFocusedIndex = nextIndex;
      return;
    }
    lastFocusedIndex = index;
    virtual.scrollToIndex(index, { align: "auto" });
  });

  function itemId(row: QueryRow) {
    return `${treeId}-item-${encodeURIComponent(row.entity_id)}`;
  }

  function moveFocus(index: number) {
    const node = visibleNodes()[index];
    if (node) setActiveEntityId(node.row.entity_id);
  }

  function toggleCollapsed(entityId: string) {
    setCollapsed((current) => {
      const next = new Set(current);
      if (next.has(entityId)) next.delete(entityId);
      else next.add(entityId);
      return next;
    });
  }

  function onKeyDown(event: KeyboardEvent) {
    const nodes = visibleNodes();
    if (!nodes.length) return;
    const index = Math.max(0, focusedIndex());
    const current = nodes[index];
    switch (event.key) {
      case "ArrowDown": moveFocus(Math.min(nodes.length - 1, index + 1)); break;
      case "ArrowUp": moveFocus(Math.max(0, index - 1)); break;
      case "Home": moveFocus(0); break;
      case "End": moveFocus(nodes.length - 1); break;
      case "ArrowRight":
        if (current.hasChildren && collapsed().has(current.row.entity_id)) {
          toggleCollapsed(current.row.entity_id);
        } else if (current.hasChildren) {
          moveFocus(index + 1);
        }
        break;
      case "ArrowLeft":
        if (current.hasChildren && !collapsed().has(current.row.entity_id)) {
          toggleCollapsed(current.row.entity_id);
        } else if (current.parent) {
          const parent = nodes.findIndex((node) => node.row.note === current.parent);
          if (parent >= 0) moveFocus(parent);
        }
        break;
      case "Enter":
        props.onOpenEntry?.(current.row);
        event.preventDefault();
        return;
      default: return;
    }
    event.preventDefault();
  }

  function accessibleName(node: VisibleBranch): string {
    const stateText = node.hasChildren
      ? collapsed().has(node.row.entity_id) ? "collapsed" : "expanded"
      : "";
    const fields = props.view.fields.map((field) => `${field}: ${fieldValue(node.row, field)}`);
    return [node.row.note, stateText, ...fields].filter(Boolean).join(", ");
  }

  const status = createMemo(() => {
    if (!props.focusedNote) return "Open a note to show this tree view.";
    if (branches().length === 0) return "The focused note is not in this view.";
    return null;
  });

  return (
    <section class="query-tree-shell" aria-label={props.view.name}>
      <Show when={status()} fallback={
        <div
          ref={scroller}
          class="query-tree-scroll"
          role="tree"
          aria-label={props.view.name}
          aria-activedescendant={activeOptionId()}
          tabIndex={0}
          onKeyDown={onKeyDown}
        >
          <div class="query-tree-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtualItems()}>
              {(item) => {
                const node = () => visibleNodes()[item.index];
                const row = () => node().row;
                const isCollapsed = () => collapsed().has(row().entity_id);
                return (
                  <div
                    id={itemId(row())}
                    class="query-tree-item"
                    role="treeitem"
                    aria-level={node().depth + 1}
                    aria-posinset={node().siblingIndex + 1}
                    aria-setsize={node().siblingCount}
                    aria-expanded={node().hasChildren ? !isCollapsed() : undefined}
                    aria-selected={activeEntityId() === row().entity_id}
                    aria-label={accessibleName(node())}
                    style={{
                      transform: `translateY(${item.start}px)`,
                      "padding-left": `${node().depth * 1.25 + 0.5}rem`,
                    }}
                    onClick={() => {
                      setActiveEntityId(row().entity_id);
                      scroller.focus();
                    }}
                  >
                    <span class="query-tree-disclosure" aria-hidden="true">
                      {node().hasChildren ? isCollapsed() ? "▸" : "▾" : "·"}
                    </span>
                    <span class="query-tree-entry">{row().note}</span>
                    <span class="query-tree-fields">
                      <For each={props.view.fields}>
                        {(field) => (
                          <span class="query-tree-field">
                            <span class="query-tree-field-name">{field}</span>
                            <span>{fieldValue(row(), field)}</span>
                          </span>
                        )}
                      </For>
                    </span>
                  </div>
                );
              }}
            </For>
          </div>
        </div>
      }>
        {(message) => <p class="query-tree-empty" role="status">{message()}</p>}
      </Show>
    </section>
  );
}
