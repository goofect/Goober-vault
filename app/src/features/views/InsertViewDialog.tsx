import { createResource, createSignal, For, onMount, Show } from "solid-js";
import { host } from "../../host";
import { currentNoteEditor, insertIntoEditor } from "../library/editorBridge";
import { setInsertViewOpen } from "./insertViewState";
import { missingAnswer, type NewViewKind, viewBlockText } from "./viewBlockText";
import "../definitions/definitions.css";

const KINDS: [NewViewKind, string][] = [
  ["table", "Table"],
  ["list", "List"],
  ["board", "Board"],
  ["tree", "Tree"],
  ["graph", "Graph"],
];

/** Writes a `view` block into the open note, so that nobody has to type its JSON. */
export function InsertViewDialog() {
  let dialog!: HTMLDialogElement;
  // The note to write into is the one in use when the dialog opens.
  const editor = currentNoteEditor();
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const [kind, setKind] = createSignal<NewViewKind>("table");
  const [name, setName] = createSignal("");
  const [folder, setFolder] = createSignal("");
  const [fields, setFields] = createSignal<string[]>([]);
  const [column, setColumn] = createSignal("");
  const [relation, setRelation] = createSignal("");
  const [error, setError] = createSignal("");
  // Both only offer choices; a name can always be typed.
  const [properties] = createResource(() => host.propertyKeys().catch(() => []), { initialValue: [] });
  const [relations] = createResource(
    () => host.relationSchemas().then((read) => read.relations.map((entry) => entry.name)).catch(() => []),
    { initialValue: [] as string[] },
  );

  onMount(() => dialog.showModal());

  const flat = () => kind() === "table" || kind() === "list";

  function submit(event: Event) {
    event.preventDefault();
    const view = { kind: kind(), name: name(), folder: folder(), fields: fields(), column: column(), relation: relation() };
    const missing = missingAnswer(view);
    if (missing) return setError(missing);
    if (!editor?.view.dom.isConnected) return setError("Open a note in an editor to put the view in.");
    insertIntoEditor(editor.view, viewBlockText(view), true);
    dialog.close();
    editor.view.focus();
  }

  const text = (label: string, value: () => string, set: (value: string) => void, list?: string) => (
    <label class="definition-field">
      <span>{label}</span>
      <input aria-label={label} autocomplete="off" list={list} value={value()} onInput={(event) => { set(event.currentTarget.value); setError(""); }} />
    </label>
  );

  return (
    <dialog
      ref={dialog}
      data-layer="overlay"
      data-dialog="definition"
      aria-labelledby="insert-view-title"
      onClose={() => {
        setInsertViewOpen(false);
        if (opener?.isConnected && (document.activeElement === document.body || dialog.contains(document.activeElement))) opener.focus();
      }}
    >
      <h2 id="insert-view-title">Insert a view</h2>
      <form onSubmit={submit}>
        <label class="definition-field">
          <span>Kind</span>
          <select aria-label="Kind" value={kind()} onChange={(event) => { setKind(event.currentTarget.value as NewViewKind); setError(""); }}>
            <For each={KINDS}>{([value, label]) => <option value={value}>{label}</option>}</For>
          </select>
        </label>
        {text("Name (optional)", name, setName)}
        {text("Only notes in folder (optional)", folder, setFolder)}
        <Show when={kind() === "board"}>{text("Property for the columns", column, setColumn, "insert-view-properties")}</Show>
        <Show when={kind() === "tree" || kind() === "graph"}>{text("Relation to follow", relation, setRelation, "insert-view-relations")}</Show>
        <Show when={flat() && properties().length > 0}>
          <fieldset class="definition-match">
            <legend>Properties to show</legend>
            <For each={properties()}>
              {(property) => (
                <label class="definition-check">
                  <input
                    type="checkbox"
                    checked={fields().includes(property.key)}
                    onChange={(event) => setFields(event.currentTarget.checked
                      ? [...fields(), property.key]
                      : fields().filter((key) => key !== property.key))}
                  />
                  <span>{property.key}</span>
                </label>
              )}
            </For>
          </fieldset>
        </Show>
        <datalist id="insert-view-properties">
          <For each={properties()}>{(property) => <option value={property.key} />}</For>
        </datalist>
        <datalist id="insert-view-relations">
          <For each={relations()}>{(entry) => <option value={entry} />}</For>
        </datalist>
        <Show when={error()}><p class="definition-error" role="alert">{error()}</p></Show>
        <div class="definition-actions">
          <button type="button" onClick={() => dialog.close()}>Cancel</button>
          <button type="submit">Insert</button>
        </div>
      </form>
    </dialog>
  );
}
