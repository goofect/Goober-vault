// What Arrange remembers while the app runs: each layout's undo and redo, and the layout to open on
// when the one in use was emptied (REQ-WRK-26). Nothing here is written to disk.

export interface Entry { before: string; after: string }
/** Undo and redo of one layout's file, and the hash of the file as they left it. */
interface History { hash: string; undo: Entry[]; redo: Entry[] }

const histories = new Map<string, History>();
const emptied = new Map<string, string>();
const keyOf = (folder: string | null, id: string) => JSON.stringify([folder, id]);

export function keepHistory(folder: string | null, id: string, history: History) {
  histories.set(keyOf(folder, id), history);
}

/** The history, if the file is still as it left it. Otherwise it is dropped: its steps would put back
 *  text from before somebody else's change. */
export function recallHistory(folder: string | null, id: string, hash: string): History | null {
  const history = histories.get(keyOf(folder, id));
  if (history && history.hash !== hash) histories.delete(keyOf(folder, id));
  return history?.hash === hash ? history : null;
}

export function dropHistory(folder: string | null, id: string) {
  histories.delete(keyOf(folder, id));
}

/** A layout that shows nothing is not in use, so Arrange has to remember it was there. */
export function leaveOnEmpty(folder: string | null, id: string | null) {
  if (id === null) emptied.delete(folder ?? "");
  else emptied.set(folder ?? "", id);
}

export const leftOnEmpty = (folder: string | null) => emptied.get(folder ?? "");

export function forgetArrangeHistory() {
  histories.clear();
  emptied.clear();
}
