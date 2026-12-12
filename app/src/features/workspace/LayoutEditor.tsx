import { createMemo, createSignal, For, onCleanup, onMount, Show, type Accessor } from "solid-js";
import { errorText, host, type LayoutDocument } from "../../host";
import { setState, state } from "../../state/vault";
import { layoutOutline, removeLayoutPanel, type LayoutOutlineNode } from "./layoutTree";

type LayoutEditRequest = { layoutId?: unknown };

function formatJson(value: unknown): string {
  return JSON.stringify(value, null, 2) ?? "{}";
}

function hasOutlineKey(nodes: readonly LayoutOutlineNode[], key: string): boolean {
  return nodes.some((node) => node.key === key || hasOutlineKey(node.children, key));
}

function findOutlineNode(nodes: readonly LayoutOutlineNode[], key: string): LayoutOutlineNode | null {
  for (const node of nodes) {
    if (node.key === key) return node;
    const child = findOutlineNode(node.children, key);
    if (child) return child;
  }
  return null;
}

function LayoutOutlineList(props: {
  nodes: readonly LayoutOutlineNode[];
  selectedKey: Accessor<string>;
  select: (key: string) => void;
}) {
  return (
    <ul class="layout-editor-tree">
      <For each={props.nodes}>
        {(node) => (
          <li>
            <button
              type="button"
              class="layout-editor-tree-item"
              aria-current={props.selectedKey() === node.key ? "true" : undefined}
              onClick={() => props.select(node.key)}
            >
              {node.label}
            </button>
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
  const selectedOutlineNode = createMemo(() => findOutlineNode(outline(), selectedOutlineKey()));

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
    if (state.readOnly || saving()) return;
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
                  />
                </Show>
                <button
                  type="button"
                  class="layout-editor-delete-panel"
                  disabled={selectedOutlineNode()?.kind !== "panel" || saving() || current().read_only || state.readOnly}
                  onClick={removeSelectedPanel}
                >
                  Delete selected panel
                </button>
              </nav>
              <div class="layout-editor-json-column">
                <label for="layout-editor-json">Layout JSON</label>
                <textarea
                  id="layout-editor-json"
                  spellcheck={false}
                  aria-describedby="layout-editor-message"
                  value={text()}
                  readOnly={current().read_only || state.readOnly}
                  onInput={(event) => setText(event.currentTarget.value)}
                  ref={editor}
                />
                <p id="layout-editor-message" class="layout-editor-message" role="status">{message()}</p>
              </div>
            </div>
            <div class="layout-editor-actions">
              <button type="button" onClick={() => dialog.close()}>Cancel</button>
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
