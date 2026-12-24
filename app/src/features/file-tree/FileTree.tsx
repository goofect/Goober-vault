import { createVirtualizer } from "@tanstack/solid-virtual";
import { createEffect, createMemo, createSignal, For, Match, onMount, Show, Switch } from "solid-js";
import type { TreeEntry } from "../../host";
import { openNote, setExpanded, setState, state } from "../../state/vault";
import { onAppearanceChange } from "../../state/appearance";
import { commitRename, keepRenameDraft, moveTo, newFolder, newNote, renameDraft, renaming, setRenaming, trash } from "./actions";
import { openMenu, type MenuItem } from "./ContextMenu";
import { openBeside } from "../tabs/tabState";
import { composing } from "../../ime";
import { lookOf, openLookPanel } from "../looks/looks";
import { FileIcon, FolderIcon, FolderOpenIcon, ImageIcon, NewFolderIcon, NewNoteIcon, NoteIcon, RenameIcon, TrashIcon } from "../icons";

/** What can be done to a row, in the order the menu lists it. */
export function rowActions(e: TreeEntry | undefined): MenuItem[] {
  if (state.readOnly) return [];
  const folder = e ? (e.kind === "folder" ? e.path : e.path.split("/").slice(0, -1).join("/")) : "";
  const items: MenuItem[] = [
    ...(e?.kind === "note" ? [{ label: "Open in new tab", run: () => void openBeside(() => openNote(e.path)) }] : []),
    { label: "New note", icon: NewNoteIcon, keys: "Mod+N", run: () => void newNote(folder) },
    { label: "New folder", icon: NewFolderIcon, keys: "Mod+Shift+D", run: () => void newFolder(folder) },
  ];
  if (e) {
    items.push(
      { label: "Rename", icon: RenameIcon, keys: "F2", run: () => setRenaming(e.path) },
      ...(e.kind === "note" ? [{ label: "Style this note", run: () => openLookPanel(e.path) }] : []),
      { label: "Move to trash", icon: TrashIcon, keys: "Mod+Backspace", danger: true, run: () => void trash(e.path) },
    );
  }
  return items;
}

const IMAGE = /\.(png|jpe?g|gif|webp|svg|avif|bmp)$/i;

function RowIcon(props: { entry: TreeEntry; open: boolean }) {
  return (
    <Switch fallback={<FileIcon aria-hidden="true" />}>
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
const rowId = (path: string) => `tree-${encodeURIComponent(path)}`;

/** Only the rows not hidden inside a collapsed folder, in display order. */
function visibleRows(): TreeEntry[] {
  const out: TreeEntry[] = [];
  let hideDeeperThan = Infinity;
  for (const e of state.entries) {
    if (e.depth > hideDeeperThan) continue;
    hideDeeperThan = Infinity;
    out.push(e);
    if (e.kind === "folder" && !state.expanded[e.path]) hideDeeperThan = e.depth;
  }
  return out;
}

/** A drop on a folder goes into it; a drop on a note goes beside it. */
function dropFolder(e: TreeEntry): string {
  return e.kind === "folder" ? e.path : e.path.split("/").slice(0, -1).join("/");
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
    if (keep || input.value === editableName(props.entry)) setRenaming(null);
    else void commitRename(props.entry, input.value);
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
    <input
      ref={input}
      class="tree-rename"
      aria-label={`Rename ${props.entry.name}`}
      value={draft?.value ?? editableName(props.entry)}
      spellcheck={false}
      onInput={remember}
      onKeyUp={remember}
      onMouseUp={remember}
      onClick={(ev) => ev.stopPropagation()}
      onKeyDown={(ev) => {
        ev.stopPropagation();
        if (composing(ev)) return;
        if (ev.key !== "Enter" && ev.key !== "Escape") return;
        finish(ev.key === "Escape");
        toTree();
      }}
      onBlur={left}
    />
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
  const siblingPositions = createMemo(() => {
    const positions = new Map<string, number>();
    const counts = new Map<number | null, number>();
    for (const entry of state.entries) {
      const position = (counts.get(entry.parent) ?? 0) + 1;
      counts.set(entry.parent, position);
      positions.set(entry.path, position);
    }
    return new Map(state.entries.map((entry) => [entry.path, {
      position: positions.get(entry.path)!,
      setSize: counts.get(entry.parent)!,
    }]));
  });

  const cursorIndex = createMemo(() => rows().findIndex((r) => r.path === state.cursor));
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

  function activate(e: TreeEntry, inNewTab = false) {
    setState("cursor", e.path);
    if (e.kind === "folder") setExpanded(e.path, !state.expanded[e.path]);
    else if (inNewTab && e.kind === "note") void openBeside(() => openNote(e.path));
    else void openNote(e.path);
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
    const move = (to: number) => setState("cursor", list[Math.min(list.length - 1, Math.max(0, to))].path);
    switch (ev.key) {
      case "ArrowDown": move(cursorIndex() < 0 ? 0 : i + 1); break;
      case "ArrowUp": move(i - 1); break;
      case "Home": move(0); break;
      case "End": move(list.length - 1); break;
      case "Enter": activate(e, mod); break;
      case "F2": setRenaming(e.path); break;
      case "Delete": void trash(e.path); break;
      case "Backspace": if (mod) void trash(e.path); else return; break;
      case "F10":
      case "ContextMenu": {
        if (ev.key === "F10" && !ev.shiftKey) return; // Shift+F10 opens it too
        const row = document.getElementById(rowId(e.path))?.getBoundingClientRect();
        openMenu(row?.left ?? 0, row?.bottom ?? 0, rowActions(e), scroller);
        break;
      }
      case "ArrowRight":
        if (e.kind === "folder" && !state.expanded[e.path]) setExpanded(e.path, true);
        else move(i + 1);
        break;
      case "ArrowLeft":
        if (e.kind === "folder" && state.expanded[e.path]) setExpanded(e.path, false);
        else if (e.parent !== null) setState("cursor", state.entries[e.parent]?.path ?? null);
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
      aria-activedescendant={cursorIndex() >= 0 && state.cursor !== null ? rowId(state.cursor) : undefined}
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
                const siblings = () => siblingPositions().get(entry.path);
                return (
                <div
                  id={rowId(e().path)}
                  class="tree-row"
                  role="treeitem"
                  data-kind={e().kind}
                  data-style={lookOf(e().path)}
                  data-look={lookOf(e().path)}
                  aria-level={e().depth + 1}
                  aria-expanded={e().kind === "folder" ? !!state.expanded[e().path] : undefined}
                  aria-selected={state.cursor === e().path}
                  aria-current={state.current === e().path ? "page" : undefined}
                  aria-posinset={siblings()?.position}
                  aria-setsize={siblings()?.setSize}
                  style={{ transform: `translateY(${item.start}px)`, "--depth": String(e().depth) }}
                  data-drop={dropTarget() === e().path ? "" : undefined}
                  onClick={(ev) => activate(e(), ev.ctrlKey || ev.metaKey)}
                  onMouseDown={(ev) => { if (ev.button === 1) ev.preventDefault(); }}
                  onAuxClick={(ev) => { if (ev.button === 1 && e().kind === "note") activate(e(), true); }}
                  onContextMenu={(ev) => {
                    ev.preventDefault();
                    ev.stopPropagation();
                    setState("cursor", e().path);
                    openMenu(ev.clientX, ev.clientY, rowActions(e()), scroller);
                  }}
                  draggable={!state.readOnly && renaming() !== e().path}
                  onDragStart={(ev) => {
                    ev.dataTransfer?.setData(DRAG_TYPE, e().path);
                    if (ev.dataTransfer) ev.dataTransfer.effectAllowed = "move";
                  }}
                  onDragOver={(ev) => {
                    const folder = dropFolder(e());
                    if (!ev.dataTransfer?.types.includes(DRAG_TYPE)) return;
                    ev.preventDefault();
                    ev.stopPropagation();
                    setDropTarget(folder || null);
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
                  title={e().path}
                >
                  <RowIcon entry={e()} open={!!state.expanded[e().path]} />
                  <Show when={renaming() === e().path} fallback={<span class="tree-name">{e().name.replace(/\.md$/i, "")}<span class="note-extension">{/\.md$/i.exec(e().name)?.[0]}</span></span>}>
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
            const siblings = () => siblingPositions().get(entry().path);
            return (
              <div
                id={rowId(entry().path)}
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
