// The pages of the note in one editor (REQ-WRK-60): the tab bar, and what ties it to the
// editor's text. Changes to pages are worked out by the core and applied to the open
// session, so they save and undo like typing.

import { type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js";
import { errorText, type LivePage, type PageOp } from "../../host";
import { pagesApi } from "../../host/api/pages";
import { composing } from "../../ime";
import { setState } from "../../state/vault";
import type { EditorSession } from "../editor/session";
import { openMenu, type MenuItem } from "../file-tree/ContextMenu";
import { adoptFolders } from "../folders/noteFolders";
import { cursorToPage, offered, offerPages, pageField, type PageState, pageView, setPages, shownPage, showPage, showingChange } from "./pageView";
import "./pages.css";

const DRAG_TYPE = "application/x-note-page";

/** What the page commands ask of the editor that has the note. */
export interface PageCommand {
  path: string;
  action: "add" | "split";
}

interface Naming {
  /** The page renamed, or null for a new one. */
  index: number | null;
  value: string;
  /** Where a new page starts; null puts it at the end. */
  at: number | null;
}

export interface NotePagesProps {
  view: () => EditorView | undefined;
  session: () => EditorSession | null;
  path: () => string;
  /** The pages the folder the note was opened from shows, or null for all of them. */
  only: () => readonly string[] | null;
  readOnly: () => boolean;
}

export function createNotePages(props: NotePagesProps) {
  const [pages, setShownState] = createSignal<PageState>({ pages: [], wanted: undefined, index: 0, only: null });
  const [naming, setNaming] = createSignal<Naming | null>(null);
  /** A page whose text the cursor goes to once the core has read it. */
  let arriving: string | null = null;

  const extension: Extension = [
    pageView,
    EditorView.updateListener.of((update) => {
      const next = update.state.field(pageField).pages;
      if (next !== pages()) setShownState(next);
    }),
  ];

  // The core's parse says where the pages are.
  createEffect(
    on(
      () => [props.session(), props.session()?.live?.parse()] as const,
      ([, parse]) => {
        const view = props.view();
        if (!view || !parse) return;
        view.dispatch({ effects: setPages.of(parse.pages) });
        if (arriving !== null && parse.pages.some((page) => page.name === arriving)) {
          arriving = null;
          cursorToPage(view);
          view.focus();
        }
      },
    ),
  );
  // A fresh note, or the same one opened from another folder.
  const onlyKey = createMemo(() => props.only()?.join("\n") ?? null);
  createEffect(
    on(
      [() => props.session(), onlyKey],
      () => {
        const view = props.view();
        if (!view) return;
        view.dispatch({ effects: offerPages.of(props.only()) });
        setNaming(null);
      },
    ),
  );

  const current = () => shownPage(pages());

  function show(page: LivePage | null) {
    const view = props.view();
    if (!view) return;
    view.dispatch({ effects: showPage.of(page?.name ?? null) });
    if (page) {
      // A page with no line of its own gets one to write on.
      const length = view.state.doc.length;
      const bare = page.body >= page.to && !(page.to === length && view.state.sliceDoc(length - 1) === "\n");
      if (bare && !props.readOnly()) {
        const session = props.session();
        session?.applySessionEditsIfCurrent([{ from: page.body, to: page.body, insert: "\n" }], "inspector", session.text, session.generation);
      }
      cursorToPage(view);
    }
    view.scrollDOM.scrollTop = 0;
    view.focus();
  }

  async function change(op: PageOp): Promise<boolean> {
    const session = props.session();
    if (!session || props.readOnly()) return false;
    const path = session.path();
    const source = session.text;
    const generation = session.generation;
    const renamed = op.op === "rename" ? pages().pages[op.index]?.name : undefined;
    try {
      const edits = await pagesApi.pageEdits(source, op);
      if (props.session() !== session || !session.applySessionEditsIfCurrent(edits, "inspector", source, generation)) {
        setState("notice", "The note changed while the page was being changed. Try again.");
        return false;
      }
      if (op.op === "rename" && renamed !== undefined) adoptFolders(await pagesApi.notePageRename(path, renamed, op.name));
      return true;
    } catch (error) {
      setState("notice", errorText(error));
      return false;
    }
  }

  async function finishNaming(value: string) {
    const asked = naming();
    if (!asked) return;
    const name = value.trim();
    setNaming(null);
    if (!name || (asked.index !== null && name === pages().pages[asked.index]?.name)) return props.view()?.focus();
    if (asked.index !== null) {
      await change({ op: "rename", index: asked.index, name });
      return;
    }
    arriving = name;
    if (await change({ op: "add", name, at: asked.at })) {
      // A page made here is offered here, whatever the folder shows.
      props.view()?.dispatch({ effects: [offerPages.of(null), showPage.of(name)] });
    } else arriving = null;
  }

  const newName = () => {
    const names = new Set(pages().pages.map((page) => page.name.toLowerCase()));
    let number = pages().pages.length + 1;
    while (names.has(`page ${number}`)) number += 1;
    return `Page ${number}`;
  };

  function add(at: number | null = null) {
    if (props.readOnly()) return setState("notice", "This note is read-only.");
    setNaming({ index: null, value: newName(), at });
  }

  const onCommand = (event: Event) => {
    const { path, action } = (event as CustomEvent<PageCommand>).detail;
    const view = props.view();
    if (!view || path !== (props.session()?.path() ?? props.path())) return;
    add(action === "split" ? view.state.selection.main.head : null);
  };
  window.addEventListener("note:page", onCommand);
  onCleanup(() => window.removeEventListener("note:page", onCommand));

  function menuFor(index: number): MenuItem[] {
    if (props.readOnly()) return [];
    const last = pages().pages.length - 1;
    return [
      { label: "Rename page", run: () => setNaming({ index, value: pages().pages[index]!.name, at: null }) },
      { label: "Move left", disabled: index === 0, run: () => { if (index > 0) void change({ op: "move", index, to: index - 1 }); } },
      { label: "Move right", disabled: index === last, run: () => { if (index < last) void change({ op: "move", index, to: index + 1 }); } },
      { label: "Remove page break, keep text", separated: true, run: () => void change({ op: "join", index }) },
      { label: "Delete page and its text", danger: true, run: () => void change({ op: "delete", index }) },
    ];
  }

  const NameField = () => {
    let done = false;
    const finish = (value: string) => {
      if (done) return;
      done = true;
      void finishNaming(value);
    };
    return (
      <input
        ref={(input) => queueMicrotask(() => { input.focus(); input.select(); })}
        class="page-name"
        aria-label={naming()?.index === null ? "New page name" : "Page name"}
        maxLength={100}
        spellcheck={false}
        value={naming()?.value ?? ""}
        onKeyDown={(event) => {
          if (composing(event)) return;
          if (event.key === "Enter") finish(event.currentTarget.value);
          else if (event.key === "Escape") {
            done = true;
            setNaming(null);
            props.view()?.focus();
          }
        }}
        onBlur={(event) => finish(event.currentTarget.value)}
      />
    );
  };

  function onKeyDown(event: KeyboardEvent, page: LivePage) {
    const tabs = offered(pages());
    const at = tabs.findIndex((tab) => tab.name === page.name);
    const to = event.key === "ArrowRight" ? tabs[(at + 1) % tabs.length]
      : event.key === "ArrowLeft" ? tabs[(at - 1 + tabs.length) % tabs.length]
      : undefined;
    if (event.key === "F2" && !props.readOnly()) {
      setNaming({ index: pages().pages.indexOf(page), value: page.name, at: null });
    } else if (to) {
      show(to);
      queueMicrotask(() => document.querySelector<HTMLElement>('.page-tab[aria-selected="true"]')?.focus());
    } else return;
    event.preventDefault();
  }

  const Bar = () => (
    <Show when={pages().pages.length > 0 || naming()}>
      <div class="page-bar" data-part="pagetabs" role="tablist" aria-label="Pages of this note">
        <For each={offered(pages())}>
          {(page) => {
            const index = () => pages().pages.indexOf(page);
            return (
              <Show when={naming()?.index !== index()} fallback={<NameField />}>
                <button
                  class="page-tab"
                  role="tab"
                  aria-selected={current()?.name === page.name}
                  tabIndex={current() === null || current()?.name === page.name ? 0 : -1}
                  title={props.readOnly() ? page.name : `${page.name} (right-click to rename, move or remove)`}
                  draggable={!props.readOnly()}
                  onClick={() => show(page)}
                  onDblClick={() => { if (!props.readOnly()) setNaming({ index: index(), value: page.name, at: null }); }}
                  onKeyDown={(event) => onKeyDown(event, page)}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    const box = event.currentTarget.getBoundingClientRect();
                    openMenu(event.clientX || box.left, event.clientY || box.bottom, menuFor(index()), event.currentTarget);
                  }}
                  onDragStart={(event) => event.dataTransfer?.setData(DRAG_TYPE, String(index()))}
                  onDragOver={(event) => { if (event.dataTransfer?.types.includes(DRAG_TYPE)) event.preventDefault(); }}
                  onDrop={(event) => {
                    const from = event.dataTransfer?.getData(DRAG_TYPE);
                    if (!from) return;
                    event.preventDefault();
                    if (Number(from) !== index()) void change({ op: "move", index: Number(from), to: index() });
                  }}
                >
                  {page.name}
                </button>
              </Show>
            );
          }}
        </For>
        <Show when={naming() && naming()!.index === null}><NameField /></Show>
        <Show when={offered(pages()).length < pages().pages.length}>
          <button
            class="page-tab page-tab-more"
            title={`Opened from a folder that shows ${offered(pages()).length} of ${pages().pages.length} pages`}
            onClick={() => props.view()?.dispatch({ effects: [offerPages.of(null), showPage.of(current()?.name ?? null)] })}
          >
            More pages ({pages().pages.length - offered(pages()).length})
          </button>
        </Show>
        <Show when={pages().pages.length > 0}>
          <button class="page-tab page-tab-whole" role="tab" aria-selected={current() === null} tabIndex={-1} onClick={() => show(null)}>
            Whole note
          </button>
        </Show>
        <Show when={!props.readOnly()}>
          <button class="page-tab page-tab-add" aria-label="Add a page" title="Add a page" onClick={() => add()}>+</button>
        </Show>
      </div>
    </Show>
  );

  return {
    extension,
    Bar,
    /** Runs undo or redo, showing the page it changed. */
    history: (run: () => boolean) => {
      const view = props.view();
      return view ? showingChange(view, run) : run();
    },
  };
}

export const askForPage = (command: PageCommand) =>
  window.dispatchEvent(new CustomEvent<PageCommand>("note:page", { detail: command }));

