// The Reference panel (W8 L2): articles from the library that fit the note being
// written. It follows the focused note editor, asks again when the text, cursor or
// selection changes, and drops answers that arrive after a newer question.

import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import type { Text } from "@codemirror/state";
import { libraryApi } from "../../host/api/library";
import { errorText } from "../../host";
import type { ContextMode, LibraryHit, MatchReason, SuggestionGroup } from "../../host";
import { currentNoteEditor, editorContext, insertIntoEditor, stopTrackingEditorFocus, trackEditorFocus } from "./editorBridge";
import { openReference } from "./state";
import { refHref } from "./refs";

const POLL_MS = 700;

export const REASON_LABELS: Record<MatchReason, string> = {
  pinned: "Pinned",
  title_match: "Title in note",
  alias_match: "Alias in note",
  keyword_match: "Shared words",
  linked_from_top_result: "Linked from a top result",
};

const MODE_LABELS: Record<ContextMode, string> = {
  follow_cursor: "Near the cursor",
  whole_note: "Whole note",
  selection: "Selection",
};

export function ReferencePanel() {
  const [mode, setMode] = createSignal<ContextMode>("follow_cursor");
  const [paused, setPaused] = createSignal(false);
  const [groups, setGroups] = createSignal<SuggestionGroup[]>([]);
  const [notePath, setNotePath] = createSignal<string | null>(null);
  const [error, setError] = createSignal<string | null>(null);
  const [busy, setBusy] = createSignal(false);

  let revision = 0;
  let asked: { path: string; doc: Text; line: number; selection: string; mode: ContextMode } | null = null;

  async function ask(force = false) {
    if (paused()) return;
    const editor = currentNoteEditor();
    if (!editor) {
      asked = null;
      setNotePath(null);
      setGroups([]);
      return;
    }
    const context = editorContext(editor.view);
    const next = { path: editor.path, doc: context.doc, line: context.cursorLine, selection: context.selection, mode: mode() };
    const lineMatters = next.mode === "follow_cursor";
    const same = asked
      && asked.path === next.path
      && asked.doc === next.doc
      && asked.mode === next.mode
      && (!lineMatters || asked.line === next.line)
      && (next.mode !== "selection" || asked.selection === next.selection);
    if (same && !force) return;
    asked = next;
    const mine = ++revision;
    setNotePath(editor.path);
    setBusy(true);
    try {
      const result = await libraryApi.librarySuggest({
        revision: mine,
        path: editor.path,
        text: next.doc.toString(),
        mode: next.mode,
        cursor_line: next.line,
        selection: next.selection || undefined,
      });
      if (result.revision !== revision) return;
      setGroups(result.groups);
      setError(null);
    } catch (e) {
      if (mine === revision) setError(errorText(e));
    } finally {
      if (mine === revision) setBusy(false);
    }
  }

  onMount(() => {
    trackEditorFocus();
    void ask();
    const timer = setInterval(() => void ask(), POLL_MS);
    onCleanup(() => {
      clearInterval(timer);
      stopTrackingEditorFocus();
    });
  });

  function chooseMode(next: ContextMode) {
    setMode(next);
    void ask(true);
  }

  function togglePaused() {
    setPaused(!paused());
    if (!paused()) void ask(true);
  }

  async function insert(hit: LibraryHit, kind: "citation" | "excerpt") {
    const editor = currentNoteEditor();
    if (!editor) {
      setError("Open a note in an editor to insert into it.");
      return;
    }
    try {
      const text = kind === "citation"
        ? await libraryApi.libraryCitation(hit.work_id, hit.article_id)
        : await libraryApi.libraryExcerpt(hit.work_id, hit.article_id);
      insertIntoEditor(editor.view, text, kind === "excerpt");
    } catch (e) {
      setError(errorText(e));
    }
  }

  async function mark(hit: LibraryHit, value: "pin" | "dismiss" | null) {
    const path = notePath();
    if (!path) return;
    try {
      await libraryApi.libraryMark(path, hit.work_id, hit.article_id, value);
      await ask(true);
    } catch (e) {
      setError(errorText(e));
    }
  }

  return (
    <section class="library-reference" aria-label="Reference suggestions" aria-busy={busy()}>
      <div class="library-toolbar">
        <label>
          <span class="library-label">Context</span>
          <select value={mode()} onChange={(event) => chooseMode(event.currentTarget.value as ContextMode)}>
            <For each={Object.entries(MODE_LABELS)}>{([value, label]) => <option value={value}>{label}</option>}</For>
          </select>
        </label>
        <button type="button" aria-pressed={paused()} onClick={togglePaused}>
          {paused() ? "Resume suggestions" : "Pause suggestions"}
        </button>
      </div>
      <Show when={error()}>{(message) => <p class="library-error" role="alert">{message()}</p>}</Show>
      <Show
        when={notePath()}
        fallback={<p class="library-empty">Open a note to see related articles from your library.</p>}
      >
        <Show
          when={groups().length > 0}
          fallback={<p class="library-empty">{paused() ? "Suggestions are paused." : "Nothing in the library matches this part of the note."}</p>}
        >
          <ol class="library-groups">
            <For each={groups()}>
              {(group) => (
                <li class="library-group" data-pinned={group.pinned ? "" : undefined}>
                  <div class="library-group-title">{group.title}</div>
                  <ul class="library-reasons" aria-label="Why this was suggested">
                    <For each={group.reasons}>{(reason) => <li class="library-reason">{REASON_LABELS[reason]}</li>}</For>
                  </ul>
                  <ul class="library-variants">
                    <For each={group.variants}>
                      {(hit) => (
                        <li class="library-variant">
                          <div class="library-variant-head">
                            <span class="library-work">{hit.work_name}</span>
                          </div>
                          <p class="library-snippet">
                            <For each={hit.snippet}>{(part) => (part.hit ? <mark>{part.text}</mark> : part.text)}</For>
                          </p>
                          <div class="library-actions">
                            <button type="button" onClick={() => openReference(refHref(hit.work_id, hit.article_id))}>Open</button>
                            <button type="button" onClick={() => void insert(hit, "citation")}>Cite</button>
                            <button type="button" onClick={() => void insert(hit, "excerpt")}>Excerpt</button>
                            <Show
                              when={group.pinned}
                              fallback={<button type="button" onClick={() => void mark(hit, "pin")}>Pin</button>}
                            >
                              <button type="button" onClick={() => void mark(hit, null)}>Unpin</button>
                            </Show>
                            <button type="button" onClick={() => void mark(hit, "dismiss")}>Dismiss</button>
                          </div>
                        </li>
                      )}
                    </For>
                  </ul>
                </li>
              )}
            </For>
          </ol>
        </Show>
      </Show>
    </section>
  );
}
