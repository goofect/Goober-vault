import { createUniqueId, For, Show } from "solid-js";
import { openNote, runSearch, state } from "../../state/vault";
import { SearchIcon } from "../icons";
import { composing } from "../../ime";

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
      void openNote(state.hits[0].path, state.hits[0].line);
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

export function SearchResults() {
  function onKeyDown(ev: KeyboardEvent) {
    const el = ev.currentTarget as HTMLElement;
    const sibling = (next: boolean) =>
      (next ? el.nextElementSibling : el.previousElementSibling) as HTMLElement | null;
    if (ev.key === "ArrowDown") sibling(true)?.focus();
    else if (ev.key === "ArrowUp") (sibling(false) ?? el.closest(".sidebar, .side-panel")?.querySelector<HTMLElement>(".search-field"))?.focus();
    else return;
    ev.preventDefault();
  }
  return (
    <div class="results" role="group" aria-label="Search results">
      <p class={state.hits.length === 0 ? "empty" : "visually-hidden"} role="status">
        {state.hits.length === 0
          ? `Nothing matches “${state.query.trim()}”.`
          : `${state.hits.length} ${state.hits.length === 1 ? "result" : "results"}`}
      </p>
      <For each={state.hits}>
        {(hit) => (
          <button
            class="result"
            data-kind={hit.kind}
            title={hit.kind === "text" && hit.snippet ? `${hit.path}${hit.line !== null ? `:${hit.line}` : ""}\n${hit.snippet}` : hit.path}
            onClick={() => void openNote(hit.path, hit.line)}
            onKeyDown={onKeyDown}
          >
            <span class="result-path">
              {hit.path}
              {hit.line !== null ? `:${hit.line}` : ""}
            </span>
            <Show when={hit.kind === "text"}>
              <span class="result-snippet">{hit.snippet}</span>
            </Show>
          </button>
        )}
      </For>
    </div>
  );
}
