import { onCleanup, onMount, Show, createSignal } from "solid-js";
import { errorText, host } from "../../host";
import { setState, state } from "../../state/vault";
import "./layout-editor.css";

type Target = { id: string; hash: string; vaultKey: string };

function formatRaw(raw: unknown): string {
  return `${JSON.stringify(raw, null, 2)}\n`;
}

export function LayoutEditorDialog() {
  let dialog!: HTMLDialogElement;
  let editor!: HTMLTextAreaElement;
  let opener: HTMLElement | null = null;
  const [target, setTarget] = createSignal<Target | null>(null);
  const [text, setText] = createSignal("");
  const [message, setMessage] = createSignal("");
  const [saving, setSaving] = createSignal(false);

  const parsed = () => {
    try {
      return { value: JSON.parse(text()) as unknown, error: "" };
    } catch (error) {
      return { value: undefined, error: errorText(error) };
    }
  };

  const openEditor = () => {
    if (dialog.open) return;
    const activeElement = document.activeElement;
    const containingDialog = activeElement instanceof HTMLElement ? activeElement.closest("dialog") : null;
    opener = activeElement instanceof HTMLElement && (!containingDialog || containingDialog.open)
      ? activeElement
      : null;
    setMessage("");
    setTarget(null);
    setText("");

    if (state.activeLayoutId === null) {
      setMessage("The in-code fallback layout cannot be edited until its file-tree mapping is decided.");
    } else {
      const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId);
      if (document && state.vaultKey) {
        setTarget({ id: document.spec.id, hash: document.hash, vaultKey: state.vaultKey });
        setText(formatRaw(document.raw));
      } else {
        setMessage("The active layout is not available yet. Close this dialog and try again after layouts load.");
      }
    }

    dialog.showModal();
    queueMicrotask(() => editor?.focus());
  };

  const save = async () => {
    const snapshot = target();
    const result = parsed();
    if (!snapshot || result.error || saving()) return;
    if (state.readOnly) {
      setMessage("This vault is read-only. Layout changes cannot be saved.");
      return;
    }
    if (state.vaultKey !== snapshot.vaultKey || state.activeLayoutId !== snapshot.id) {
      setMessage("The active layout changed while this editor was open. Close it and reopen the current layout.");
      return;
    }

    setSaving(true);
    setMessage("");
    try {
      const saved = await host.layoutSave({ id: snapshot.id, raw: result.value, expected_hash: snapshot.hash });
      if (state.vaultKey !== snapshot.vaultKey) return;

      const registry = state.layoutRegistry;
      const current = registry?.layouts.find((layout) => layout.spec.id === snapshot.id);
      if (registry && current?.hash === snapshot.hash) {
        setState("layoutRegistry", {
          ...registry,
          layouts: registry.layouts.map((layout) => layout.spec.id === snapshot.id ? saved : layout),
        });
      }
      setTarget({ ...snapshot, hash: saved.hash });
      setText(formatRaw(saved.raw));
      setMessage("Layout saved.");
    } catch (error) {
      setMessage(`Layout was not saved: ${errorText(error)}`);
    } finally {
      setSaving(false);
    }
  };

  const close = () => dialog.close();

  onMount(() => {
    const onEdit = () => openEditor();
    window.addEventListener("workspace:layout-edit", onEdit);
    onCleanup(() => window.removeEventListener("workspace:layout-edit", onEdit));
  });

  return (
    <dialog
      class="layout-editor"
      aria-labelledby="layout-editor-title"
      onClose={() => {
        setSaving(false);
        const previous = opener;
        opener = null;
        if (previous?.isConnected) previous.focus();
      }}
      ref={dialog}
    >
      <header class="layout-editor-header">
        <h2 id="layout-editor-title">Edit layout</h2>
        <button type="button" aria-label="Close layout editor" onClick={close}>Close</button>
      </header>
      <Show when={target()} fallback={<p class="layout-editor-message" role="status">{message()}</p>}>
        {(current) => <>
          <p class="layout-editor-description">Edit the JSON for layout “{current().id}”. Unrecognized members are retained.</p>
          <label for="layout-editor-json">Layout JSON</label>
          <textarea
            id="layout-editor-json"
            spellcheck={false}
            value={text()}
            readOnly={state.readOnly}
            aria-invalid={parsed().error ? "true" : undefined}
            onInput={(event) => {
              setText(event.currentTarget.value);
              setMessage("");
            }}
            ref={editor}
          />
          <Show when={state.readOnly}>
            <p class="layout-editor-message" role="status">This vault is read-only. The layout is available for viewing only.</p>
          </Show>
          <Show when={parsed().error}>
            <p class="layout-editor-error" role="alert">JSON cannot be saved: {parsed().error}</p>
          </Show>
          <Show when={message()}>
            <p class="layout-editor-message" role="status">{message()}</p>
          </Show>
          <footer class="layout-editor-actions">
            <button type="button" onClick={close}>Cancel</button>
            <button type="button" onClick={() => void save()} disabled={
              state.readOnly || saving() || parsed().error.length > 0 || !target()
            }>
              {saving() ? "Saving…" : "Save"}
            </button>
          </footer>
        </>}
      </Show>
    </dialog>
  );
}
