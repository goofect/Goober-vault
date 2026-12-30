import { createVirtualizer } from "@tanstack/solid-virtual";
import { createEffect, createMemo, createSignal, For, Match, onMount, Show, Switch } from "solid-js";
import type { TreeEntry } from "../../host";
import { openNote, revealNote, setExpanded, setState, state } from "../../state/vault";
import { onAppearanceChange } from "../../state/appearance";
import { commitRename, keepRenameDraft, moveTo, newFolder, newNote, renameDraft, renameError, renaming, setRenameError, setRenaming, trash } from "./actions";
import { openMenu, type MenuItem } from "./ContextMenu";
import { openBeside } from "../tabs/tabState";
import { composing } from "../../ime";
import { openTrash } from "../trash/openTrash";
import { chooseFoldersFor, listedIn } from "../folders/noteFolders";
import { unlist } from "../folders/unlist";
import { lookOf, openLookPanel } from "../looks/looks";
import { FileIcon, FolderIcon, FolderOpenIcon, ImageIcon, NewFolderIcon, ListedNoteIcon, NewNoteIcon, NoteIcon, RenameIcon, TrashIcon } from "../icons";

/** A row of the tree. `via` marks a note listed in a folder it does not live in: the row
 *  opens it, and never moves or trashes its file (REQ-WRK-61). */
type Row = TreeEntry & { via?: string };

const rowKey = (row: Row) => (row.via === undefined ? row.path : `${row.via}\n${row.path}`);
const parentOf = (path: string) => path.split("/").slice(0, -1).join("/");

/** Moves the cursor to a note's own row and renames it there. */
function renameAtHome(path: string) {
  revealNote(path);
  setRenaming(path);
}

/** What can be done to a row, in the order the menu lists it. */
export function rowActions(e: Row | undefined): MenuItem[] {
  if (state.readOnly) return [];
  const via = e?.via;
  const folder = via ?? (e ? (e.kind === "folder" ? e.path : parentOf(e.path)) : "");
  const items: MenuItem[] = [
    ...(e?.kind === "note" ? [{ label: "Open in new tab", run: () => void openBeside(() => openNote(e.path, null, via ?? null)) }] : []),
    { label: "New note", icon: NewNoteIcon, keys: "Mod+N", run: () => void newNote(folder) },
    { label: "New folder", icon: NewFolderIcon, keys: "Mod+Shift+D", run: () => void newFolder(folder) },
  ];
  const showTrash: MenuItem = { label: "Show trash", separated: true, run: () => openTrash() };
  if (!e) return [...items, showTrash];
  items.push(
    { label: "Rename", icon: RenameIcon, keys: "F2", run: () => (via === undefined ? setRenaming(e.path) : renameAtHome(e.path)) },
    ...(e.kind === "note"
      ? [
          { label: "Style this note", run: () => openLookPanel(e.path) },
          { label: "Show in other folders", run: () => chooseFoldersFor(e.path) },
        ]
      : []),
  );
  items.push(
    via === undefined
      ? { label: "Move to trash", icon: TrashIcon, keys: "Mod+Backspace", danger: true, run: () => void trash(e.path) }
      : { label: "Remove from this folder", keys: "Mod+Backspace", run: () => void unlist(e.path, via) },
    showTrash,
  );
  return items;
}

const IMAGE = /\.(png|jpe?g|gif|webp|svg|avif|bmp)$/i;

function RowIcon(props: { entry: Row; open: boolean }) {
  return (
    <Switch fallback={<FileIcon aria-hidden="true" />}>
      <Match when={props.entry.via !== undefined}><ListedNoteIcon aria-hidden="true" /></Match>
      <Match when={props.entry.kind === "folder" && props.open}><FolderOpenIcon aria-hidden="true" /></Match>
      <Match when={props.entry.kind === "folder"}><FolderIcon aria-hidden="true" /></Match>
      <Match when={props.entry.kind === "note"}><NoteIcon aria-hidden="true" /></Match>
      <Match when={IMAGE.test(props.entry.name)}><ImageIcon aria-hidden="true" /></Match>
    </Switch>
  );
}

/** The name as the rename field shows it: a note without ".md". */
const editableName = (e: TreeEntry) => (e.kind === "note" ? e.name.replace(/\.md$/i, "") : e.name);

const DRAG_TYPE = "application/x-vault-path";

/** A DOM id for a row: paths contain spaces, which ids may not. */
const rowId = (row: Row) => `tree-${encodeURIComponent(rowKey(row))}`;

/** Only the rows not hidden inside a collapsed folder, in display order. A folder's listed
 *  notes come after what is inside it. */
function visibleRows(): Row[] {
  const out: Row[] = [];
  const notes = new Map(state.entries.filter((e) => e.kind === "note").map((e) => [e.path, e]));
  const listed = (folder: string, depth: number, parent: number | null): Row[] =>
    listedIn(folder).flatMap((path) => {
      const note = notes.get(path);
      return note ? [{ ...note, depth, parent, via: folder }] : [];
    });
  const open: { entry: TreeEntry; id: number }[] = [];
  const close = (depth: number) => {
    while (open.length && open[open.length - 1]!.entry.depth >= depth) {
      const { entry, id } = open.pop()!;
      out.push(...listed(entry.path, entry.depth + 1, id));
    }
  };
  let hideDeeperThan = Infinity;
  state.entries.forEach((e, id) => {
    if (e.depth > hideDeeperThan) return;
    hideDeeperThan = Infinity;
    close(e.depth);
    out.push(e);
    if (e.kind !== "folder") return;
    if (state.expanded[e.path]) open.push({ entry: e, id });
    else hideDeeperThan = e.depth;
  });
  close(0);
  out.push(...listed("", 0, null));
  return out;
}

/** A drop on a folder goes into it; a drop on a note goes beside it. */
function dropFolder(e: Row): string {
  return e.via ?? (e.kind === "folder" ? e.path : parentOf(e.path));
}

/** Renaming in place: Enter (or leaving the field) renames, Escape keeps the name. A name
 *  with "/" moves the item to that path from the top of the vault. */
function RenameField(props: { entry: TreeEntry }) {
  let input!: HTMLInputElement;
  let done = false;
  const draft = renameDraft?.path === props.entry.path ? renameDraft : null;
  const remember = () => keepRenameDraft(props.entry.path, input);
  onMount(() => {
    input.focus();
    if (draft) input.setSelectionRange(draft.start, draft.end);
    else input.select();
  });
  const finish = (keep: boolean) => {
    if (done) return;
    done = true;
    // Leaving a name that was refused gives it up.
    if (keep || renameError() || input.value === editableName(props.entry)) setRenaming(null);
    else void commitRename(props.entry, input.value);
  };
  /** Enter keeps the field until the name is taken, so a refused one can be corrected. */
  const enter = async () => {
    if (done) return;
    done = true;
    if (input.value === editableName(props.entry)) setRenaming(null);
    else if (!(await commitRename(props.entry, input.value, true))) {
      done = false;
      if (document.activeElement === document.body) input.focus();
      return;
    }
    const at = document.activeElement;
    if (at === input || at === document.body) toTree();
  };
  const toTree = () => document.querySelector<HTMLElement>(".tree")?.focus();
  /** Some web views also say "blur" when the field is taken off the page to be drawn again
   *  elsewhere: that is not the person leaving it. */
  const left = () => queueMicrotask(() => {
    if (done || (!input.isConnected && document.querySelector(".tree-rename"))) return;
    finish(false);
    // Focus stays where the person put it.
    if (document.activeElement === document.body) toTree();
  });
  return (
    <>
    <input
      ref={input}
      class="tree-rename"
      aria-label={`Rename ${props.entry.name}`}
      value={draft?.value ?? editableName(props.entry)}
      spellcheck={false}
      aria-invalid={renameError() ? true : undefined}
      onInput={() => { setRenameError(null); remember(); }}
      onKeyUp={remember}
      onMouseUp={remember}
      onClick={(ev) => ev.stopPropagation()}
      onKeyDown={(ev) => {
        ev.stopPropagation();
        if (composing(ev)) return;
        if (ev.key === "Enter") void enter();
        else if (ev.key === "Escape") {
          done = false;
          finish(true);
          toTree();
        }
      }}
      onBlur={left}
    />
    <Show when={renameError()}>{(problem) => <span class="tree-rename-error" role="alert">{problem()}</span>}</Show>
    </>
  );
}

const [dropTarget, setDropTarget] = createSignal<string | null>(null);

export function FileTree() {
  let scroller!: HTMLDivElement;
  const rows = createMemo(visibleRows);
  const rowHeight = () =>
    parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height")) || 28;

  const virtual = createVirtualizer({
    get count() {
      return rows().length;
    },
    getScrollElement: () => scroller,
    estimateSize: rowHeight,
    overscan: 12,
  });
  onAppearanceChange(() => virtual.measure());
  const virtualItems = createMemo(() => virtual.getVirtualItems());
  // A shown row's siblings are all shown, so the rows say each one's place among them.
  const siblingPositions = createMemo(() => {
    const positions = new Map<string, number>();
    const counts = new Map<number | null, number>();
    for (const row of rows()) {
      const position = (counts.get(row.parent) ?? 0) + 1;
      counts.set(row.parent, position);
      positions.set(rowKey(row), position);
    }
    return new Map(rows().map((row) => [rowKey(row), {
      position: positions.get(rowKey(row))!,
      setSize: counts.get(row.parent)!,
    }]));
  });

  /** The cursor's row: the listing it was put on, or else the note's own row. */
  const cursorIndex = createMemo(() => {
    const via = state.cursorVia ?? undefined;
    const at = rows().findIndex((r) => r.path === state.cursor && r.via === via);
    return at >= 0 ? at : rows().findIndex((r) => r.path === state.cursor);
  });
  const cursorEntry = createMemo(() => rows()[cursorIndex()] ?? null);
  const cursorOutsideVirtualRows = createMemo(() => {
    const index = cursorIndex();
    return index >= 0 && !virtualItems().some((item) => item.index === index);
  });

  // Keep the keyboard row in view when it changes (also when a note opens from search).
  createEffect(() => {
    const i = cursorIndex();
    if (i >= 0) virtual.scrollToIndex(i, { align: "auto" });
  });

  const cursorTo = (row: Row) => setState({ cursor: row.path, cursorVia: row.via ?? null });

  function activate(e: Row, inNewTab = false) {
    cursorTo(e);
    const open = () => openNote(e.path, null, e.via ?? null);
    if (e.kind === "folder") setExpanded(e.path, !state.expanded[e.path]);
    else if (inNewTab && e.kind === "note") void openBeside(open);
    else void open();
  }

  function onKeyDown(ev: KeyboardEvent) {
    if (renaming() !== null) return; // the rename field has the keys
    const list = rows();
    if (!list.length) return;
    const activeIndex = cursorIndex();
    if (activeIndex < 0 && !["ArrowDown", "ArrowUp", "Home", "End"].includes(ev.key)) return;
    const i = Math.max(0, activeIndex);
    const e = list[i];
    const mod = ev.metaKey || ev.ctrlKey;
    const move = (to: number) => cursorTo(list[Math.min(list.length - 1, Math.max(0, to))]!);
    // Delete on a listing only takes the note out of that folder.
    const remove = () => (e.via === undefined ? void trash(e.path) : void unlist(e.path, e.via));
    switch (ev.key) {
      case "ArrowDown": move(cursorIndex() < 0 ? 0 : i + 1); break;
      case "ArrowUp": move(i - 1); break;
      case "Home": move(0); break;
      case "End": move(list.length - 1); break;
      case "Enter": activate(e, mod); break;
      case "F2": if (e.via === undefined) setRenaming(e.path); else renameAtHome(e.path); break;
      case "Delete": remove(); break;
      case "Backspace": if (mod) remove(); else return; break;
      case "F10":
      case "ContextMenu": {
        if (ev.key === "F10" && !ev.shiftKey) return; // Shift+F10 opens it too
        const row = document.getElementById(rowId(e))?.getBoundingClientRect();
        openMenu(row?.left ?? 0, row?.bottom ?? 0, rowActions(e), scroller);
        break;
      }
      case "ArrowRight":
        if (e.kind === "folder" && !state.expanded[e.path]) setExpanded(e.path, true);
        else move(i + 1);
        break;
      case "ArrowLeft":
        if (e.kind === "folder" && state.expanded[e.path]) setExpanded(e.path, false);
        else if (e.parent !== null) setState({ cursor: state.entries[e.parent]?.path ?? null, cursorVia: null });
        break;
      default: return;
    }
    ev.preventDefault();
  }

  return (
    <div
      class="tree"
      ref={scroller}
      role="tree"
      aria-label="Files"
      tabIndex={0}
      aria-activedescendant={cursorEntry() ? rowId(cursorEntry()!) : undefined}
      onKeyDown={onKeyDown}
      onContextMenu={(ev) => {
        const target = (ev.target as HTMLElement).classList;
        if (ev.target !== ev.currentTarget && !target.contains("tree-canvas") && !target.contains("tree-empty")) return;
        ev.preventDefault();
        openMenu(ev.clientX, ev.clientY, rowActions(undefined), scroller);
      }}
      onDragOver={(ev) => {
        if (ev.dataTransfer?.types.includes(DRAG_TYPE)) ev.preventDefault();
      }}
      onDrop={(ev) => {
        // Dropped on the empty part of the tree: to the top of the vault.
        const from = ev.dataTransfer?.getData(DRAG_TYPE);
        if (!from) return;
        ev.preventDefault();
        void moveTo(from, from.split("/").pop()!);
      }}
    >
      <Show when={rows().length === 0 && !state.opening}>
        <p class="empty tree-empty">This folder has no notes yet.{state.readOnly ? "" : " Create one with New note."}</p>
      </Show>
      <div class="tree-canvas" style={{ height: `${virtual.getTotalSize()}px` }}>
        <For each={virtualItems()}>
          {(item) => (
            // One row, one entry: rows() can shrink or move before this list hears of it, so
            // a row is rebuilt for a new entry and dropped when it has none.
            <Show when={rows()[item.index]} keyed>
              {(entry) => {
                const e = () => entry;
                const key = rowKey(entry);
                const own = entry.via === undefined;
                const siblings = () => siblingPositions().get(key);
                return (
                <div
                  id={rowId(e())}
                  class="tree-row"
                  role="treeitem"
                  data-kind={e().kind}
                  data-listed={own ? undefined : ""}
                  data-style={lookOf(e().path)}
                  data-look={lookOf(e().path)}
                  aria-level={e().depth + 1}
                  aria-expanded={e().kind === "folder" ? !!state.expanded[e().path] : undefined}
                  aria-selected={cursorEntry() !== null && rowKey(cursorEntry()!) === key}
                  aria-current={state.current === e().path && (state.via ?? undefined) === e().via ? "page" : undefined}
                  aria-posinset={siblings()?.position}
                  aria-setsize={siblings()?.setSize}
                  style={{ transform: `translateY(${item.start}px)`, "--depth": String(e().depth) }}
                  data-drop={dropTarget() === key ? "" : undefined}
                  onClick={(ev) => activate(e(), ev.ctrlKey || ev.metaKey)}
                  onMouseDown={(ev) => { if (ev.button === 1) ev.preventDefault(); }}
                  onAuxClick={(ev) => { if (ev.button === 1 && e().kind === "note") activate(e(), true); }}
                  onContextMenu={(ev) => {
                    ev.preventDefault();
                    ev.stopPropagation();
                    cursorTo(e());
                    openMenu(ev.clientX, ev.clientY, rowActions(e()), scroller);
                  }}
                  draggable={!state.readOnly && own && renaming() !== e().path}
                  onDragStart={(ev) => {
                    ev.dataTransfer?.setData(DRAG_TYPE, e().path);
                    if (ev.dataTransfer) ev.dataTransfer.effectAllowed = "move";
                  }}
                  onDragOver={(ev) => {
                    const folder = dropFolder(e());
                    if (!ev.dataTransfer?.types.includes(DRAG_TYPE)) return;
                    ev.preventDefault();
                    ev.stopPropagation();
                    setDropTarget(folder ? key : null);
                  }}
                  onDragLeave={() => setDropTarget(null)}
                  onDrop={(ev) => {
                    const from = ev.dataTransfer?.getData(DRAG_TYPE);
                    setDropTarget(null);
                    if (!from) return;
                    ev.preventDefault();
                    ev.stopPropagation();
                    const folder = dropFolder(e());
                    const name = from.split("/").pop()!;
                    if (folder === from || folder.startsWith(`${from}/`)) return;
                    void moveTo(from, folder ? `${folder}/${name}` : name);
                  }}
                  title={own ? e().path : `${e().path} (listed here, kept in ${parentOf(e().path) || "the top of the folder"})`}
                >
                  <RowIcon entry={e()} open={!!state.expanded[e().path]} />
                  <Show when={own && renaming() === e().path} fallback={<span class="tree-name">{e().name.replace(/\.md$/i, "")}<span class="note-extension">{/\.md$/i.exec(e().name)?.[0]}</span></span>}>
                    <RenameField entry={e()} />
                  </Show>
                </div>
                );
              }}
            </Show>
          )}
        </For>
        <Show when={cursorOutsideVirtualRows() && cursorEntry()}>
          {(entry) => {
            const siblings = () => siblingPositions().get(rowKey(entry()));
            return (
              <div
                id={rowId(entry())}
                class="tree-active-proxy"
                role="treeitem"
                data-kind={entry().kind}
                aria-level={entry().depth + 1}
                aria-expanded={entry().kind === "folder" ? !!state.expanded[entry().path] : undefined}
                aria-selected="true"
                aria-current={state.current === entry().path ? "page" : undefined}
                aria-posinset={siblings()?.position}
                aria-setsize={siblings()?.setSize}
              >
                <span class="tree-name">{entry().name}</span>
              </div>
            );
          }}
        </Show>
      </div>
    </div>
  );
}
