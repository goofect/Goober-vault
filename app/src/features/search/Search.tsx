import { createMemo, createUniqueId, For, Show } from "solid-js";
import { openNote, runSearch, state } from "../../state/vault";
import { openFrom } from "../tabs/tabState";
import { SearchIcon } from "../icons";
import { composing } from "../../ime";
import { fileName, folderName } from "../views/viewField";
import { Marked } from "./Marked";
import { plainLine, startNear } from "./plainLine";
import "./search.css";

let timer: number | undefined;

export function SearchField() {
  const id = createUniqueId();
  function onInput(ev: InputEvent & { currentTarget: HTMLInputElement }) {
    const q = ev.currentTarget.value;
    clearTimeout(timer);
    timer = window.setTimeout(() => void runSearch(q), 80);
  }
  function onKeyDown(ev: KeyboardEvent & { currentTarget: HTMLInputElement }) {
    if (composing(ev)) return;
    if (ev.key === "Escape") {
      ev.currentTarget.value = "";
      void runSearch("");
    } else if (ev.key === "Enter" && state.hits[0]) {
      const hit = state.hits[0];
      void openFrom(ev, () => openNote(hit.path, hit.line));
    } else if (ev.key === "ArrowDown") {
      ev.preventDefault();
      ev.currentTarget.closest(".sidebar, .side-panel")?.querySelector<HTMLElement>(".result")?.focus();
    }
  }
  return (
    <div class="search">
      <label class="sidebar-label" for={id}>Search</label>
      <div class="search-box">
        <SearchIcon aria-hidden="true" />
        <input
          id={id}
          class="search-field"
          type="search"
          placeholder="Note names and text"
          spellcheck={false}
          value={state.query}
          onInput={onInput}
          onKeyDown={onKeyDown}
        />
      </div>
    </div>
  );
}

type Hit = (typeof state.hits)[number];

/** The hits of each note together, notes in the order their first hit came. */
function byNote(hits: readonly Hit[]) {
  const notes = new Map<string, { path: string; named: Hit | undefined; lines: Hit[] }>();
  for (const hit of hits) {
    let note = notes.get(hit.path);
    if (!note) notes.set(hit.path, (note = { path: hit.path, named: undefined, lines: [] }));
    if (hit.kind === "name") note.named = hit;
    else note.lines.push(hit);
  }
  return [...notes.values()];
}

export function SearchResults() {
  const words = createMemo(() => state.query.split(/[^\p{L}\p{N}]+/u).filter(Boolean));
  const notes = createMemo(() => byNote(state.hits));
  function onKeyDown(ev: KeyboardEvent) {
    const el = ev.currentTarget as HTMLElement;
    const rows = [...el.closest(".results")!.querySelectorAll<HTMLElement>(".result")];
    const at = rows.indexOf(el);
    if (ev.key === "ArrowDown") rows[at + 1]?.focus();
    else if (ev.key === "ArrowUp") (rows[at - 1] ?? el.closest(".sidebar, .side-panel")?.querySelector<HTMLElement>(".search-field"))?.focus();
    else return;
    ev.preventDefault();
  }
  const name = (path: string) => (
    <>
      <span class="result-name"><Marked text={fileName(path)} words={words()} /></span>
      <Show when={folderName(path)}>{(folder) => <span class="result-folder">{folder()}</span>}</Show>
    </>
  );
  return (
    <div class="results" role="group" aria-label="Search results">
      <p class={state.hits.length === 0 ? "empty" : "visually-hidden"} role="status">
        {state.hits.length === 0
          ? `Nothing matches “${state.query.trim()}”.`
          : `${state.hits.length} ${state.hits.length === 1 ? "result" : "results"}`}
      </p>
      <For each={notes()}>
        {(note) => (
          <div class="result-group" role="group" aria-label={note.path.replace(/\.md$/i, "")}>
            <Show when={note.named} fallback={<div class="result-note" title={note.path}>{name(note.path)}</div>}>
              <button class="result result-note" data-kind="name" title={note.path} onClick={(ev) => void openFrom(ev, () => openNote(note.path, null))} onAuxClick={(ev) => { if (ev.button === 1) void openFrom(ev, () => openNote(note.path, null)); }} onKeyDown={onKeyDown}>
                {name(note.path)}
              </button>
            </Show>
            <For each={note.lines}>
              {(hit) => (
                <button
                  class="result result-line"
                  data-kind="text"
                  title={`${hit.path}${hit.line !== null ? `:${hit.line}` : ""}\n${hit.snippet}`}
                  onClick={(ev) => void openFrom(ev, () => openNote(hit.path, hit.line))}
                  onAuxClick={(ev) => { if (ev.button === 1) void openFrom(ev, () => openNote(hit.path, hit.line)); }}
                  onKeyDown={onKeyDown}
                >
                  <span class="result-snippet"><Marked text={startNear(plainLine(hit.snippet), words()[0] ?? "", 20)} words={words()} /></span>
                  <span class="result-number">{hit.line}</span>
                </button>
              )}
            </For>
          </div>
        )}
      </For>
    </div>
  );
}
