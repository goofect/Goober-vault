import { createEffect, createMemo, createSignal, For, on, onCleanup, Show, untrack, onMount } from "solid-js";
import { createVirtualizer, defaultRangeExtractor } from "@tanstack/solid-virtual";
import { host, type InferredEdgeRow, type QueryRow, type SavedViewEdge, type SavedViewSpec } from "../../host";
import { onAppearanceChange } from "../../state/appearance";
import { ruleStyleTags, ruleStyleVariables } from "../rules";
import { setState, state } from "../../state/vault";
import { besideName, fieldLabel, fieldValue, fileName, folderName } from "./viewField";
import { PanelNotice } from "../states/PanelNotice";

type TreeView = Pick<SavedViewSpec, "name" | "fields" | "tree"> & {
  tree: NonNullable<SavedViewSpec["tree"]>;
};

type TreeBranch = {
  row: QueryRow;
  depth: number;
  parent: string | null;
  siblingIndex: number;
  siblingCount: number;
  alternateParents: string[];
  /** Set when the edge from the parent exists only by inference. */
  inferred: InferredEdgeRow | null;
  /** Parents this note has only by inference, besides the one it hangs under. */
  inferredParents: string[];
  children: TreeBranch[];
};

type VisibleBranch = Omit<TreeBranch, "children"> & { hasChildren: boolean };

const edgeKey = (source: string, target: string) => `${source}\u0000${target}`;

let nextTreeId = 0;

function treeBranches(
  rows: readonly QueryRow[],
  edges: readonly SavedViewEdge[],
  view: TreeView,
  focusedNote: string | null,
  inferred: ReadonlyMap<string, InferredEdgeRow> = new Map(),
  wholeWhenUnrelated = false,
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
  const direction = view.tree.dir ?? "incoming";
  const maxDepth = view.tree.depth ?? 12;
  type Links = Map<string, Set<string>>;
  const link = (links: Links, from: string, to: string) => {
    const linked = links.get(from) ?? new Set<string>();
    linked.add(to);
    links.set(from, linked);
  };
  // Stored edges and inferred ones are kept apart, since only stored ones shape the tree.
  const stored = { children: new Map() as Links, parents: new Map() as Links };
  const guessed = { children: new Map() as Links, parents: new Map() as Links };
  for (const edge of edges) {
    if (edge.predicate !== view.tree.predicate) continue;
    const [parent, child] = direction === "outgoing" ? [edge.source, edge.target] : [edge.target, edge.source];
    const links = inferred.has(edgeKey(edge.source, edge.target)) ? guessed : stored;
    link(links.children, parent, child);
    link(links.parents, child, parent);
  }
  const inferredEdge = (parent: string, child: string) => (direction === "outgoing"
    ? inferred.get(edgeKey(parent, child))
    : inferred.get(edgeKey(child, parent))) ?? null;

  const comparePaths = (left: string, right: string) =>
    (rowOrder.get(left) ?? Number.MAX_SAFE_INTEGER) - (rowOrder.get(right) ?? Number.MAX_SAFE_INTEGER)
    || left.localeCompare(right);
  const branchesByPath = new Map<string, TreeBranch>();
  const queue: TreeBranch[] = [];
  const expand = (parent: TreeBranch, children: Links) => {
    if (parent.depth >= maxDepth) return;
    const candidates = [...(children.get(parent.row.note) ?? [])]
      .filter((path) => rowsByPath.has(path) && !branchesByPath.has(path))
      .sort(comparePaths);
    for (const path of candidates) {
      const child: TreeBranch = {
        row: rowsByPath.get(path)!,
        depth: parent.depth + 1,
        parent: parent.row.note,
        siblingIndex: 0,
        siblingCount: 1,
        alternateParents: [],
        inferred: children === guessed.children ? inferredEdge(parent.row.note, path) : null,
        inferredParents: [],
        children: [],
      };
      parent.children.push(child);
      branchesByPath.set(path, child);
      queue.push(child);
    }
  };
  // Every note a stored path reaches is placed by it; inferred edges only add the rest.
  let walked = 0;
  const walkStored = () => {
    for (; walked < queue.length; walked += 1) expand(queue[walked], stored.children);
  };
  const roots: TreeBranch[] = [];
  let offset = 0;
  const addRoot = (path: string) => {
    const row = rowsByPath.get(path);
    if (!row || branchesByPath.has(path)) return;
    const root: TreeBranch = {
      row,
      depth: 0,
      parent: null,
      siblingIndex: 0,
      siblingCount: 1,
      alternateParents: [],
      inferred: null,
      inferredParents: [],
      children: [],
    };
    roots.push(root);
    branchesByPath.set(path, root);
    queue.push(root);
    walkStored();
    for (; offset < queue.length; offset += 1) {
      expand(queue[offset], guessed.children);
      walkStored();
    }
  };
  const takesPart = (path: string) =>
    [stored, guessed].some((links) => links.children.has(path) || links.parents.has(path));
  if (wholeWhenUnrelated && !(takesPart(focusedNote) && rowsByPath.has(focusedNote))) {
    // The note is outside the relation, so the whole of it is drawn: the notes with
    // nothing above them first, then anything only a loop holds.
    const related = [...rowsByPath.keys()].filter(takesPart).sort(comparePaths);
    related.filter((path) => !stored.parents.has(path) && !guessed.parents.has(path)).forEach(addRoot);
    related.forEach(addRoot);
  }
  if (!roots.length) addRoot(focusedNote);
  roots.forEach((root, siblingIndex) => {
    root.siblingIndex = siblingIndex;
    root.siblingCount = roots.length;
  });

  for (const [path, branch] of branchesByPath) {
    branch.children.forEach((child, siblingIndex) => {
      child.siblingIndex = siblingIndex;
      child.siblingCount = branch.children.length;
    });
    // A parent below this note would read as a loop, so it is not named.
    const others = (parents: ReadonlySet<string> | undefined) => [...(parents ?? [])]
      .filter((parent) => {
        if (parent === branch.parent) return false;
        let candidate = branchesByPath.get(parent);
        if (!candidate) return false;
        while (candidate) {
          if (candidate.row.note === path) return false;
          candidate = candidate.parent ? branchesByPath.get(candidate.parent) : undefined;
        }
        return true;
      })
      .sort(comparePaths);
    branch.alternateParents = others(stored.parents.get(path));
    branch.inferredParents = others(guessed.parents.get(path));
  }
  return roots;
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
      alternateParents: branch.alternateParents,
      inferred: branch.inferred,
      inferredParents: branch.inferredParents,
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
  /** Draws every branch when the focused note takes no part, as a view in a note does. */
  wholeWhenUnrelated?: boolean;
  onOpenEntry?: (row: QueryRow, event?: MouseEvent | KeyboardEvent) => void;
}) {
  // A signal, so the virtualizer moves to each new scroller: it comes and goes with the rows.
  // Set once mounted: before that the element belongs to no window and cannot be observed.
  const [scroller, setScroller] = createSignal<HTMLDivElement>();
  const treeId = `query-tree-${++nextTreeId}`;
  const [activeEntityId, setActiveEntityId] = createSignal<string | null>(null);
  const [collapsed, setCollapsed] = createSignal<ReadonlySet<string>>(new Set());
  let lastFocusedIndex = 0;

  // Inferred relations are an opt-in layer: the switch shows only when the vault has some
  // for this view's predicate, and a stored edge always wins over an inferred one.
  const [available, setAvailable] = createSignal<InferredEdgeRow[]>([]);
  const [showInferred, setShowInferred] = createSignal(false);
  let inferredRequest = 0;
  createEffect(on(() => [props.view.tree.predicate, state.vaultKey, state.indexVersion] as const, ([predicate]) => {
    const mine = ++inferredRequest;
    void (async () => {
      try {
        const answer = await host.inferredEdges(predicate);
        if (mine === inferredRequest) setAvailable(answer.edges);
      } catch {
        if (mine === inferredRequest) setAvailable([]);
      }
    })();
  }));
  const inferredRows = createMemo(() => {
    if (!showInferred()) return new Map<string, InferredEdgeRow>();
    const stored = new Set(props.edges.map((edge) => edgeKey(edge.source, edge.target)));
    return new Map(available()
      .map((edge) => [edgeKey(edge.source_path, edge.target_path), edge] as const)
      .filter(([key]) => !stored.has(key)));
  });
  const edges = createMemo<readonly SavedViewEdge[]>(() => [
    ...props.edges,
    ...[...inferredRows().values()].map((edge) => ({
      predicate: edge.predicate,
      source: edge.source_path,
      target: edge.target_path,
      origins: ["inferred"],
    })),
  ]);
  const branches = createMemo(() => treeBranches(props.rows, edges(), props.view, props.focusedNote, inferredRows(), props.wholeWhenUnrelated));
  const visibleNodes = createMemo(() => flattenVisible(branches(), collapsed()));
  const focusedIndex = createMemo(() =>
    activeEntityId() === null ? -1 : visibleNodes().findIndex((node) => node.row.entity_id === activeEntityId()),
  );
  const activeOptionId = createMemo(() =>
    activeEntityId() ? `${treeId}-item-${encodeURIComponent(activeEntityId()!)}` : undefined,
  );
  const rowHeight = () => Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--tree-row-height"));
  const virtual = createVirtualizer({
    get count() { return visibleNodes().length; },
    getScrollElement: () => scroller() ?? null,
    estimateSize: rowHeight,
    overscan: 10,
    getItemKey: (index) => visibleNodes()[index]?.row.entity_id ?? index,
    rangeExtractor: (range) => {
      const indexes = defaultRangeExtractor(range);
      const active = focusedIndex();
      if (active < 0 || indexes.includes(active)) return indexes;
      return [...indexes, active].sort((left, right) => left - right);
    },
  });
  onAppearanceChange(() => virtual.measure());
  const virtualItems = createMemo(() =>
    virtual.getVirtualItems().filter((item) => item.index < visibleNodes().length),
  );

  createEffect(() => {
    const activeId = activeEntityId();
    const active = visibleNodes().find((node) => node.row.entity_id === activeId);
    if (active?.alternateParents.length) {
      setState("treeParents", {
        owner: treeId,
        note: active.row.note,
        parents: [...active.alternateParents],
      });
    } else if (untrack(() => state.treeParents?.owner) === treeId) {
      setState("treeParents", null);
    }
  });
  onCleanup(() => {
    if (untrack(() => state.treeParents?.owner) === treeId) {
      setState("treeParents", null);
    }
  });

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
  });

  function itemId(row: QueryRow) {
    return `${treeId}-item-${encodeURIComponent(row.entity_id)}`;
  }

  function moveFocus(index: number) {
    const node = visibleNodes()[index];
    if (!node) return;
    setActiveEntityId(node.row.entity_id);
    // Only a move by the person scrolls: rows read again leave the view where it is.
    virtual.scrollToIndex(index, { align: "auto" });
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
        props.onOpenEntry?.(current.row, event);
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
    const fields = besideName(props.view.fields).map((field) => `${fieldLabel(field)}: ${fieldValue(node.row, field)}`);
    const otherParents = node.alternateParents.length
      ? `also under ${node.alternateParents.length}: ${node.alternateParents.join(", ")}`
      : "";
    const inferred = node.inferred ? `inferred by ${node.inferred.rule_kind}` : "";
    const inferredUnder = node.inferredParents.length ? `inferred under: ${node.inferredParents.join(", ")}` : "";
    return [node.row.note, stateText, inferred, otherParents, inferredUnder, ...fields].filter(Boolean).join(", ");
  }

  const status = createMemo(() => {
    if (!props.focusedNote) return "Open a note to show this tree view.";
    if (branches().length === 0) return "The focused note is not in this view.";
    return null;
  });

  return (
    <section class="query-tree-shell" aria-label={props.view.name}>
      <Show when={available().length > 0}>
        <label class="query-tree-inferred-toggle">
          <input type="checkbox" checked={showInferred()} onChange={(event) => setShowInferred(event.currentTarget.checked)} />
          Show inferred relations
        </label>
      </Show>
      <Show when={status()} fallback={
        <div
          ref={(element) => onMount(() => setScroller(element))}
          class="query-tree-scroll"
          role="tree"
          aria-label={props.view.name}
          aria-activedescendant={activeOptionId()}
          tabIndex={0}
          onKeyDown={onKeyDown}
        >
          <div class="query-tree-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtualItems()}>
              {(item) => (
                // The tree can shrink before the virtualizer drops the item: no node, no element.
                <Show when={visibleNodes()[item.index]}>
                  {(node) => {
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
                      data-note={row().note}
                      data-style={ruleStyleTags(row().rules, "note")}
                      style={{
                        transform: `translateY(${item.start}px)`,
                        "padding-left": `${node().depth * 1.25 + 0.5}rem`,
                        ...ruleStyleVariables(row().rules, "note"),
                      }}
                      onClick={(event) => {
                        setActiveEntityId(row().entity_id);
                        scroller()?.focus();
                        props.onOpenEntry?.(row(), event);
                      }}
                    >
                      <span
                        class="query-tree-disclosure"
                        aria-hidden="true"
                        onClick={(event) => {
                          if (!node().hasChildren) return;
                          event.stopPropagation();
                          setActiveEntityId(row().entity_id);
                          scroller()?.focus();
                          toggleCollapsed(row().entity_id);
                        }}
                      >
                        {node().hasChildren ? isCollapsed() ? "▸" : "▾" : "·"}
                      </span>
                      <span class="query-tree-entry-group">
                        <span class="query-tree-title">
                          <span class="query-tree-entry" title={row().note}>{fileName(row().note)}</span>
                          <Show when={folderName(row().note)}>{(folder) => <span class="query-tree-path">{folder()}</span>}</Show>
                        </span>
                        <Show when={node().inferred}>
                          {(inferred) => (
                            <span
                              class="query-tree-inferred"
                              title={`Inferred by ${inferred().rule_kind}${inferred().via.length ? `: ${inferred().via.join(" \u2192 ")}` : ""}`}
                            >
                              inferred
                            </span>
                          )}
                        </Show>
                        <Show when={node().inferredParents.length > 0}>
                          <span class="query-tree-inferred" title={`Inferred under: ${node().inferredParents.join(", ")}`}>
                            +{node().inferredParents.length} inferred
                          </span>
                        </Show>
                        <Show when={node().alternateParents.length > 0}>
                          <span
                            class="query-tree-also-under"
                            title={`Also under: ${node().alternateParents.join(", ")}`}
                            aria-label={`Also under: ${node().alternateParents.join(", ")}`}
                          >
                            also under {node().alternateParents.length}
                          </span>
                        </Show>
                      </span>
                      <span class="query-tree-fields">
                        <For each={besideName(props.view.fields)}>
                          {(field) => (
                            <span class="query-tree-field">
                              <span class="query-tree-field-name">{fieldLabel(field)}</span>
                              <span title={fieldValue(row(), field)}>{fieldValue(row(), field)}</span>
                            </span>
                          )}
                        </For>
                      </span>
                    </div>
                    );
                  }}
                </Show>
              )}
            </For>
          </div>
        </div>
      }>
        {(message) => <PanelNotice kind="empty" class="query-tree-empty" text={message()} />}
      </Show>
    </section>
  );
}
