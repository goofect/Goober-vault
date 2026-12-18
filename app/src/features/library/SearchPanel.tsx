// Search across the library (W8 L1): keyword search over titles, aliases, leads and
// text, narrowed to one work or one category when asked.

import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { libraryApi } from "../../host/api/library";
import { errorText } from "../../host";
import type { LibraryHit, WorkInfo } from "../../host";
import { openReference } from "./state";
import { refHref } from "./refs";
import { REASON_LABELS } from "./ReferencePanel";

const DEBOUNCE_MS = 200;

export function SearchPanel() {
  const [query, setQuery] = createSignal("");
  const [work, setWork] = createSignal("");
  const [category, setCategory] = createSignal("");
  const [works, setWorks] = createSignal<WorkInfo[]>([]);
  const [hits, setHits] = createSignal<LibraryHit[]>([]);
  const [indexing, setIndexing] = createSignal<string[]>([]);
  const [error, setError] = createSignal<string | null>(null);
  let input!: HTMLInputElement;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let asked = 0;

  onMount(() => {
    input.focus();
    libraryApi.libraryList().then((list) => setWorks(list.filter((item) => item.enabled)), (e) => setError(errorText(e)));
  });
  onCleanup(() => clearTimeout(timer));

  async function run() {
    const text = query().trim();
    const mine = ++asked;
    if (!text) {
      setHits([]);
      setIndexing([]);
      return;
    }
    try {
      const result = await libraryApi.librarySearch({
        query: text,
        works: work() ? [work()] : [],
        category: category().trim() || undefined,
        limit: 50,
      });
      if (mine !== asked) return;
      setHits(result.hits);
      setIndexing(result.indexing);
      setError(null);
    } catch (e) {
      if (mine === asked) setError(errorText(e));
    }
  }

  function schedule() {
    clearTimeout(timer);
    timer = setTimeout(() => void run(), DEBOUNCE_MS);
  }

  const workName = (id: string) => works().find((item) => item.id === id)?.name ?? id;

  return (
    <section class="library-search" aria-label="Search the library">
      <input
        ref={input}
        type="search"
        class="library-search-input"
        placeholder="Search encyclopedias"
        aria-label="Search encyclopedias"
        value={query()}
        onInput={(event) => {
          setQuery(event.currentTarget.value);
          schedule();
        }}
      />
      <div class="library-toolbar">
        <label>
          <span class="library-label">Work</span>
          <select value={work()} onChange={(event) => { setWork(event.currentTarget.value); schedule(); }}>
            <option value="">Every work</option>
            <For each={works()}>{(item) => <option value={item.id}>{item.name}</option>}</For>
          </select>
        </label>
        <label>
          <span class="library-label">Category</span>
          <input type="text" value={category()} onInput={(event) => { setCategory(event.currentTarget.value); schedule(); }} />
        </label>
      </div>
      <Show when={error()}>{(message) => <p class="library-error" role="alert">{message()}</p>}</Show>
      <Show when={indexing().length > 0}>
        <p class="library-note">Still indexing {indexing().map(workName).join(", ")}, so more results may appear.</p>
      </Show>
      <Show when={query().trim() && hits().length === 0 && !error()}>
        <p class="library-empty">No articles match.</p>
      </Show>
      <ol class="library-hits">
        <For each={hits()}>
          {(hit) => (
            <li class="library-hit">
              <button type="button" class="library-hit-open" onClick={() => openReference(refHref(hit.work_id, hit.article_id))}>
                <span class="library-hit-title">{hit.title}</span>
                <span class="library-work">{hit.work_name}</span>
              </button>
              <p class="library-snippet">
                <For each={hit.snippet}>{(part) => (part.hit ? <mark>{part.text}</mark> : part.text)}</For>
              </p>
              <ul class="library-reasons" aria-label="Why this matched">
                <For each={hit.reasons}>{(reason) => <li class="library-reason">{REASON_LABELS[reason]}</li>}</For>
              </ul>
            </li>
          )}
        </For>
      </ol>
    </section>
  );
}
