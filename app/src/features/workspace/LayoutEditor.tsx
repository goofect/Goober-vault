import { createMemo, createSignal, For, onCleanup, onMount, Show, type Accessor } from "solid-js";
import "./layoutEditor.css";
import { errorText, host, type LayoutDocument, type LayoutEdit } from "../../host";
import { setState, state } from "../../state/vault";
import { LayoutPreviewView } from "./LayoutPreviewView";
import { layoutPreview } from "./layoutPreview";
import { fallbackLayoutDocument, fallbackLayoutRaw } from "./fallbackLayout";
import { VIEW_SOURCES, viewSources } from "./viewSources";
import {
  addLayoutNode,
  deleteLayoutNode,
  duplicateLayoutNode,
  indentLayoutNode,
  layoutOutline,
  layoutTreeCapabilities,
  moveLayoutNode,
  outdentLayoutNode,
  removeLayoutPanel,
  type LayoutOutlineNode,
  type LayoutNodeType,
} from "./layoutTree";

type LayoutEditRequest = { layoutId?: unknown };

const PANEL_KINDS = [
  "editor", "file_tree", "record", "list", "table", "board", "tree", "diagnostics", "canvas", "search", "tags", "outline", "links", "relations", "trash", "buttons", "heading",
] as const;
const VIEW_PANEL_KINDS = new Set(["list", "table", "board", "tree"]);

function object(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

function valueAtPath(value: unknown, path: readonly (string | number)[]): unknown {
  let current = value;
  for (const segment of path) {
    if (Array.isArray(current) && typeof segment === "number") current = current[segment];
    else current = object(current)?.[segment as string];
  }
  return current;
}

function findOutlineNode(nodes: readonly LayoutOutlineNode[], key: string): LayoutOutlineNode | null {
  for (const node of nodes) {
    if (node.key === key) return node;
    const child = findOutlineNode(node.children, key);
    if (child) return child;
  }
  return null;
}

function formatJson(value: unknown): string {
  return JSON.stringify(value, null, 2) ?? "{}";
}

function hasOutlineKey(nodes: readonly LayoutOutlineNode[], key: string): boolean {
  return nodes.some((node) => node.key === key || hasOutlineKey(node.children, key));
}

function LayoutOutlineList(props: {
  nodes: readonly LayoutOutlineNode[];
  selectedKey: Accessor<string>;
  select: (key: string) => void;
  root?: boolean;
}) {
  return (
    <ul class="layout-editor-tree" role={props.root ? "tree" : "group"} aria-label={props.root ? "Layout nodes" : undefined}>
      <For each={props.nodes}>
        {(node) => (
          <li
            role="treeitem"
            class="layout-editor-tree-item"
            aria-label={node.label}
            aria-selected={props.selectedKey() === node.key}
            aria-expanded={node.children.length > 0 ? "true" : undefined}
            data-layout-key={node.key}
            data-layout-parent-key={node.parentKey}
            tabIndex={props.selectedKey() === node.key ? 0 : -1}
            onFocus={(event) => {
              if (event.currentTarget === event.target) props.select(node.key);
            }}
            onClick={(event) => {
              if (event.currentTarget === event.target || event.currentTarget.firstElementChild === event.target) {
                props.select(node.key);
              }
            }}
            onKeyDown={(event) => {
              if (event.currentTarget !== event.target) return;
              const tree = event.currentTarget.closest<HTMLElement>("[role='tree']");
              if (!tree) return;
              const items = [...tree.querySelectorAll<HTMLLIElement>("[role='treeitem']")];
              const index = items.indexOf(event.currentTarget);
              let target: HTMLLIElement | undefined;
              if (event.key === "ArrowDown") target = items[index + 1];
              else if (event.key === "ArrowUp") target = items[index - 1];
              else if (event.key === "Home") target = items[0];
              else if (event.key === "End") target = items.at(-1);
              else if (event.key === "ArrowRight" && node.children.length > 0) target = items[index + 1];
              else if (event.key === "ArrowLeft" && node.parentKey) {
                target = items.find((item) => item.dataset.layoutKey === node.parentKey);
              }
              if (!target) return;
              event.preventDefault();
              const targetKey = target.dataset.layoutKey;
              if (targetKey) props.select(targetKey);
              target.focus();
            }}
          >
            <span class="layout-editor-tree-label">{node.label}</span>
            <Show when={node.children.length > 0}>
              <LayoutOutlineList nodes={node.children} selectedKey={props.selectedKey} select={props.select} />
            </Show>
          </li>
        )}
      </For>
    </ul>
  );
}

export function LayoutEditor() {
  let dialog!: HTMLDialogElement;
  let editor!: HTMLTextAreaElement;
  let layoutIdInput: HTMLInputElement | undefined;
  let opener: HTMLElement | null = null;
  let openedForVault: string | null = null;
  const [layout, setLayout] = createSignal<LayoutDocument | null>(null);
  const [text, setText] = createSignal("");
  const [selectedNode, setSelectedNode] = createSignal("root");
  const [message, setMessage] = createSignal("");
  const [saving, setSaving] = createSignal(false);
  const [editing, setEditing] = createSignal(false);
  const [newPanelKind, setNewPanelKind] = createSignal<(typeof PANEL_KINDS)[number]>("editor");
  const [creating, setCreating] = createSignal(false);
  const [fallbackDraft, setFallbackDraft] = createSignal(false);
  const draftDocument = createMemo(() => {
    try {
      return object(JSON.parse(text()));
    } catch {
      return null;
    }
  });
  const outline = createMemo(() => {
    try {
      return layoutOutline(JSON.parse(text()));
    } catch {
      return [];
    }
  });
  const selectedOutlineKey = createMemo(() => {
    const selected = selectedNode();
    const nodes = outline();
    return hasOutlineKey(nodes, selected) ? selected : nodes[0]?.key ?? "";
  });
  const selectedOutlineNode = createMemo(() => findOutlineNode(outline(), selectedOutlineKey()));
  const selectedPanel = createMemo(() => {
    const selected = selectedOutlineNode();
    if (selected?.kind !== "panel") return null;
    try {
      return object(valueAtPath(JSON.parse(text()), selected.targetPath));
    } catch {
      return null;
    }
  });
  const selectedSourceMode = () => {
    const source = object(selectedPanel()?.source);
    return VIEW_SOURCES.find((mode) =>
      mode === "focus" ? source?.focus === true : typeof source?.[mode] === "string",
    ) ?? "";
  };
  const selectedSourceValue = () => {
    const mode = selectedSourceMode();
    return mode && mode !== "focus" ? String(object(selectedPanel()?.source)?.[mode] ?? "") : "";
  };
  const preview = createMemo(() => {
    try {
      return layoutPreview(JSON.parse(text()));
    } catch {
      return null;
    }
  });
  const treeCapabilities = createMemo(() => {
    try {
      return layoutTreeCapabilities(JSON.parse(text()), selectedOutlineKey());
    } catch {
      return layoutTreeCapabilities(null, "");
    }
  });

  const canEdit = () => !state.readOnly && !saving() && !editing() && !layout()?.read_only;

  const updateSelectedPanel = (update: (panel: Record<string, unknown>) => void) => {
    if (!canEdit()) return;
    const selected = selectedOutlineNode();
    if (selected?.kind !== "panel") return;
    try {
      const raw = JSON.parse(text()) as unknown;
      const draft = JSON.parse(JSON.stringify(raw)) as unknown;
      const panel = object(valueAtPath(draft, selected.targetPath));
      if (!panel) return;
      update(panel);
      setText(formatJson(draft));
      setMessage("Layout changes are in the unsaved draft. Save to keep them.");
    } catch {
      // Invalid JSON stays available in the text editor without a partial form edit.
    }
  };

  const setPanelMember = (member: string, value: unknown) => updateSelectedPanel((panel) => {
    if (value === undefined) delete panel[member];
    else panel[member] = value;
  });

  const setDocumentMember = (member: string, value: string, preserveEmpty = false) => {
    if (!canEdit()) return;
    try {
      const draft = JSON.parse(text()) as unknown;
      const document = object(draft);
      if (!document) return;
      if (preserveEmpty || value.trim()) document[member] = value;
      else delete document[member];
      setText(formatJson(draft));
      setMessage("Layout changes are in the unsaved draft. Save to keep them.");
    } catch {
      // Invalid JSON stays available in the text editor without a partial form edit.
    }
  };

  const setPanelTargetMember = (member: string, value: string) => updateSelectedPanel((panel) => {
    const target = object(panel.target) ?? {};
    if (value.trim()) target[member] = value;
    else delete target[member];
    if (Object.keys(target).length > 0) panel.target = target;
    else delete panel.target;
  });

  const setSourceMode = (mode: string) => updateSelectedPanel((panel) => {
    const source = { ...(object(panel.source) ?? {}) };
    for (const sourceMode of VIEW_SOURCES) delete source[sourceMode];
    if (mode === "focus") source.focus = true;
    else if (VIEW_SOURCES.includes(mode as typeof VIEW_SOURCES[number])) source[mode] = "";
    if (Object.keys(source).length > 0) panel.source = source;
    else delete panel.source;
  });

  const setSourceValue = (value: string) => {
    const mode = selectedSourceMode();
    if (!mode || mode === "focus") return;
    updateSelectedPanel((panel) => {
      const source = { ...(object(panel.source) ?? {}) };
      source[mode] = value;
      panel.source = source;
    });
  };

  /**
   * Runs one tree edit in the core, which owns structure, panel-ID materialization and reader
   * validation. `plan` supplies the selection to keep (and refuses edits the outline cannot
   * express); the draft text only changes when the core accepts the edit. Nothing is written.
   */
  const applyTreeEdit = async (
    plan: (raw: unknown, key: string) => { selectedKey: string } | null,
    edit: (node: LayoutOutlineNode) => LayoutEdit | null,
    description: string,
  ) => {
    if (!canEdit() || editing()) return;
    const before = text();
    let selectedKey: string;
    let request: LayoutEdit;
    try {
      const raw = JSON.parse(before) as unknown;
      const planned = plan(raw, selectedOutlineKey());
      const node = selectedOutlineNode();
      const built = node ? edit(node) : null;
      if (!planned || !built) return;
      selectedKey = planned.selectedKey;
      request = built;
    } catch {
      // Invalid JSON stays available in the text editor without a partial tree edit.
      return;
    }
    const id = creating() ? draftDocument()?.id : layout()?.spec.id;
    if (typeof id !== "string" || !id.trim()) {
      setMessage("Enter a layout ID before changing the structure.");
      return;
    }
    setEditing(true);
    try {
      const result = await host.layoutEditDraft({ id, raw_json: before, edit: request });
      if (text() !== before) {
        setMessage("The draft changed while the edit was applied, so the edit was discarded. Try again.");
        return;
      }
      if (!result.changed) {
        setMessage("That change does not apply to the selected node.");
        return;
      }
      setText(result.raw_json);
      setSelectedNode(hasOutlineKey(layoutOutline(JSON.parse(result.raw_json)), selectedKey) ? selectedKey : "root");
      setMessage(`${description}. Save to keep this change.`);
    } catch (error: unknown) {
      setMessage(errorText(error));
    } finally {
      setEditing(false);
    }
  };

  const path = (node: LayoutOutlineNode) => node.targetPath;
  const planAs = (selectedKey: (raw: unknown, key: string) => string) =>
    (raw: unknown, key: string) => ({ selectedKey: selectedKey(raw, key) });

  const addNode = (type: LayoutNodeType, label: string) => {
    void applyTreeEdit(
      (raw, key) => addLayoutNode(raw, key, type),
      (node) => ({ op: "add_node", node: path(node), kind: type }),
      `${label} added to the draft`,
    );
  };

  const addPanel = () => {
    const kind = newPanelKind();
    void applyTreeEdit(
      planAs((_raw, key) => key),
      (node) => node.kind === "tabs"
        ? { op: "add_panel", group: path(node), index: node.children.length, panel: { kind } }
        : null,
      "Panel added to the draft",
    );
  };

  const splitPane = (direction: "row" | "column") => {
    void applyTreeEdit(
      planAs((_raw, key) => key),
      (node) => node.kind === "tabs" ? { op: "split_pane", node: path(node), direction } : null,
      `Tab group split into a ${direction}`,
    );
  };

  const mergeIntoPrevious = () => {
    void applyTreeEdit(
      planAs((_raw, key) => key.replace(/\/(\d+)$/, (_m, index: string) => `/${Math.max(0, Number(index) - 1)}`)),
      (node) => {
        const index = node.targetPath.at(-1);
        const parent = node.targetPath.slice(0, -1);
        if (node.kind !== "tabs" || typeof index !== "number" || index < 1 || parent.at(-1) !== "children") return null;
        return { op: "merge_panes", source: path(node), target: [...parent, index - 1] };
      },
      "Tab group merged into the previous group",
    );
  };

  const removeSelectedPanel = () => {
    void applyTreeEdit(
      (raw, key) => {
        const removed = removeLayoutPanel(raw, key);
        return removed ? { selectedKey: removed.parentKey } : null;
      },
      (node) => node.kind === "panel" ? { op: "remove_panel", panel: path(node) } : null,
      "Panel removed from the draft",
    );
  };

  const deleteSelectedNode = () => {
    void applyTreeEdit(
      deleteLayoutNode,
      (node) => ({ op: "delete_node", node: path(node) }),
      "Node deleted from the draft",
    );
  };

  const open = (event: Event) => {
    const layoutId = (event as CustomEvent<LayoutEditRequest>).detail?.layoutId;
    if ((layoutId !== null && typeof layoutId !== "string") || dialog.open) return;
    const registry = state.layoutRegistry;
    if (!registry) {
      setState("notice", "The layout list is still loading. Try again in a moment.");
      return;
    }
    const isFallback = layoutId === null;
    const layoutDocument = isFallback
      ? { ...fallbackLayoutDocument(0.2), read_only: false, raw: fallbackLayoutRaw() }
      : registry.layouts.find((candidate) => candidate.spec.id === layoutId);
    if (!layoutDocument) {
      setState("notice", "The selected layout is no longer available.");
      return;
    }
    opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    openedForVault = state.vaultKey;
    setCreating(isFallback);
    setFallbackDraft(isFallback);
    setLayout(layoutDocument);
    setText(formatJson(layoutDocument.raw));
    setSelectedNode("root");
    setMessage(layoutDocument.read_only ? "This layout uses a newer format and is read-only." : "");
    dialog.showModal();
    editor.focus();
  };

  const updateRegistry = (saved: LayoutDocument) => {
    const registry = state.layoutRegistry;
    if (!registry) return;
    const layouts = registry.layouts.filter((document) => document.spec.id !== saved.spec.id);
    layouts.push(saved);
    layouts.sort((left, right) => left.spec.id.localeCompare(right.spec.id));
    setState("layoutRegistry", { ...registry, layouts });
  };

  const save = async () => {
    const current = layout();
    if (!current || saving() || current.read_only || state.readOnly) return;
    if (state.vaultKey !== openedForVault) {
      setMessage("The open vault changed. Close this editor and open the layout again.");
      return;
    }
    let raw: unknown;
    try {
      raw = JSON.parse(text()) as unknown;
    } catch {
      setMessage("Enter valid JSON before saving.");
      return;
    }
    const document = object(raw);
    const id = creating() ? document?.id : current.spec.id;
    if (typeof id !== "string" || !id.trim()) {
      setMessage("Enter a layout ID before saving.");
      return;
    }
    setSaving(true);
    setMessage("");
    try {
      const saved = await host.layoutSaveText({
        id,
        raw_json: text(),
        expected_hash: creating() ? null : current.hash,
      });
      if (state.vaultKey === openedForVault) {
        if (creating() || state.layoutRegistry?.layouts.some((candidate) => candidate.spec.id === current.spec.id)) {
          updateRegistry(saved);
        }
        if (creating()) setState("activeLayoutId", saved.spec.id);
      }
      setLayout(saved);
      setText(formatJson(saved.raw));
      dialog.close();
    } catch (error: unknown) {
      setMessage(errorText(error));
    } finally {
      setSaving(false);
    }
  };

  const saveAsNew = () => {
    if (!canEdit()) return;
    try {
      const draft = JSON.parse(text()) as unknown;
      const document = object(draft);
      if (!document) return;
      document.id = "";
      setText(formatJson(draft));
      setCreating(true);
      setFallbackDraft(false);
      setMessage("Choose a new layout ID, then create this layout as a separate file.");
      queueMicrotask(() => layoutIdInput?.focus());
    } catch {
      setMessage("Enter valid JSON before creating a copy.");
    }
  };

  onMount(() => {
    window.addEventListener("workspace:layout-edit", open);
    onCleanup(() => window.removeEventListener("workspace:layout-edit", open));
  });

  return (
    <dialog
      data-layer="overlay"
      class="layout-editor"
      aria-labelledby="layout-editor-title"
      onCancel={(event) => {
        if (saving()) event.preventDefault();
      }}
      onClose={() => {
        setMessage("");
        setCreating(false);
        setFallbackDraft(false);
        const previous = opener;
        opener = null;
        if (previous?.isConnected) previous.focus();
      }}
      ref={dialog}
    >
      <Show when={layout()}>
        {(current) => (
          <>
            <h2 id="layout-editor-title">
              {creating()
                ? fallbackDraft()
                  ? "Create layout from fallback"
                  : "Create layout copy"
                : `Edit layout: ${current().spec.name || current().spec.id}`}
            </h2>
            <div class="layout-editor-body">
              <nav class="layout-editor-outline" aria-label="Layout structure">
                <h3>Structure</h3>
                <Show when={outline().length > 0} fallback={<p>Structure is unavailable for this draft.</p>}>
                  <LayoutOutlineList
                    nodes={outline()}
                    selectedKey={selectedOutlineKey}
                    select={(key) => setSelectedNode(key)}
                    root
                  />
                </Show>
                <div class="layout-editor-tree-actions" role="group" aria-label="Edit selected layout node">
                  <button
                    type="button"
                    aria-label="Add tab group"
                    disabled={!canEdit() || !treeCapabilities().add}
                    onClick={() => addNode("tabs", "Tab group")}
                  >
                    Add tab group
                  </button>
                  <button
                    type="button"
                    aria-label="Add row split"
                    disabled={!canEdit() || !treeCapabilities().add}
                    onClick={() => addNode("row", "Row split")}
                  >
                    Add row split
                  </button>
                  <button
                    type="button"
                    aria-label="Add column split"
                    disabled={!canEdit() || !treeCapabilities().add}
                    onClick={() => addNode("column", "Column split")}
                  >
                    Add column split
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().duplicate}
                    onClick={() => applyTreeEdit(duplicateLayoutNode, (node) => ({ op: "duplicate_node", node: path(node) }), "Node duplicated in the draft")}
                  >
                    Duplicate selected node
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().moveUp}
                    onClick={() => applyTreeEdit((raw, key) => moveLayoutNode(raw, key, -1), (node) => ({ op: "move_sibling", node: path(node), offset: -1 }), "Node moved up in the draft")}
                  >
                    Move up
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().moveDown}
                    onClick={() => applyTreeEdit((raw, key) => moveLayoutNode(raw, key, 1), (node) => ({ op: "move_sibling", node: path(node), offset: 1 }), "Node moved down in the draft")}
                  >
                    Move down
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().indent}
                    onClick={() => applyTreeEdit(indentLayoutNode, (node) => ({ op: "indent_node", node: path(node) }), "Node indented in the draft")}
                  >
                    Indent
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().outdent}
                    onClick={() => applyTreeEdit(outdentLayoutNode, (node) => ({ op: "outdent_node", node: path(node) }), "Node outdented in the draft")}
                  >
                    Outdent
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().deleteNode}
                    onClick={deleteSelectedNode}
                  >
                    Delete selected node
                  </button>
                  <label class="layout-editor-new-panel">
                    New panel kind
                    <select
                      aria-label="New panel kind"
                      value={newPanelKind()}
                      onChange={(event) => setNewPanelKind(event.currentTarget.value as (typeof PANEL_KINDS)[number])}
                      disabled={!canEdit()}
                    >
                      <For each={PANEL_KINDS}>{(kind) => <option value={kind}>{kind}</option>}</For>
                    </select>
                  </label>
                  <button
                    type="button"
                    disabled={!canEdit() || selectedOutlineNode()?.kind !== "tabs"}
                    onClick={addPanel}
                  >
                    Add panel to group
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || selectedOutlineNode()?.kind !== "tabs"}
                    onClick={() => splitPane("row")}
                  >
                    Split group into row
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || selectedOutlineNode()?.kind !== "tabs"}
                    onClick={() => splitPane("column")}
                  >
                    Split group into column
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || selectedOutlineNode()?.kind !== "tabs"}
                    onClick={mergeIntoPrevious}
                  >
                    Merge into previous group
                  </button>
                  <button
                    type="button"
                    class="layout-editor-delete-panel"
                    disabled={!canEdit() || !treeCapabilities().deletePanel}
                    onClick={removeSelectedPanel}
                  >
                    Delete selected panel
                  </button>
                </div>
              </nav>
              <div class="layout-editor-content">
                <section class="layout-editor-properties" aria-label="Layout and panel properties">
                  <h3>Layout file</h3>
                  <Show when={creating()}>
                    <label>
                      Layout ID
                      <input
                        aria-label="Layout ID"
                        value={typeof draftDocument()?.id === "string" ? String(draftDocument()?.id) : ""}
                        onInput={(event) => setDocumentMember("id", event.currentTarget.value, true)}
                        disabled={!canEdit()}
                        spellcheck={false}
                        ref={(element) => { layoutIdInput = element; }}
                      />
                    </label>
                  </Show>
                  <label>
                    Layout name
                    <input
                      aria-label="Layout name"
                      value={typeof draftDocument()?.name === "string" ? String(draftDocument()?.name) : ""}
                      onInput={(event) => setDocumentMember("name", event.currentTarget.value)}
                      disabled={!canEdit()}
                    />
                  </label>
                  <h3>Panel properties</h3>
                  <Show when={selectedPanel()} fallback={<p>Select a panel in the structure to edit its declared fields.</p>}>
                    {(panel) => (
                      <>
                        <label>
                          Panel kind
                          <select
                            aria-label="Panel kind"
                            value={String(panel().kind ?? "")}
                            onChange={(event) => setPanelMember("kind", event.currentTarget.value)}
                            disabled={!canEdit()}
                          >
                            <Show when={!PANEL_KINDS.some((kind) => kind === panel().kind)}>
                              <option value={String(panel().kind ?? "")}>{`Unsupported: ${String(panel().kind ?? "unspecified")}`}</option>
                            </Show>
                            <For each={PANEL_KINDS}>{(kind) => <option value={kind}>{kind}</option>}</For>
                          </select>
                        </label>
                        <label>
                          Panel ID
                          <input
                            aria-label="Panel ID"
                            value={typeof panel().id === "string" ? String(panel().id) : ""}
                            onInput={(event) => setPanelMember("id", event.currentTarget.value.trim() ? event.currentTarget.value : undefined)}
                            disabled={!canEdit()}
                          />
                        </label>
                        <label>
                          Panel name
                          <input
                            aria-label="Panel name"
                            value={typeof panel().name === "string" ? String(panel().name) : ""}
                            onInput={(event) => setPanelMember("name", event.currentTarget.value.trim() ? event.currentTarget.value : undefined)}
                            disabled={!canEdit()}
                          />
                        </label>
                        <Show when={panel().kind === "editor" || panel().kind === "record"}>
                          <label class="layout-editor-check-field">
                            <input
                              type="checkbox"
                              aria-label="Follow focus"
                              checked={panel().follow_focus === true || (panel().follow_focus === undefined && panel().kind === "record")}
                              onChange={(event) => setPanelMember("follow_focus", event.currentTarget.checked)}
                              disabled={!canEdit()}
                            />
                            Follow focus
                          </label>
                          <fieldset class="layout-editor-property-group">
                            <legend>Target</legend>
                            <label>
                              Note
                              <input
                                aria-label="Target note"
                                value={typeof object(panel().target)?.note === "string" ? String(object(panel().target)?.note) : ""}
                                onInput={(event) => setPanelTargetMember("note", event.currentTarget.value)}
                                disabled={!canEdit()}
                              />
                            </label>
                            <label>
                              Scope
                              <input
                                aria-label="Target scope"
                                value={typeof object(panel().target)?.scope === "string" ? String(object(panel().target)?.scope) : ""}
                                onInput={(event) => setPanelTargetMember("scope", event.currentTarget.value)}
                                disabled={!canEdit()}
                              />
                            </label>
                          </fieldset>
                        </Show>
                        <Show when={VIEW_PANEL_KINDS.has(String(panel().kind))}>
                          <label class="layout-editor-check-field">
                            <input
                              type="checkbox"
                              aria-label="Follow focus"
                              checked={panel().follow_focus === true}
                              onChange={(event) => setPanelMember("follow_focus", event.currentTarget.checked)}
                              disabled={!canEdit()}
                            />
                            Follow focus
                          </label>
                          <fieldset class="layout-editor-property-group">
                            <legend>Source</legend>
                            <label>
                              Source kind
                              <select
                                aria-label="Source kind"
                                value={selectedSourceMode()}
                                onChange={(event) => setSourceMode(event.currentTarget.value)}
                                disabled={!canEdit()}
                              >
                                <option value="">Choose a source</option>
                                <For each={VIEW_SOURCES.filter((source) => source === selectedSourceMode() || viewSources(panel().kind).includes(source))}>{(source) => <option value={source}>{source}</option>}</For>
                              </select>
                            </label>
                            <Show when={selectedSourceMode() && selectedSourceMode() !== "focus"}>
                              <label>
                                Source value
                                <input
                                  aria-label="Source value"
                                  value={selectedSourceValue()}
                                  onInput={(event) => setSourceValue(event.currentTarget.value)}
                                  disabled={!canEdit()}
                                />
                              </label>
                            </Show>
                          </fieldset>
                        </Show>
                        <Show when={panel().kind === "tree"}>
                          <label>
                            Relation
                            <input
                              aria-label="Tree relation"
                              value={typeof panel().predicate === "string" ? String(panel().predicate) : ""}
                              onInput={(event) => setPanelMember("predicate", event.currentTarget.value.trim() ? event.currentTarget.value : undefined)}
                              disabled={!canEdit()}
                            />
                          </label>
                          <label>
                            Direction
                            <select
                              aria-label="Tree direction"
                              value={typeof panel().dir === "string" ? String(panel().dir) : "incoming"}
                              onChange={(event) => setPanelMember("dir", event.currentTarget.value)}
                              disabled={!canEdit()}
                            >
                              <option value="incoming">incoming</option>
                              <option value="outgoing">outgoing</option>
                            </select>
                          </label>
                          <label>
                            Depth
                            <input
                              type="number"
                              aria-label="Tree depth"
                              value={typeof panel().depth === "number" ? String(panel().depth) : ""}
                              onInput={(event) => setPanelMember("depth", event.currentTarget.value === "" ? undefined : Number(event.currentTarget.value))}
                              disabled={!canEdit()}
                            />
                          </label>
                        </Show>
                        <Show when={panel().kind === "canvas"}>
                          <label>
                            View
                            <input
                              aria-label="Canvas view"
                              value={typeof panel().view === "string" ? String(panel().view) : ""}
                              onInput={(event) => setPanelMember("view", event.currentTarget.value.trim() ? event.currentTarget.value : undefined)}
                              disabled={!canEdit()}
                            />
                          </label>
                        </Show>
                      </>
                    )}
                  </Show>
                </section>
                <LayoutPreviewView value={preview()} />
                <div class="layout-editor-json-column">
                  <label for="layout-editor-json">Layout JSON</label>
                  <textarea
                    id="layout-editor-json"
                    spellcheck={false}
                    aria-describedby="layout-editor-message"
                    value={text()}
                    readOnly={current().read_only || state.readOnly || saving()}
                    onInput={(event) => setText(event.currentTarget.value)}
                    ref={editor}
                  />
                  <p id="layout-editor-message" class="layout-editor-message" role="status">{message()}</p>
                </div>
              </div>
            </div>
            <div class="layout-editor-actions">
              <button type="button" onClick={() => dialog.close()} disabled={saving()}>Cancel</button>
              <Show when={!creating() && !current().read_only}>
                <button
                  type="button"
                  aria-label="Save as new layout"
                  onClick={saveAsNew}
                  disabled={!canEdit()}
                >
                  Save as new layout
                </button>
              </Show>
              <button
                type="button"
                onClick={() => void save()}
                disabled={saving() || current().read_only || state.readOnly}
              >
                {saving() ? "Saving…" : creating() ? "Create layout" : "Save"}
              </button>
            </div>
          </>
        )}
      </Show>
    </dialog>
  );
}
