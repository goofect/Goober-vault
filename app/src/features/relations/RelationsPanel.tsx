// Every relation of the folder, and the form that declares, changes and deletes one
// (REQ-ONT-41). Saving and deleting write only `.notes-app/predicates.json`; renaming, which
// rewrites notes, is previewed first (REQ-ONT-42).

import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { host, type RelationSchema, type RelationSchemas } from "../../host";
import { state } from "../../state/vault";
import { CHANGED_MESSAGE, dialogError, errorCode } from "../definitions/dialogText";
import { BackIcon, PlusIcon, RenameIcon, SaveViewIcon, TrashIcon, UndoIcon, WarningIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { PanelNotice } from "../states/PanelNotice";
import { parseEntry, type Entry } from "./entry";
import { RelationFields } from "./RelationFields";
import { RenameRelation } from "./RenameRelation";
import { relationToShow, showRelation } from "./state";
import "./relations.css";

/** Changes not yet saved, and the declaration they started from. */
type Draft = { base: string; entry: Entry };

/** What the form starts from. A name that is only another relation's inverse starts as that
 *  inverse, so declaring it does not cut the two apart. */
function starting(relation: RelationSchema, all: readonly RelationSchema[]): RelationSchema {
  if (relation.declared) return relation;
  const other = all.find((item) => parseEntry(item.entry).inverse === relation.name);
  return other ? { ...relation, entry: JSON.stringify({ inverse: other.name }) } : relation;
}

/** What the list says beside a name. */
function summary(relation: RelationSchema): string {
  const uses = relation.uses === 0 ? "not used" : `${relation.uses} ${relation.uses === 1 ? "use" : "uses"}`;
  if (relation.declared) return uses;
  // Another declaration names it, such as the name seen from the other note.
  if (relation.uses === 0 && relation.referenced_by.length) return `named by ${relation.referenced_by.join(", ")}`;
  return `not declared, ${uses}`;
}

export default function RelationsPanel() {
  const [list, setList] = createSignal<RelationSchemas | null>(null);
  const [drafts, setDrafts] = createStore<Record<string, Draft | undefined>>({});
  const [selected, setSelected] = createSignal<string | null>(null);
  const [added, setAdded] = createSignal("");
  const [error, setError] = createSignal("");
  const [status, setStatus] = createSignal("");
  const [confirming, setConfirming] = createSignal(false);
  const [renaming, setRenaming] = createSignal<string | null>(null);
  const [busy, setBusy] = createSignal(false);
  let generation = 0;
  let version = 0;
  let folder: unknown;

  const find = (name: string) => list()?.relations.find((relation) => relation.name === name);
  const relation = createMemo(() => {
    const name = selected();
    if (name === null) return null;
    // A name that nothing declares or writes yet is one the person is adding.
    const found = find(name) ?? { name, declared: false, entry: "{}", uses: 0, notes: 0, referenced_by: [], files: [], problems: [] };
    return starting(found, list()?.relations ?? []);
  });
  const entry = () => drafts[selected()!]?.entry ?? parseEntry(relation()!.entry);
  const dirty = (name: string) => {
    const draft = drafts[name];
    return !!draft && JSON.stringify(draft.entry) !== JSON.stringify(parseEntry(draft.base));
  };
  const others = () => (list()?.relations ?? []).map((r) => r.name).filter((name) => name !== selected());

  async function load() {
    const current = ++version;
    const opened = host.vaultGeneration();
    try {
      const next = await host.relationSchemas();
      if (current !== version) return;
      generation = opened;
      setList(next);
    } catch (cause) {
      if (current === version) setError(dialogError(cause));
    }
  }

  const open = (name: string | null) => {
    setSelected(name);
    setError("");
    setStatus("");
    setConfirming(false);
    setRenaming(null);
  };

  createEffect(on(() => [state.vaultKey, state.info !== null, state.indexVersion] as const, ([key, ready]) => {
    if (key !== folder) {
      folder = key;
      version += 1;
      setList(null);
      setDrafts(reconcile({}));
      open(null);
    }
    if (ready) void load();
  }));

  createEffect(on(relationToShow, (name) => {
    if (name === null) return;
    open(name);
    showRelation(null);
  }));

  onCleanup(() => {
    version += 1;
  });

  const change = (next: Entry) => {
    const name = selected()!;
    const base = drafts[name]?.base ?? relation()!.entry;
    setStatus("");
    setDrafts(name, reconcile({ base, entry: next }));
  };

  async function write(action: () => Promise<RelationSchemas>, done: () => void) {
    if (busy()) return;
    setBusy(true);
    setError("");
    setStatus("");
    const current = ++version;
    try {
      const next = await action();
      if (current !== version) return;
      setList(next);
      done();
    } catch (cause) {
      if (current !== version) return;
      if (errorCode(cause) === "stale_plan") {
        await load();
        setError(CHANGED_MESSAGE);
      } else {
        setError(dialogError(cause));
      }
    } finally {
      setBusy(false);
    }
  }

  const locked = () => busy() || state.readOnly || !list() || !!list()!.unreadable;

  function save(event: Event) {
    event.preventDefault();
    if (locked()) return;
    const name = selected()!;
    const current = relation()!;
    const draft = drafts[name];
    // Someone else changed this declaration while it was being edited: say so before replacing it.
    if (draft && draft.base !== current.entry) {
      setDrafts(name, "base", current.entry);
      setError(CHANGED_MESSAGE);
      return;
    }
    const text = JSON.stringify(entry());
    void write(
      () => host.relationSchemaSave(name, text, list()!.file_hash, generation),
      () => {
        setDrafts(name, undefined);
        setStatus("Saved.");
      },
    );
  }

  function remove() {
    const name = selected()!;
    // Read before the write: afterwards a relation that no note writes is not listed at all.
    const written = relation()!.uses;
    void write(
      () => host.relationSchemaDelete(name, list()!.file_hash, generation),
      () => {
        setDrafts(name, undefined);
        open(null);
        setStatus(written ? `Deleted ${name}. Notes that write it still link.` : `Deleted ${name}.`);
      },
    );
  }

  function renamed(to: string, message: string) {
    setDrafts(renaming()!, undefined);
    open(to);
    setStatus(message);
    void load();
  }

  const add = (event: Event) => {
    event.preventDefault();
    const name = added().trim();
    if (!name) return;
    setAdded("");
    open(name);
  };

  return (
    <section class="side-panel relations-panel" data-side-panel="relations" aria-label="Relations">
      <Show when={state.info} fallback={<PanelNotice kind="empty" class="empty" text="No folder open." />}>
        <Show when={list()?.unreadable}>{(reason) => <p class="relation-error" role="alert">{reason()}</p>}</Show>
        <Show when={renaming()}>
          {(from) => <RenameRelation from={from()} generation={generation} back={() => setRenaming(null)} done={renamed} />}
        </Show>
        <Show
          when={!renaming() && relation()}
          fallback={
            <Show when={!renaming()}>
            <div class="relation-scroll">
              <form class="relation-add" onSubmit={add}>
                <label class="relation-field">
                  <span>New relation</span>
                  <input autocomplete="off" value={added()} onInput={(e) => setAdded(e.currentTarget.value)} />
                </label>
                <IconButton label="Add relation" icon={PlusIcon} press={() => undefined} type="submit" />
              </form>
              <Show when={error()}><p class="relation-error" role="alert">{error()}</p></Show>
              <p class="relation-status" role="status">{status()}</p>
              <Show when={list() && list()!.relations.length === 0}>
                <PanelNotice kind="empty" class="empty" text="No relations yet. Write [[name:: Note]] in a note, or add one here." />
              </Show>
              <ul class="relation-list" aria-label="Relations">
                <For each={list()?.relations}>{(item) => (
                  <li>
                    <button type="button" onClick={() => open(item.name)}>
                      <span class="relation-name">{item.name}</span>
                      <Show when={item.problems.length}>
                        <span class="relation-warning" role="img" aria-label="has problems"><WarningIcon aria-hidden="true" /></span>
                      </Show>
                      <span class="relation-meta">
                        {dirty(item.name) ? "unsaved, " : ""}{summary(item)}
                      </span>
                    </button>
                  </li>
                )}</For>
              </ul>
            </div>
            </Show>
          }
        >
          {(current) => (
            <form class="relation-form" aria-label={`Relation ${current().name}`} onSubmit={save}>
              <header class="relation-head">
                <IconButton label="All relations" icon={BackIcon} press={() => open(null)} />
                <h3>{current().name}</h3>
                <Show when={dirty(current().name)}>
                  <IconButton label="Undo changes" icon={UndoIcon} disabled={busy()} press={() => { setDrafts(current().name, undefined); setError(""); }} />
                </Show>
                <IconButton label="Save" icon={SaveViewIcon} type="submit" disabled={locked()} press={() => undefined} />
                <Show when={find(current().name) && !state.readOnly}>
                  <IconButton
                    label={`Rename the relation ${current().name}`}
                    icon={RenameIcon}
                    disabled={busy() || dirty(current().name)}
                    press={() => setRenaming(current().name)}
                  />
                </Show>
                <Show when={current().declared && !state.readOnly}>
                  <IconButton label={`Delete the relation ${current().name}`} icon={TrashIcon} press={() => setConfirming(true)} />
                </Show>
              </header>
              {/* Above the fields: a panel's own buttons sit over its bottom corner. */}
              <Show when={error()}><p class="relation-error" role="alert">{error()}</p></Show>
              <p class="relation-status" role="status">{status()}</p>
              <div class="relation-scroll">
                <p class="relation-meta">
                  {current().declared ? "" : "Not declared yet. Saving declares it. "}
                  {current().uses
                    ? `Written ${current().uses === 1 ? "once" : `${current().uses} times`} in ${current().notes === 1 ? "1 note" : `${current().notes} notes`}.`
                    : "No note writes it."}
                </p>
                <Show when={confirming()}>
                  <div class="relation-confirm" role="group" aria-label="Confirm delete">
                    <p>Delete the declaration of {current().name}? Notes are not changed.</p>
                    <Show when={current().referenced_by.length}>
                      <p>It is also removed from: {current().referenced_by.join(", ")}.</p>
                    </Show>
                    <Show when={current().files.length}>
                      <p>These files name it and are not changed: {current().files.join(", ")}.</p>
                    </Show>
                    <div class="relation-actions">
                      <button type="button" ref={(el) => queueMicrotask(() => el.focus())} onClick={() => setConfirming(false)}>Keep it</button>
                      <button type="button" class="relation-danger" disabled={busy()} onClick={remove}>Delete</button>
                    </div>
                  </div>
                </Show>
                <Show when={current().problems.length}>
                  <ul class="relation-problems" aria-label="Problems">
                    <For each={current().problems}>{(problem) => <li>{problem}</li>}</For>
                  </ul>
                </Show>
                <fieldset class="relation-fields" disabled={state.readOnly || !!list()?.unreadable}>
                  <RelationFields entry={entry()} relations={others()} types={list()?.schema_ids ?? []} change={change} />
                </fieldset>
              </div>
            </form>
          )}
        </Show>
      </Show>
    </section>
  );
}
