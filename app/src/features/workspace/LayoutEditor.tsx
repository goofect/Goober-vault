import { createMemo, createSignal, For, onCleanup, onMount, Show, type Accessor } from "solid-js";
import { errorText, host, type LayoutDocument } from "../../host";
import { setState, state } from "../../state/vault";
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
  type LayoutTreeEdit,
  type LayoutNodeType,
} from "./layoutTree";

type LayoutEditRequest = { layoutId?: unknown };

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
  let opener: HTMLElement | null = null;
  let openedForVault: string | null = null;
  const [layout, setLayout] = createSignal<LayoutDocument | null>(null);
  const [text, setText] = createSignal("");
  const [selectedNode, setSelectedNode] = createSignal("root");
  const [message, setMessage] = createSignal("");
  const [saving, setSaving] = createSignal(false);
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
  const treeCapabilities = createMemo(() => {
    try {
      return layoutTreeCapabilities(JSON.parse(text()), selectedOutlineKey());
    } catch {
      return layoutTreeCapabilities(null, "");
    }
  });

  const canEdit = () => !state.readOnly && !saving() && !layout()?.read_only;

  const applyTreeEdit = (
    operation: (raw: unknown, key: string) => LayoutTreeEdit | null,
    description: string,
  ) => {
    if (!canEdit()) return;
    try {
      const result = operation(JSON.parse(text()), selectedOutlineKey());
      if (!result) return;
      setText(formatJson(result.raw));
      setSelectedNode(result.selectedKey);
      setMessage(`${description}. Save to keep this change.`);
    } catch {
      // Invalid JSON stays available in the text editor without a partial tree edit.
    }
  };

  const addNode = (type: LayoutNodeType, label: string) => {
    applyTreeEdit((raw, key) => addLayoutNode(raw, key, type), `${label} added to the draft`);
  };

  const open = (event: Event) => {
    const layoutId = (event as CustomEvent<LayoutEditRequest>).detail?.layoutId;
    if (typeof layoutId !== "string" || dialog.open) return;
    const layoutDocument = state.layoutRegistry?.layouts.find((candidate) => candidate.spec.id === layoutId);
    if (!layoutDocument) {
      setState("notice", "The selected layout is no longer available.");
      return;
    }
    opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    openedForVault = state.vaultKey;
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

  const removeSelectedPanel = () => {
    if (!canEdit()) return;
    try {
      const result = removeLayoutPanel(JSON.parse(text()), selectedOutlineKey());
      if (!result) return;
      setText(formatJson(result.raw));
      setSelectedNode(result.parentKey);
      setMessage("Panel removed from the draft. Save to keep this change.");
    } catch {
      // Invalid JSON has no selectable panel; its draft remains available to edit.
    }
  };

  const deleteSelectedNode = () => {
    applyTreeEdit(deleteLayoutNode, "Node deleted from the draft");
  };

  const save = async () => {
    const current = layout();
    if (!current || saving() || current.read_only || state.readOnly) return;
    if (state.vaultKey !== openedForVault) {
      setMessage("The open vault changed. Close this editor and open the layout again.");
      return;
    }
    setSaving(true);
    setMessage("");
    try {
      JSON.parse(text());
      const saved = await host.layoutSaveText({
        id: current.spec.id,
        raw_json: text(),
        expected_hash: current.hash,
      });
      if (
        state.vaultKey === openedForVault &&
        state.layoutRegistry?.layouts.some((document) => document.spec.id === current.spec.id)
      ) {
        updateRegistry(saved);
      }
      setLayout(saved);
      setText(formatJson(saved.raw));
      dialog.close();
    } catch (error: unknown) {
      setMessage(error instanceof SyntaxError ? "Enter valid JSON before saving." : errorText(error));
    } finally {
      setSaving(false);
    }
  };

  onMount(() => {
    window.addEventListener("workspace:layout-edit", open);
    onCleanup(() => window.removeEventListener("workspace:layout-edit", open));
  });

  return (
    <dialog
      class="layout-editor"
      aria-labelledby="layout-editor-title"
      onCancel={(event) => {
        if (saving()) event.preventDefault();
      }}
      onClose={() => {
        setMessage("");
        const previous = opener;
        opener = null;
        if (previous?.isConnected) previous.focus();
      }}
      ref={dialog}
    >
      <Show when={layout()}>
        {(current) => (
          <>
            <h2 id="layout-editor-title">Edit layout: {current().spec.name || current().spec.id}</h2>
            <div class="layout-editor-body">
              <nav class="layout-editor-outline" aria-label="Layout structure">
                <h3>Structure</h3>
                <Show when={outline().length > 0} fallback={<p>Structure appears when the JSON is valid.</p>}>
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
                    onClick={() => applyTreeEdit(duplicateLayoutNode, "Node duplicated in the draft")}
                  >
                    Duplicate selected node
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().moveUp}
                    onClick={() => applyTreeEdit((raw, key) => moveLayoutNode(raw, key, -1), "Node moved up in the draft")}
                  >
                    Move up
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().moveDown}
                    onClick={() => applyTreeEdit((raw, key) => moveLayoutNode(raw, key, 1), "Node moved down in the draft")}
                  >
                    Move down
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().indent}
                    onClick={() => applyTreeEdit(indentLayoutNode, "Node indented in the draft")}
                  >
                    Indent
                  </button>
                  <button
                    type="button"
                    disabled={!canEdit() || !treeCapabilities().outdent}
                    onClick={() => applyTreeEdit(outdentLayoutNode, "Node outdented in the draft")}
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
            <div class="layout-editor-actions">
              <button type="button" onClick={() => dialog.close()} disabled={saving()}>Cancel</button>
              <button
                type="button"
                onClick={() => void save()}
                disabled={saving() || current().read_only || state.readOnly}
              >
                {saving() ? "Saving…" : "Save"}
              </button>
            </div>
          </>
        )}
      </Show>
    </dialog>
  );
}
