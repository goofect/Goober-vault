import { EditorState, Transaction } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { createEffect, createSignal, Match, on, onCleanup, onMount, Show, Switch } from "solid-js";
import type { EditorBackend } from "./contract";
import { fromDisk, lineSeparator, readOnly, sourceModeExtensions } from "./extensions";
import { registerSession } from "./registry";
import { EditorSession, type EditorBuffer, type EditorStatus } from "./session";

export interface EditorProps {
  path: string;
  backend: EditorBackend;
}

function statusLabel(s: EditorStatus): string {
  switch (s.kind) {
    case "loading": return "Loading…";
    case "clean": return "Saved";
    case "dirty": return "Unsaved changes";
    case "saving": return "Saving…";
    case "read_only":
      return s.reason === "not_utf8" ? "Read-only: not valid UTF-8" : "Read-only: mixed line endings";
    case "error": return `Not saved: ${s.message}`;
    case "conflict":
      return s.reason === "removed" ? "Deleted or moved on disk" : "Changed on disk";
  }
}

export function Editor(props: EditorProps) {
  let surface!: HTMLDivElement;
  let view: EditorView | undefined;
  const [session, setSession] = createSignal<EditorSession | null>(null);

  const extensions = sourceModeExtensions({
    onEdit: () => session()?.noteEdit(),
    onSave: () => void session()?.save(),
    onBlur: () => void session()?.save(),
  });

  const buffer: EditorBuffer = {
    getText: () => view!.state.doc.toString(),
    replaceText(text, separator) {
      const v = view!;
      // Reconfigure first: the replacement is split into lines with the new separator.
      v.dispatch({ effects: lineSeparator.reconfigure(EditorState.lineSeparator.of(separator)) });
      const head = Math.min(v.state.selection.main.head, text.length);
      v.dispatch({
        changes: { from: 0, to: v.state.doc.length, insert: text },
        selection: { anchor: head },
        annotations: [fromDisk.of(true), Transaction.addToHistory.of(false)],
      });
    },
    setReadOnly(ro) {
      view!.dispatch({ effects: readOnly.reconfigure(EditorState.readOnly.of(ro)) });
    },
  };

  onMount(() => {
    view = new EditorView({ parent: surface, state: EditorState.create({ extensions }) });
    const onFocus = () => void session()?.checkDisk();
    window.addEventListener("focus", onFocus);
    onCleanup(() => {
      window.removeEventListener("focus", onFocus);
      view?.destroy();
    });
  });

  // One session per note. A fresh EditorState per note keeps undo history from crossing notes.
  createEffect(
    on(
      () => props.path,
      (path) => {
        view!.setState(EditorState.create({ extensions }));
        const s = new EditorSession(path, props.backend, buffer);
        const unregister = registerSession(s);
        setSession(s);
        void s.load();
        onCleanup(() => {
          // Flush unsaved text for the note being left; the session settles on its own.
          void s.close().finally(unregister);
        });
      },
    ),
  );

  const conflict = () => {
    const s = session()?.status();
    return s?.kind === "conflict" ? s : null;
  };

  async function copyMine() {
    await navigator.clipboard.writeText(view!.state.doc.toString());
  }

  return (
    <section class="editor" aria-label="Editor">
      <header class="editor-bar">
        <span class="editor-path">{session()?.path() ?? props.path}</span>
        <Show when={session()}>
          {(s) => (
            <span class="editor-status" data-state={s().status().kind} aria-live="polite">
              {statusLabel(s().status())}
            </span>
          )}
        </Show>
      </header>

      <Show when={conflict()}>
        {(c) => (
          <div class="editor-banner" role="alert">
            <Switch>
              <Match when={c().reason === "removed"}>
                <p>This note was deleted or moved outside the app. Your text is still here.</p>
                <div class="editor-actions">
                  <button class="editor-action" onClick={() => void copyMine()}>Copy my text</button>
                  <button class="editor-action" onClick={() => void session()?.checkDisk()}>Check again</button>
                </div>
              </Match>
              <Match when={c().reason !== "removed"}>
                <p>
                  {c().reason === "save_rejected"
                    ? "Not saved: the file changed on disk since you opened it."
                    : "The file changed on disk while you were editing."}{" "}
                  Nothing has been overwritten.
                </p>
                <div class="editor-actions">
                  <button class="editor-action" onClick={() => void session()?.reloadFromDisk()}>
                    Use the disk version
                  </button>
                  <button class="editor-action" onClick={() => void session()?.keepMine()}>
                    Keep mine and overwrite
                  </button>
                  <Show
                    when={session()?.diskText() == null}
                    fallback={<button class="editor-action" onClick={() => session()?.hideDisk()}>Hide disk version</button>}
                  >
                    <button class="editor-action" onClick={() => void session()?.showDisk()}>Compare</button>
                  </Show>
                </div>
              </Match>
            </Switch>
          </div>
        )}
      </Show>

      <div class="editor-panes" data-compare={session()?.diskText() != null ? "" : undefined}>
        <div class="editor-surface" ref={surface} />
        <Show when={session()?.diskText()}>
          {(text) => (
            <aside class="editor-compare" aria-label="Version on disk">
              <header class="editor-compare-title">On disk</header>
              <pre class="editor-compare-text">{text()}</pre>
            </aside>
          )}
        </Show>
      </div>
    </section>
  );
}
