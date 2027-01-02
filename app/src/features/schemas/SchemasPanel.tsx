// Every schema of the folder, and the form that adds, changes and deletes one (REQ-PRP-24). A
// save writes one file in `.notes-app/schemas`; notes are never changed.

import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js";
import { host, type SchemaFile } from "../../host";
import { state } from "../../state/vault";
import { CHANGED_MESSAGE, dialogError, errorCode } from "../definitions/dialogText";
import { TYPE_NAME, TYPE_NAME_FAULT, typeId } from "../definitions/typeNames";
import { BackIcon, PlusIcon, SaveViewIcon, TrashIcon, UndoIcon, WarningIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { PanelNotice } from "../states/PanelNotice";
import { choices, field, fields, fieldType, newSchema, parseSchema, schemaText } from "./schema";
import { SchemaFields } from "./SchemaFields";
import { drafts, keepDraftsFor, setDrafts } from "./state";
import "../relations/relations.css";
import "./schemas.css";

const count = (notes: number) => `${notes} ${notes === 1 ? "note" : "notes"}`;

export default function SchemasPanel() {
  const [list, setList] = createSignal<SchemaFile[] | null>(null);
  const [selected, setSelected] = createSignal<string | null>(null);
  const [added, setAdded] = createSignal("");
  const [error, setError] = createSignal("");
  const [status, setStatus] = createSignal("");
  const [confirming, setConfirming] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  let generation = 0;
  let version = 0;
  let folder: unknown;

  const find = (file: string) => list()?.find((item) => item.file === file);
  const current = createMemo((): (Omit<SchemaFile, "hash"> & { hash: string | null }) | null => {
    const file = selected();
    if (file === null) return null;
    const id = file.replace(/\.schema\.json$/, "");
    return find(file) ?? { file, id, text: newSchema(id), hash: null, notes: 0, files: [], problems: [] };
  });
  const text = () => drafts[selected()!]?.text ?? current()!.text;
  const schema = createMemo(() => (current() ? parseSchema(text()) : null));
  const dirty = (file: string) => {
    const draft = drafts[file];
    const saved = find(file)?.text;
    if (!draft || saved === undefined) return !!draft;
    const [now, before] = [parseSchema(draft.text), parseSchema(saved)];
    // How a file is spaced is not a change, and only the form respaces it.
    return now && before ? JSON.stringify(now) !== JSON.stringify(before) : draft.text !== saved;
  };

  async function load() {
    const request = ++version;
    const opened = host.vaultGeneration();
    try {
      const next = await host.schemaFiles();
      if (request !== version) return;
      generation = opened;
      setList(next);
    } catch (cause) {
      if (request === version) setError(dialogError(cause));
    }
  }

  const open = (file: string | null) => {
    setSelected(file);
    setError("");
    setStatus("");
    setConfirming(false);
  };

  createEffect(on(() => [state.vaultKey, state.info !== null, state.indexVersion] as const, ([key, ready]) => {
    if (key !== folder) {
      folder = key;
      version += 1;
      setList(null);
      keepDraftsFor(key);
      open(null);
    }
    if (ready) void load();
  }));

  onCleanup(() => {
    version += 1;
  });

  const change = (next: string) => {
    const file = selected()!;
    setStatus("");
    setDrafts(file, { base: drafts[file] ? drafts[file]!.base : current()!.hash, text: next });
  };

  async function write(action: () => Promise<SchemaFile[]>, done: () => void) {
    if (busy()) return;
    setBusy(true);
    setError("");
    setStatus("");
    const request = ++version;
    try {
      const next = await action();
      if (request !== version) return;
      setList(next);
      done();
    } catch (cause) {
      if (request !== version) return;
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

  const locked = () => busy() || state.readOnly || !list();

  function save(event: Event) {
    event.preventDefault();
    if (locked()) return;
    const file = selected()!;
    const { hash } = current()!;
    const draft = drafts[file];
    // Someone else changed this file while it was being edited: say so before replacing it.
    if (draft && draft.base !== hash) {
      setDrafts(file, "base", hash);
      setError(CHANGED_MESSAGE);
      return;
    }
    const parsed = schema();
    const empty = parsed && fields(parsed).find((key) => fieldType(field(parsed, key)) === "enum" && !choices(field(parsed, key)).length);
    if (empty) {
      setError(`Add a choice to ${empty}, or give it another type.`);
      return;
    }
    void write(() => host.schemaFileSave(file, text(), hash, generation), () => {
      setDrafts(file, undefined);
      setStatus("Saved.");
    });
  }

  function remove() {
    const { file, id, hash } = current()!;
    void write(() => host.schemaFileDelete(file, hash!, generation), () => {
      setDrafts(file, undefined);
      open(null);
      setStatus(`Deleted ${id}. Its notes are as they were.`);
    });
  }

  const add = (event: Event) => {
    event.preventDefault();
    const id = typeId(added());
    if (!id) return;
    if (!TYPE_NAME.test(id)) {
      setError(TYPE_NAME_FAULT);
      return;
    }
    setAdded("");
    open(list()?.find((item) => item.id === id)?.file ?? `${id}.schema.json`);
  };

  return (
    <section class="side-panel relations-panel" aria-label="Schemas">
      <Show when={state.info} fallback={<PanelNotice kind="empty" class="empty" text="No folder open." />}>
        <Show
          when={current()}
          fallback={
            <div class="relation-scroll">
              <form class="relation-add" onSubmit={add}>
                <label class="relation-field">
                  <span>New schema</span>
                  <input autocomplete="off" value={added()} onInput={(event) => { setAdded(event.currentTarget.value); setError(""); }} />
                </label>
                <IconButton label="Add schema" icon={PlusIcon} press={() => undefined} type="submit" />
              </form>
              <Show when={error()}><p class="relation-error" role="alert">{error()}</p></Show>
              <p class="relation-status" role="status">{status()}</p>
              <Show when={list()?.length === 0}>
                <PanelNotice kind="empty" class="empty" text="No schemas yet. Add one here, or choose Make a type from this note in a note's menu." />
              </Show>
              <ul class="relation-list" aria-label="Schemas">
                <For each={list()}>{(item) => (
                  <li>
                    <button type="button" onClick={() => open(item.file)}>
                      <span class="relation-name">{item.id}</span>
                      <Show when={item.problems.length}>
                        <span class="relation-warning" role="img" aria-label="has problems"><WarningIcon aria-hidden="true" /></span>
                      </Show>
                      <span class="relation-meta">{dirty(item.file) ? "unsaved, " : ""}{count(item.notes)}</span>
                    </button>
                  </li>
                )}</For>
              </ul>
            </div>
          }
        >
          {(item) => (
            <form class="relation-form" aria-label={`Schema ${item().id}`} onSubmit={save}>
              <header class="relation-head">
                <IconButton label="All schemas" icon={BackIcon} press={() => open(null)} />
                <h3>{item().id}</h3>
                <Show when={dirty(item().file)}>
                  <IconButton label="Undo changes" icon={UndoIcon} disabled={busy()} press={() => { setDrafts(item().file, undefined); setError(""); }} />
                </Show>
                <IconButton label="Save" icon={SaveViewIcon} type="submit" disabled={locked()} press={() => undefined} />
                <Show when={item().hash && !state.readOnly}>
                  <IconButton label={`Delete the schema ${item().id}`} icon={TrashIcon} press={() => setConfirming(true)} />
                </Show>
              </header>
              <Show when={error()}><p class="relation-error" role="alert">{error()}</p></Show>
              <p class="relation-status" role="status">{status()}</p>
              <div class="relation-scroll">
                <p class="relation-meta">{item().hash ? `For ${count(item().notes)} now.` : "Not saved yet."}</p>
                <Show when={confirming()}>
                  <div class="relation-confirm" role="group" aria-label="Confirm delete">
                    <p>Delete the schema {item().id}? Its notes keep everything they hold.</p>
                    <Show when={item().files.length}>
                      <p>These files name it and are not changed: {item().files.join(", ")}.</p>
                    </Show>
                    <div class="relation-actions">
                      <button type="button" ref={(el) => queueMicrotask(() => el.focus())} onClick={() => setConfirming(false)}>Keep it</button>
                      <button type="button" class="relation-danger" disabled={busy()} onClick={remove}>Delete</button>
                    </div>
                  </div>
                </Show>
                <Show when={item().problems.length}>
                  <ul class="relation-problems" aria-label="Problems">
                    <For each={item().problems}>{(problem) => <li>{problem}</li>}</For>
                  </ul>
                </Show>
                <fieldset class="relation-fields" disabled={state.readOnly}>
                  <Show when={schema()} fallback={<p class="relation-error">The file is not a JSON object, so only its text can be changed.</p>}>
                    {(parsed) => (
                      <SchemaFields
                        schema={parsed()}
                        schemas={(list() ?? []).map((other) => other.id).filter((id) => id !== item().id)}
                        change={(next) => change(schemaText(next))}
                      />
                    )}
                  </Show>
                  <details class="relation-group" open={!schema()}>
                    <summary>The file itself</summary>
                    <label class="relation-field">
                      <span>.notes-app/schemas/{item().file}</span>
                      <textarea class="schema-source" rows="16" spellcheck={false} value={text()} onInput={(event) => change(event.currentTarget.value)} />
                    </label>
                  </details>
                </fieldset>
              </div>
            </form>
          )}
        </Show>
      </Show>
    </section>
  );
}
