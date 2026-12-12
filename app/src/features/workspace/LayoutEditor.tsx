import { createSignal, onCleanup, onMount, Show } from "solid-js";
import { errorText, host, type LayoutDocument } from "../../host";
import { setState, state } from "../../state/vault";

type LayoutEditRequest = { layoutId?: unknown };

function formatJson(value: unknown): string {
  return JSON.stringify(value, null, 2) ?? "{}";
}

export function LayoutEditor() {
  let dialog!: HTMLDialogElement;
  let editor!: HTMLTextAreaElement;
  let opener: HTMLElement | null = null;
  let openedForVault: string | null = null;
  const [layout, setLayout] = createSignal<LayoutDocument | null>(null);
  const [text, setText] = createSignal("");
  const [message, setMessage] = createSignal("");
  const [saving, setSaving] = createSignal(false);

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
