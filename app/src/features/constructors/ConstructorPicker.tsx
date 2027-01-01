import { createEffect, createSignal, For, onCleanup, Show } from "solid-js";
import { errorText, host } from "../../host";
import { request, setRequest } from "./pickerState";
import "./constructors.css";

let nextPickerId = 0;

export function ConstructorPicker() {
  let dialog!: HTMLDialogElement;
  let opener: HTMLElement | null = null;
  let loadVersion = 0;
  const pickerId = `constructor-picker-${++nextPickerId}`;
  /** The types with a constructor, once they are read. */
  const [schemaIds, setSchemaIds] = createSignal<string[] | null>(null);
  const [selectedSchemaId, setSelectedSchemaId] = createSignal<string | null>(null);
  const [title, setTitle] = createSignal("");
  const [loading, setLoading] = createSignal(false);
  const [creating, setCreating] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const plainNote = () => request()?.onCreatePlainNote;
  /** No type is chosen, and the note can be made without one. */
  const plain = () => !selectedSchemaId() && !!plainNote();

  onCleanup(() => {
    loadVersion += 1;
    if (dialog.open) dialog.close();
    setRequest(null);
  });

  createEffect(() => {
    const current = request();
    if (!current) return;

    const version = ++loadVersion;
    setSchemaIds(null);
    setSelectedSchemaId(null);
    setTitle(current.title);
    setError(null);
    setLoading(true);
    if (!dialog.open) {
      opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
    }

    void host.constructorSelection(current.schemaHints).then((result) => {
      if (version !== loadVersion) return;
      const schemaIds = current.schemaId
        ? result.schema_ids.filter((schemaId) => schemaId === current.schemaId)
        : result.schema_ids;
      const selectedSchemaId = current.schemaId
        ? schemaIds[0] ?? null
        : result.selected_schema_id && schemaIds.includes(result.selected_schema_id)
          ? result.selected_schema_id
          : schemaIds.length === 1 ? schemaIds[0]! : null;
      if (current.schemaId && !schemaIds.length) {
        setError(`No constructor is declared for “${current.schemaId}”.`);
      }
      setSchemaIds(schemaIds);
      setSelectedSchemaId(selectedSchemaId);
      setLoading(false);
      queueMicrotask(() => {
        if (version !== loadVersion || !dialog.open) return;
        const first = schemaIds.length ? (selectedSchemaId ? "input" : "select") : "button";
        dialog.querySelector<HTMLElement>(first)?.focus();
      });
    }).catch((cause: unknown) => {
      if (version !== loadVersion) return;
      setError(`Constructors could not be loaded: ${errorText(cause)}`);
      setLoading(false);
    });
  });

  const close = () => {
    if (creating()) return;
    loadVersion += 1;
    if (dialog.open) dialog.close();
    else setRequest(null);
  };

  const create = async (event: SubmitEvent) => {
    event.preventDefault();
    const schemaId = selectedSchemaId();
    const current = request();
    const make = schemaId && current?.onCreate && title().trim()
      ? () => current.onCreate!(schemaId, title().trim())
      : plain() ? current!.onCreatePlainNote! : undefined;
    if (!make) return;
    setCreating(true);
    setError(null);
    try {
      await make();
      if (request() === current) {
        loadVersion += 1;
        if (dialog.open) dialog.close();
        else setRequest(null);
      }
    } catch (cause) {
      if (request() === current) setError(`The note could not be created: ${errorText(cause)}`);
    } finally {
      setCreating(false);
    }
  };

  return (
    <dialog
      data-layer="overlay"
      data-dialog="constructor"
      aria-labelledby="constructor-picker-title"
      onCancel={(event) => { if (creating()) event.preventDefault(); }}
      onClose={() => {
        const activeElement = document.activeElement;
        const previous = opener;
        opener = null;
        loadVersion += 1;
        setRequest(null);
        setSchemaIds(null);
        setSelectedSchemaId(null);
        setTitle("");
        setLoading(false);
        if (previous?.isConnected && (activeElement === dialog || dialog.contains(activeElement))) {
          previous.focus();
        }
      }}
      ref={dialog}
    >
      <h2 id="constructor-picker-title">Create a note</h2>
      <form onSubmit={create} aria-busy={creating()}>
        <Show when={loading()}><p role="status">Loading constructors…</p></Show>
        <Show when={creating()}><p role="status">Creating note…</p></Show>
        <Show when={error()}>{(message) => <p class="constructor-picker-error" role="alert">{message()}</p>}</Show>
        <Show when={!loading() && !error() && schemaIds()?.length === 0}>
          <p role="status">
            No constructor schemas are declared.
            {/* A link to a missing note: say what will be made before it is. */}
            <Show when={plainNote() && title().trim()}> “{title().trim()}” will be a plain note.</Show>
          </p>
        </Show>
        <Show when={!loading() && !error() && !!schemaIds()?.length}>
          <label class="constructor-picker-label" for={`${pickerId}-title`}>Title</label>
          <input
            id={`${pickerId}-title`}
            class="constructor-picker-title"
            data-constructor-title
            value={plain() ? request()?.title ?? "" : title()}
            required
            disabled={creating() || plain()}
            autocomplete="off"
            onInput={(event) => setTitle(event.currentTarget.value)}
          />
          <label class="constructor-picker-label" for={`${pickerId}-schema`}>Schema</label>
          <select
            id={`${pickerId}-schema`}
            class="constructor-picker-title"
            value={selectedSchemaId() ?? ""}
            disabled={creating()}
            onChange={(event) => setSelectedSchemaId(event.currentTarget.value || null)}
          >
            {/* A link names its note, so that note can be made without a type. */}
            <Show when={plainNote() || !selectedSchemaId()}>
              <option value="">{plainNote() ? "None (plain note)" : "Choose…"}</option>
            </Show>
            <For each={schemaIds()}>{(schemaId) => <option value={schemaId}>{schemaId}</option>}</For>
          </select>
        </Show>
        <div class="constructor-picker-actions">
          <button type="button" onClick={close} disabled={creating()}>Cancel</button>
          <Show when={!loading() && !error() && !!schemaIds()?.length}>
            <button
              type="submit"
              data-constructor-create
              disabled={creating() || !plain() && (!selectedSchemaId() || !title().trim() || !request()?.onCreate)}
            >
              Create note
            </button>
          </Show>
          <Show when={!loading() && !error() && !schemaIds()?.length && plainNote()}>
            <button type="submit" data-create-plain-note disabled={creating()}>
              Create plain note
            </button>
          </Show>
        </div>
      </form>
    </dialog>
  );
}
