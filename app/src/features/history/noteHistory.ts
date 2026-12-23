// The notes you have been on, so you can go back and forward between them (REQ-WRK-34).
// Kept in memory: it starts empty with the app and with each folder.

import { createEffect, createRoot, createSignal, on } from "solid-js";
import { noteInTree, openNote, openUnsaved, state } from "../../state/vault";
import { parkedPaths } from "../editor/registry";

const LIMIT = 100;

interface Trail {
  notes: readonly string[];
  /** Where you are in `notes`. */
  at: number;
}

const EMPTY: Trail = { notes: [], at: -1 };
const [trail, setTrail] = createSignal<Trail>(EMPTY);

function visited(from: Trail, path: string): Trail {
  if (from.notes[from.at] === path) return from;
  const notes = [...from.notes.slice(0, from.at + 1), path].slice(-LIMIT);
  return { notes, at: notes.length - 1 };
}

/** A renamed note, or a renamed folder around it, keeps its place. */
function renamed(from: Trail, old: string, now: string): Trail {
  const moved = (path: string) => path === old ? now : path.startsWith(`${old}/`) ? `${now}${path.slice(old.length)}` : path;
  const notes: string[] = [];
  let at = from.at;
  from.notes.map(moved).forEach((path, i) => {
    if (notes[notes.length - 1] !== path) notes.push(path);
    else if (i <= from.at) at -= 1;
  });
  return { notes, at };
}

createRoot(() => {
  createEffect(on(() => state.vaultKey, () => setTrail(EMPTY), { defer: true }));
  // The version counts renames: the record of the last one is the same object each time.
  createEffect(on(() => state.noteIdentityVersion, () => {
    const rename = state.lastFileRename;
    if (rename) setTrail((now) => renamed(now, rename.from, rename.to));
  }, { defer: true }));
  createEffect(on(() => state.current, (path) => {
    if (path) setTrail((now) => visited(now, path));
  }));
});

const unsaved = (path: string) => !!state.info && parkedPaths(state.info.root).includes(path);

/** The next note that way which can still be opened, or -1. */
function next(direction: 1 | -1): number {
  const { notes, at } = trail();
  // With the note you were on closed or gone, "back" returns to the last one there is.
  const start = notes[at] === state.current || direction > 0 ? at + direction : at;
  for (let i = start; i >= 0 && i < notes.length; i += direction) {
    const path = notes[i]!;
    if (path !== state.current && (noteInTree(path) || unsaved(path))) return i;
  }
  return -1;
}

export const canGoBack = () => next(-1) >= 0;
export const canGoForward = () => next(1) >= 0;

function go(direction: 1 | -1) {
  const i = next(direction);
  if (i < 0) return;
  const path = trail().notes[i]!;
  setTrail({ notes: trail().notes, at: i });
  if (noteInTree(path)) void openNote(path);
  else openUnsaved(path);
}

export const goBack = () => go(-1);
export const goForward = () => go(1);
