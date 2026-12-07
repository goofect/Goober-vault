import { createEffect, on, Show } from "solid-js";
import { followLink, pickAndOpenFolder, setState, state } from "../../state/vault";

/** The element whose source starts closest before `line` (from comrak's data-sourcepos). */
function elementForLine(root: HTMLElement, line: number): HTMLElement | null {
  let best: HTMLElement | null = null;
  let bestLine = 0;
  for (const el of root.querySelectorAll<HTMLElement>("[data-sourcepos]")) {
    const start = parseInt(el.dataset.sourcepos!, 10);
    if (start <= line && start >= bestLine) {
      best = el;
      bestLine = start;
    }
  }
  return best;
}

export function NoteView() {
  let article!: HTMLElement;

  // The HTML was sanitised by the Rust core (ammonia) before it crossed the Host API.
  createEffect(
    on(
      () => state.note,
      (note) => {
        if (!article) return;
        article.innerHTML = note?.html ?? "";
        const line = state.scrollToLine;
        const target = line !== null ? elementForLine(article, line) : null;
        if (target) target.scrollIntoView({ block: "start" });
        else article.scrollTop = 0;
      },
    ),
  );

  function onClick(ev: MouseEvent) {
    const a = (ev.target as Element).closest("a");
    if (!a) return;
    ev.preventDefault(); // never let the web view navigate away from the app
    const href = a.getAttribute("href") ?? "";
    if (href.startsWith("#")) {
      article.querySelector(`[id="${CSS.escape(decodeURIComponent(href.slice(1)))}"]`)?.scrollIntoView();
    } else if (/^[a-z][a-z0-9+.-]*:/i.test(href)) {
      setState("notice", `Links outside the folder don't open yet: ${href}`);
    } else {
      void followLink(decodeURIComponent(href));
    }
  }

  return (
    <main class="note-pane">
      <Show
        when={state.info}
        fallback={
          <div class="empty">
            <p>No folder open.</p>
            <button class="link-button" onClick={() => void pickAndOpenFolder()}>
              Open folder
            </button>
          </div>
        }
      >
        <Show when={state.current} fallback={<p class="empty">No note open.</p>}>
          <header class="note-header">{state.current}</header>
        </Show>
        <article class="note" ref={article} tabIndex={0} onClick={onClick} />
      </Show>
    </main>
  );
}
