// Which notes are listed in folders besides their own (REQ-WRK-61). Small enough for
// startup: the dialog that changes it loads on demand.

import { createSignal } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { errorText, type NoteFolders, type VaultEvent } from "../../host";
import { pagesApi } from "../../host/api/pages";

const [known, setKnown] = createStore<NoteFolders>({ notes: {} });

const [dialogFor, setDialogFor] = createSignal<string | null>(null);

/** The note whose folders are being chosen, or null while the dialog is closed. */
export const folderDialogFor = dialogFor;
export const chooseFoldersFor = (path: string) => setDialogFor(path);
export const closeFolderDialog = () => setDialogFor(null);

/** The folders a note is listed in, each with the pages it opens. */
export const foldersOf = (path: string): Readonly<Record<string, string[] | undefined>> => known.notes[path] ?? {};

const parent = (path: string) => path.split("/").slice(0, -1).join("/");

/** The notes listed in a folder that do not live in it, by path. */
export function listedIn(folder: string): string[] {
  return Object.keys(known.notes)
    .filter((path) => parent(path) !== folder && known.notes[path]?.[folder] !== undefined)
    .sort((a, b) => a.slice(a.lastIndexOf("/") + 1).localeCompare(b.slice(b.lastIndexOf("/") + 1)));
}

/** The pages a folder opens of a note: none, or undefined, is the whole note. */
export function pagesFor(path: string, folder: string | null): string[] | null {
  if (folder === null) return null;
  const pages = known.notes[path]?.[folder];
  return pages?.length ? [...pages] : null;
}

let request = 0;

/** Shows what the host answered. An older read still on its way no longer counts. */
export function adoptFolders(next: NoteFolders): void {
  request += 1;
  setKnown("notes", reconcile(next.notes));
}

/** Reads the list again. A read that fails keeps what is known, unless another vault opened. */
export async function refreshFolders(reset = false): Promise<void> {
  if (reset) {
    adoptFolders({ notes: {} });
    closeFolderDialog();
  }
  const mine = ++request;
  try {
    const next = await pagesApi.noteFolders();
    if (mine === request) setKnown("notes", reconcile(next.notes));
  } catch (error) {
    if (mine === request) console.error("Could not read the folder lists:", errorText(error));
  }
}

let timer: ReturnType<typeof setTimeout> | undefined;

export function handleFoldersEvent(event: VaultEvent): void {
  if (!["file_renamed", "catalog_sync_updated", "index_updated"].includes(event.type)) return;
  clearTimeout(timer);
  timer = setTimeout(() => void refreshFolders(), 200);
}
