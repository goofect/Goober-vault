// The reader (W8 L1): one library article, sanitized in Rust (E7) and shown in a
// sandboxed frame with no scripts and no network. `ref:` links inside it open in the
// reader; every other link is ignored.

import { createEffect, createResource, createSignal, For, on, Show } from "solid-js";
import { libraryApi } from "../../host/api/library";
import { errorText, host } from "../../host";
import type { ArticleView, RefTarget } from "../../host";
import { openNote } from "../../state/vault";
import { currentNoteEditor, insertIntoEditor } from "./editorBridge";
import { libraryReaderTarget, openReference } from "./state";
import { parseRef } from "./refs";

const FRAME_CSP = [
  "default-src 'none'",
  "img-src library-asset: http://library-asset.localhost",
  "style-src 'unsafe-inline'",
].join("; ");

/** Theme tokens the article page takes from the app, so it reads like the rest of it. */
const COPIED_TOKENS = ["--surface-base", "--text-primary", "--text-secondary", "--border-subtle", "--accent", "--font-text"];

function frameStyle(): string {
  const computed = getComputedStyle(document.documentElement);
  const tokens = COPIED_TOKENS.map((name) => `${name}: ${computed.getPropertyValue(name).trim() || "initial"};`).join(" ");
  return `:root { ${tokens} color-scheme: light dark; }
body { margin: 0; padding: 12px 16px 32px; background: var(--surface-base); color: var(--text-primary);
  font: 15px/1.55 var(--font-text, system-ui); overflow-wrap: anywhere; }
a { color: var(--accent); }
img { max-width: 100%; height: auto; }
table { border-collapse: collapse; } td, th { border: 1px solid var(--border-subtle); padding: 2px 6px; }
blockquote { margin-inline: 0; padding-inline-start: 12px; border-inline-start: 3px solid var(--border-subtle); color: var(--text-secondary); }
pre { white-space: pre-wrap; }`;
}

const escapeHtml = (text: string) =>
  text.replace(/[&<>"]/g, (char) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[char]!);

export function articleDocument(article: ArticleView): string {
  return `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${escapeHtml(FRAME_CSP)}">
<title>${escapeHtml(article.title)}</title><style>${frameStyle()}</style></head>
<body>${article.html}</body></html>`;
}

export function ReaderPanel() {
  const [history, setHistory] = createSignal<RefTarget[]>([]);
  const [position, setPosition] = createSignal(-1);
  const [notice, setNotice] = createSignal<string | null>(null);

  createEffect(on(libraryReaderTarget, (target) => {
    if (!target) return;
    const kept = history().slice(0, position() + 1);
    const last = kept[kept.length - 1];
    if (last?.work_id === target.work_id && last.article_id === target.article_id) return;
    setHistory([...kept, target]);
    setPosition(kept.length);
  }));

  const current = () => history()[position()] ?? null;
  const [article] = createResource(current, (target) => libraryApi.libraryArticle(target.work_id, target.article_id));

  // Asked again for each article, so a citation added since shows up on the next one.
  const [citing] = createResource(
    () => (article.error ? undefined : article()),
    (shown) => host.linkCitingNotes(shown.work_id),
  );

  function attach(frame: HTMLIFrameElement) {
    const doc = frame.contentDocument;
    if (!doc) return;
    doc.addEventListener("click", (event) => {
      const anchor = (event.target as Element | null)?.closest?.("a[href]");
      if (!anchor) return;
      event.preventDefault();
      const href = anchor.getAttribute("href") ?? "";
      const target = parseRef(href);
      if (href.startsWith("#")) {
        doc.getElementById(decodeURIComponent(href.slice(1)))?.scrollIntoView();
      } else if (target) {
        openReference(target);
      } else {
        setNotice("Links that leave the library don't open from the reader.");
      }
    });
  }

  async function cite() {
    const shown = article();
    const editor = currentNoteEditor();
    if (!shown || !editor) {
      setNotice("Open a note in an editor to insert into it.");
      return;
    }
    try {
      insertIntoEditor(editor.view, await libraryApi.libraryCitation(shown.work_id, shown.article_id));
    } catch (e) {
      setNotice(errorText(e));
    }
  }

  return (
    <section class="library-reader" aria-label="Article reader">
      <div class="library-toolbar">
        <button type="button" disabled={position() <= 0} onClick={() => setPosition(position() - 1)} aria-label="Back">←</button>
        <button type="button" disabled={position() >= history().length - 1} onClick={() => setPosition(position() + 1)} aria-label="Forward">→</button>
        <Show when={article()}>
          <button type="button" onClick={() => void cite()}>Cite in note</button>
          <button type="button" onClick={() => void navigator.clipboard?.writeText(article()!.href)}>Copy link</button>
        </Show>
      </div>
      <Show when={notice()}>{(message) => <p class="library-note" role="status">{message()}</p>}</Show>
      <Show when={current()} fallback={<p class="library-empty">Open an article from search or the Reference panel.</p>}>
        <Show when={!article.error} fallback={<p class="library-error" role="alert">{errorText(article.error)}</p>}>
          <Show when={article()}>
            {(shown) => (
              <>
                <header class="library-article-head">
                  <h2>{shown().title}</h2>
                  <div class="library-work">{shown().work_name}</div>
                </header>
                <iframe
                  class="library-frame"
                  title={shown().title}
                  sandbox="allow-same-origin"
                  srcdoc={articleDocument(shown())}
                  onLoad={(event) => attach(event.currentTarget)}
                />
                <footer class="library-article-foot">
                  <Show when={shown().categories.length > 0}>
                    <ul class="library-reasons" aria-label="Categories">
                      <For each={shown().categories}>{(name) => <li class="library-reason">{name}</li>}</For>
                    </ul>
                  </Show>
                  <Show when={!citing.error && citing.latest?.length}>
                    <details class="library-citing">
                      <summary>Notes citing this work ({citing.latest!.length})</summary>
                      <ul>
                        <For each={citing.latest}>
                          {(note) => (
                            <li>
                              <button type="button" onClick={() => void openNote(note.source_path, note.line)}>
                                {note.source_path.replace(/\.md$/i, "")}, line {note.line}
                              </button>
                            </li>
                          )}
                        </For>
                      </ul>
                    </details>
                  </Show>
                  <p>
                    {shown().attribution ?? shown().work_name}. License: {shown().license ?? "not declared by the work"}.
                  </p>
                </footer>
              </>
            )}
          </Show>
        </Show>
      </Show>
    </section>
  );
}
