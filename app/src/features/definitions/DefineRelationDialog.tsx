import { createEffect, createSignal, on, onCleanup, Show } from "solid-js";
import { host, type RelationDefinition, type RelationDraft } from "../../host";
import { defineRelationRequest, setDefineRelationRequest } from "./dialogState";
import { CHANGED_MESSAGE, dialogError, errorCode } from "./dialogText";
import "./definitions.css";

const EMPTY: RelationDraft = { inverse: null, symmetric: false, transitive: false, single: false };

/** The core's refusals that are about the name typed for the other note. */
const INVERSE_FAULT = /^(The name from the other note|A relation name cannot)/;

/** Asks the questions a relation definition answers, so nobody has to write the file by hand. */
export function DefineRelationDialog() {
  let dialog!: HTMLDialogElement;
  let opener: HTMLElement | null = null;
  let loadVersion = 0;
  let openedIn = 0;
  const [name, setName] = createSignal<string | null>(null);
  const [typedName, setTypedName] = createSignal("");
  const [loaded, setLoaded] = createSignal<RelationDefinition | null>(null);
  const [draft, setDraft] = createSignal<RelationDraft>(EMPTY);
  const [inverse, setInverse] = createSignal("");
  const [error, setError] = createSignal("");
  /** What the error is about: the control it describes. */
  const [fault, setFault] = createSignal<"inverse" | "save">("save");
  const describedBy = (at: "inverse" | "save") => (error() && fault() === at ? "define-relation-error" : undefined);
  const [changed, setChanged] = createSignal(false);
  const [saving, setSaving] = createSignal(false);

  const fill = (answers: RelationDraft) => {
    setDraft(answers);
    setInverse(answers.inverse ?? "");
  };

  async function load(relation: string) {
    const version = ++loadVersion;
    setName(relation);
    setError("");
    setFault("save");
    try {
      const definition = await host.relationDefinition(relation);
      if (version !== loadVersion) return;
      setLoaded(definition);
      fill(definition.draft);
      queueMicrotask(() => dialog.querySelector<HTMLInputElement>("input:not(:disabled)")?.focus());
    } catch (cause) {
      if (version === loadVersion) setError(dialogError(cause));
    }
  }

  createEffect(on(defineRelationRequest, (request) => {
    if (!request) return;
    loadVersion += 1;
    openedIn = host.vaultGeneration();
    setName(null);
    setTypedName("");
    setLoaded(null);
    fill(EMPTY);
    setError("");
    setChanged(false);
    if (!dialog.open) {
      opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
    }
    if (request.name !== null) void load(request.name);
  }));

  onCleanup(() => {
    loadVersion += 1;
  });

  const close = () => {
    if (!saving() && dialog.open) dialog.close();
  };

  async function submit(event: Event) {
    event.preventDefault();
    const relation = name();
    if (relation === null) {
      const typed = typedName().trim();
      if (typed) await load(typed);
      return;
    }
    const definition = loaded();
    if (!definition || saving()) return;
    setSaving(true);
    setError("");
    setFault("save");
    const version = loadVersion;
    try {
      await host.relationDefine(
        relation,
        { ...draft(), inverse: inverse().trim() || null },
        definition.file_hash,
        openedIn,
      );
      // A newer request owns the dialog now; this answer must not close it.
      if (version !== loadVersion) return;
      setSaving(false);
      close();
    } catch (cause) {
      if (version !== loadVersion) return;
      if (errorCode(cause) !== "stale_plan") {
        const message = dialogError(cause);
        if (inverse().trim() && INVERSE_FAULT.test(message)) setFault("inverse");
        setError(message);
      } else {
        // Keep what the person answered; the next save is checked against the file as it is now.
        try {
          const current = await host.relationDefinition(relation);
          if (version !== loadVersion) return;
          setLoaded(current);
          setChanged(true);
          setError(CHANGED_MESSAGE);
        } catch (readError) {
          if (version !== loadVersion) return;
          setLoaded(null);
          setError(dialogError(readError));
        }
      }
    } finally {
      setSaving(false);
    }
  }

  const check = (label: string, key: "symmetric" | "transitive" | "single", help?: string) => (
    <label class="definition-check">
      <input
        type="checkbox"
        aria-label={label}
        aria-describedby={help ? `define-relation-${key}-help` : undefined}
        checked={draft()[key]}
        disabled={saving()}
        onChange={(event) => {
          const value = event.currentTarget.checked;
          setDraft({ ...draft(), [key]: value });
          if (key === "symmetric" && value) setInverse("");
        }}
      />
      <span>{label}</span>
      <Show when={help}><span class="definition-help" id={`define-relation-${key}-help`}>{help}</span></Show>
    </label>
  );

  return (
    <dialog
      data-layer="overlay"
      data-dialog="definition"
      aria-labelledby="define-relation-title"
      onCancel={(event) => { if (saving()) event.preventDefault(); }}
      onClose={() => {
        const previous = opener;
        const active = document.activeElement;
        const inside = active === document.body || active === dialog || dialog.contains(active);
        opener = null;
        loadVersion += 1;
        setDefineRelationRequest(null);
        if (previous?.isConnected && inside) previous.focus();
      }}
      ref={dialog}
    >
      <h2 id="define-relation-title">Define a relation</h2>
      <form onSubmit={(event) => void submit(event)}>
        <Show
          when={name() !== null}
          fallback={
            <label class="definition-field">
              <span>Relation name</span>
              <input aria-label="Relation name" autocomplete="off" value={typedName()} onInput={(event) => setTypedName(event.currentTarget.value)} />
            </label>
          }
        >
          <p class="definition-subject">{name()}</p>
          <Show when={loaded()}>
            <label class="definition-field">
              <span>What is it called from the other note? (optional)</span>
              <input
                aria-label="What is it called from the other note? (optional)"
                autocomplete="off"
                value={inverse()}
                disabled={saving() || draft().symmetric}
                aria-invalid={!draft().symmetric && describedBy("inverse") ? true : undefined}
                aria-describedby={draft().symmetric ? "define-relation-inverse-off" : describedBy("inverse")}
                onInput={(event) => setInverse(event.currentTarget.value)}
              />
              <Show when={draft().symmetric}>
                <span id="define-relation-inverse-off">Not needed when it means the same in both directions.</span>
              </Show>
            </label>
            {check("Does it mean the same in both directions?", "symmetric")}
            {check("Does it carry on through a chain?", "transitive", "If Alpha links to Bravo and Bravo links to Charlie, Alpha also links to Charlie.")}
            {check("Can a note have only one?", "single")}
          </Show>
        </Show>
        <Show when={error()}><p class="definition-error" id="define-relation-error" role="alert">{error()}</p></Show>
        <div class="definition-actions">
          <Show when={changed() && loaded()}>
            <button type="button" disabled={saving()} onClick={() => fill(loaded()!.draft)}>Show the file's answers</button>
          </Show>
          <Show when={loaded()}>
            <button type="button" disabled={saving()} onClick={() => {
              const relation = name();
              close();
              window.dispatchEvent(new CustomEvent("relations:open", { detail: { name: relation } }));
            }}>All fields</button>
          </Show>
          <button type="button" disabled={saving()} onClick={close}>Cancel</button>
          <Show when={name() === null}><button type="submit">Continue</button></Show>
          <Show when={loaded()}><button type="submit" disabled={saving()} aria-describedby={describedBy("save")}>Save</button></Show>
        </div>
      </form>
    </dialog>
  );
}
