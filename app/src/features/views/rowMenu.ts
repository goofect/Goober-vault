// What can be done to the note behind a table row, list row, tree row or board card. Each
// carries `data-note`; the menu opens on a right click, Shift+F10 and the Menu key.
import { onCleanup } from "solid-js";
import { openNote, state } from "../../state/vault";
import { openMenu, type MenuItem } from "../file-tree/ContextMenu";
import { setTitleFocus, trash } from "../file-tree/actions";
import { openBeside } from "../tabs/tabState";

export function noteActions(path: string): MenuItem[] {
  const open: MenuItem = { label: "Open in new tab", run: () => void openBeside(() => openNote(path)) };
  if (state.readOnly) return [open];
  return [
    open,
    // The note's title is its file name, so renaming is typing over it.
    { label: "Rename", run: () => void openNote(path).then(() => setTitleFocus(path)) },
    { label: "Move to trash", danger: true, run: () => void trash(path) },
  ];
}

/** A `ref` for the element that holds a view's rows. */
export function rowMenu(container: HTMLElement) {
  const ask = (event: Event, row: Element | null, x: number, y: number) => {
    const note = row?.closest<HTMLElement>("[data-note]")?.dataset.note;
    if (!note || !row) return;
    event.preventDefault();
    event.stopPropagation();
    openMenu(x, y, noteActions(note), document.activeElement as HTMLElement | null);
  };
  const onContextMenu = (event: MouseEvent) => ask(event, event.target as Element, event.clientX, event.clientY);
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey)) return;
    // The list keeps focus and names its current row; a table names a cell inside it.
    const focused = document.activeElement;
    const current = focused?.getAttribute("aria-activedescendant");
    const row = (current ? document.getElementById(current) : focused) ?? null;
    const box = row?.getBoundingClientRect();
    ask(event, row, box?.left ?? 0, box?.bottom ?? 0);
  };
  container.addEventListener("contextmenu", onContextMenu);
  container.addEventListener("keydown", onKeyDown);
  onCleanup(() => {
    container.removeEventListener("contextmenu", onContextMenu);
    container.removeEventListener("keydown", onKeyDown);
  });
}
