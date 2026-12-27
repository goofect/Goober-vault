import { createEffect, createSignal, For, on, onCleanup, Show } from "solid-js";
import { host, type ConceptCheck, type ConceptQuery, type ExistingConcept } from "../../host";
import { conceptsApi } from "../../host/api/concepts";
import { newConceptRequest, setNewConceptRequest } from "./dialogState";
import { dialogError } from "./dialogText";
import "./definitions.css";

const NEW = "";

/** Makes a concept from a name typed in a link, or picks the one that already has it. */
export function NewConceptDialog() {
  let dialog!: HTMLDialogElement;
  let opener: HTMLElement | null = null;
  let opening = 0;
  let asking = 0;
  let openedIn = 0;
  const [name, setName] = createSignal("");
  /** The chosen scheme, or `NEW` for one to make. Null until the vault's schemes are known. */
  const [scheme, setScheme] = createSignal<string | null>(null);
  const [title, setTitle] = createSignal("");
  /** Set only once the person types their own. */
  const [typedSchemeId, setTypedSchemeId] = createSignal<string | null>(null);
  const [typedId, setTypedId] = createSignal<string | null>(null);
  const [note, setNote] = createSignal("");
  const [found, setFound] = createSignal<ConceptCheck | null>(null);
  const [error, setError] = createSignal("");
  const [saving, setSaving] = createSignal(false);

  const query = (): ConceptQuery => ({
    name: name().trim(),
    scheme: scheme() || null,
    new_scheme: scheme() === NEW ? title().trim() : null,
    id: typedId(),
  });

  /** Asks the core what the concept would be. Only the latest answer counts. */
  async function check(): Promise<ConceptCheck | null> {
    const ticket = ++asking;
    try {
      const answer = await conceptsApi.check(query());
      if (ticket !== asking) return null;
      setFound(answer);
      setError("");
      return answer;
    } catch (cause) {
      if (ticket === asking) {
        setFound(null);
        setError(dialogError(cause));
      }
      return null;
    }
  }

  async function begin() {
    const version = opening;
    const first = await check();
    if (!first || version !== opening) return;
    setScheme(first.schemes[0]?.id ?? NEW);
    await check();
    if (version === opening) queueMicrotask(() => dialog.querySelector<HTMLInputElement>("input")?.select());
  }

  createEffect(on(newConceptRequest, (request) => {
    if (!request) return;
    opening += 1;
    openedIn = host.vaultGeneration();
    setName(request.name);
    setScheme(null);
    setTitle("");
    setTypedSchemeId(null);
    setTypedId(null);
    setNote("");
    setFound(null);
    setError("");
    setSaving(false);
    if (!dialog.open) {
      opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
    }
    void begin();
  }));

  onCleanup(() => {
    opening += 1;
    asking += 1;
  });

  const close = () => {
    if (dialog.open) dialog.close();
  };

  /** Hands the link back to the editor, after the dialog has let go of the focus. */
  const finish = (inner: string) => {
    const done = newConceptRequest()?.done;
    close();
    done?.(inner);
  };

  const use = (concept: ExistingConcept) => finish(`${scheme()}:${concept.id}|${concept.shown}`);

  const schemeId = () => typedSchemeId() ?? found()?.scheme_id ?? "";

  async function submit(event: Event) {
    event.preventDefault();
    const chosen = scheme();
    if (chosen === null || saving()) return;
    if (chosen === NEW && !title().trim()) {
      setError("Give the new scheme a title.");
      return;
    }
    setSaving(true);
    const version = opening;
    try {
      // The answer on screen may predate the last keystroke.
      const now = await check();
      if (!now || version !== opening) return;
      const target = await conceptsApi.add({
        name: name().trim(),
        scheme: chosen === NEW ? typedSchemeId() ?? now.scheme_id : chosen,
        new_scheme: chosen === NEW ? title().trim() : null,
        id: now.free_id,
        scope_note: note().trim() || null,
        expected_hash: chosen === NEW ? null : now.file_hash,
      }, openedIn);
      if (version !== opening) return;
      finish(`${target}|${name().trim()}`);
    } catch (cause) {
      if (version === opening) setError(dialogError(cause));
    } finally {
      if (version === opening) setSaving(false);
    }
  }

  const retype = (set: (value: string) => void) => (event: { currentTarget: HTMLInputElement | HTMLSelectElement }) => {
    set(event.currentTarget.value);
    void check();
  };

  return (
    <dialog
      data-layer="overlay"
      class="command-palette definition-dialog"
      aria-labelledby="new-concept-title"
      onCancel={(event) => { if (saving()) event.preventDefault(); }}
      onClose={() => {
        const previous = opener;
        const active = document.activeElement;
        const inside = active === document.body || active === dialog || dialog.contains(active);
        opener = null;
        opening += 1;
        asking += 1;
        setNewConceptRequest(null);
        if (previous?.isConnected && inside) previous.focus();
      }}
      ref={dialog}
    >
      <h2 id="new-concept-title">New concept</h2>
      <form onSubmit={(event) => void submit(event)}>
        <label class="definition-field">
          <span>Name</span>
          <input aria-label="Name" autocomplete="off" value={name()} disabled={saving()} onInput={retype(setName)} />
        </label>
        <Show when={scheme() !== null}>
          <Show when={found()?.schemes.length}>
            <label class="definition-field">
              <span>Scheme</span>
              <select
                aria-label="Scheme"
                disabled={saving()}
                onChange={retype((value) => {
                  setScheme(value);
                  setTypedId(null);
                })}
              >
                <For each={found()?.schemes}>{(option) => <option value={option.id} selected={scheme() === option.id}>{option.title}</option>}</For>
                <option value={NEW} selected={scheme() === NEW}>New scheme…</option>
              </select>
            </label>
          </Show>
          <Show when={scheme() === NEW}>
            <label class="definition-field">
              <span>Scheme title</span>
              <input aria-label="Scheme title" autocomplete="off" value={title()} disabled={saving()} onInput={retype(setTitle)} />
            </label>
            <label class="definition-field">
              <span>Scheme ID</span>
              <input aria-label="Scheme ID" autocomplete="off" value={schemeId()} disabled={saving()} onInput={(event) => setTypedSchemeId(event.currentTarget.value)} />
            </label>
          </Show>
        </Show>
        <label class="definition-field">
          <span>ID</span>
          <input aria-label="ID" autocomplete="off" value={typedId() ?? found()?.id ?? ""} disabled={saving()} onInput={retype(setTypedId)} />
        </label>
        <label class="definition-field">
          <span>Scope note (optional)</span>
          <input aria-label="Scope note" autocomplete="off" value={note()} disabled={saving()} onInput={(event) => setNote(event.currentTarget.value)} />
        </label>

        <Show when={found()?.matches.length}>
          <p>This scheme already has:</p>
          <ul class="definition-fields" aria-label="Concepts already there">
            <For each={found()?.matches}>{(concept) => (
              <li>
                <span class="definition-key">{concept.label}</span>
                <span class="definition-help">{[concept.id, concept.scope_note].filter(Boolean).join(" \u00b7 ")}</span>
                <Show when={concept.active}>
                  <button type="button" disabled={saving()} onClick={() => use(concept)}>Use this one</button>
                </Show>
              </li>
            )}</For>
          </ul>
        </Show>
        <Show when={found() && found()!.free_id !== found()!.id}>
          <p class="definition-help">A new one is saved with the ID {found()!.free_id}.</p>
        </Show>
        <Show when={error()}><p class="definition-error" role="alert">{error()}</p></Show>
        <div class="definition-actions">
          <button type="button" disabled={saving()} onClick={close}>Cancel</button>
          <button type="submit" disabled={saving() || scheme() === null}>
            {found()?.matches.length ? "Make a separate one" : "Add concept"}
          </button>
        </div>
      </form>
    </dialog>
  );
}
