// The notes kept open as tabs (REQ-WRK-51). Opening a note takes the current tab unless
// it is asked to open beside it. Which tabs are open stays on this device.

import { createEffect, createRoot, createSignal, on } from "solid-js";
import { noteInTree, openNote, openUnsaved, setState, state } from "../../state/vault";
import { focusEditorForNote, parkedPaths } from "../editor/registry";

const CLOSED_LIMIT = 20;

interface Tabs {
  notes: readonly string[];
  /** The tab a note opened in place takes over. */
  active: string | null;
}

const EMPTY: Tabs = { notes: [], active: null };
const [tabs, setTabs] = createSignal<Tabs>(EMPTY);
let closed: string[] = [];
/** While true, the next note to open gets a tab of its own. */
let beside = false;

const key = (vault: string) => `notes.tabs.${vault}`;

function load(vault: string | null): Tabs {
  try {
    const saved = JSON.parse((vault && localStorage.getItem(key(vault))) || "null") as Partial<Tabs> | null;
    const notes = Array.isArray(saved?.notes) ? saved.notes.filter((path) => typeof path === "string") : [];
    const active = typeof saved?.active === "string" && notes.includes(saved.active) ? saved.active : null;
    return { notes: [...new Set(notes)], active };
  } catch {
    return EMPTY;
  }
}

function keep(next: Tabs) {
  setTabs(next);
  if (state.vaultKey) localStorage.setItem(key(state.vaultKey), JSON.stringify(next));
}

const unsaved = (path: string) => !!state.info && parkedPaths(state.info.root).includes(path);
const openable = (path: string) => path === state.current || noteInTree(path) || unsaved(path);

/** The tabs on show: those whose note can still be opened. */
export const openTabs = () => tabs().notes.filter(openable);

function show(path: string) {
  if (noteInTree(path)) void openNote(path);
  else openUnsaved(path);
}

function opened(from: Tabs, path: string): Tabs {
  if (from.notes.includes(path)) return { notes: from.notes, active: path };
  const at = from.active === null ? -1 : from.notes.indexOf(from.active);
  const notes = [...from.notes];
  if (at < 0) notes.push(path);
  else if (beside) notes.splice(at + 1, 0, path);
  else notes[at] = path;
  return { notes, active: path };
}

function renamed(from: Tabs, old: string, now: string): Tabs {
  const moved = (path: string) => path === old ? now : path.startsWith(`${old}/`) ? `${now}${path.slice(old.length)}` : path;
  closed = closed.map(moved);
  return { notes: [...new Set(from.notes.map(moved))], active: from.active === null ? null : moved(from.active) };
}

createRoot(() => {
  createEffect(on(() => state.vaultKey, (vault) => {
    closed = [];
    setTabs(load(vault));
  }));
  // With two or more tabs, the folder opens on the one that was in front.
  createEffect(on(() => state.opening, (opening) => {
    const { active } = tabs();
    if (!opening && active && !state.current && openTabs().length > 1 && noteInTree(active)) void openNote(active);
  }, { defer: true }));
  createEffect(on(() => state.noteIdentityVersion, () => {
    const rename = state.lastFileRename;
    if (rename) keep(renamed(tabs(), rename.from, rename.to));
  }, { defer: true }));
  createEffect(on(() => state.current, (path) => {
    if (path) keep(opened(tabs(), path));
  }));
});

/** Runs something that opens a note, giving that note a tab of its own. */
export async function openBeside(open: () => unknown) {
  // The note in front keeps its tab even if it was opened before tabs were kept.
  if (state.current) keep(opened(tabs(), state.current));
  beside = true;
  try {
    await open();
  } finally {
    beside = false;
  }
}

/** A Cmd or Ctrl click, Cmd+Enter or a middle click asks for a new tab. */
export function openFrom(event: MouseEvent | KeyboardEvent | undefined, open: () => unknown) {
  const beside = !!event && (event.metaKey || event.ctrlKey || ("button" in event && event.button === 1));
  return beside ? openBeside(open) : open();
}

export function selectTab(path: string) {
  if (openable(path) && path !== state.current) show(path);
}

export function closeTab(path: string | null = state.current) {
  const shown = openTabs();
  const at = path === null ? -1 : shown.indexOf(path);
  if (path === null || at < 0) return;
  closed = [...closed.filter((other) => other !== path), path].slice(-CLOSED_LIMIT);
  const neighbor = shown[at + 1] ?? shown[at - 1] ?? null;
  const front = path === state.current;
  keep({ notes: tabs().notes.filter((other) => other !== path), active: front ? neighbor : tabs().active });
  if (!front) return;
  if (neighbor === null) setState("current", null);
  else show(neighbor);
  keepKeyboard(neighbor);
}

/** A trashed note's tab goes, or those of a trashed folder's notes. If the note in front was
 *  one of them, a neighbour takes its place, as when its tab is closed. */
export function closeTrashed(trashed: string) {
  const gone = (path: string) => path === trashed || path.startsWith(`${trashed}/`);
  const shown = openTabs();
  const front = state.current !== null && gone(state.current);
  const at = front ? shown.indexOf(state.current!) : -1;
  const neighbor = front
    ? shown.slice(at + 1).find((path) => !gone(path)) ?? shown.slice(0, Math.max(at, 0)).reverse().find((path) => !gone(path)) ?? null
    : null;
  const active = front ? neighbor : tabs().active;
  keep({ notes: tabs().notes.filter((path) => !gone(path)), active: active !== null && gone(active) ? null : active });
  if (!front) return;
  if (neighbor === null) setState("current", null);
  else show(neighbor);
  keepKeyboard(neighbor);
}

/** After a tab closes, puts focus in the note now shown, or on the first thing to do. */
function keepKeyboard(path: string | null, tries = 20) {
  setTimeout(() => {
    // The page may be gone by now: a test that closes a tab can end first.
    if (typeof document === "undefined" || document.activeElement !== document.body) return;
    if (path === null) document.querySelector<HTMLElement>(".start-empty button")?.focus();
    else if (state.vaultKey) focusEditorForNote(state.vaultKey, path);
    if (document.activeElement === document.body && tries > 0) keepKeyboard(path, tries - 1);
  }, 25);
}

/** Whether a closed tab can be brought back. */
export function canReopenTab(): boolean {
  return closed.some((path) => !tabs().notes.includes(path) && (noteInTree(path) || unsaved(path)));
}

export function reopenTab() {
  while (closed.length) {
    const path = closed.pop()!;
    if (!tabs().notes.includes(path) && (noteInTree(path) || unsaved(path))) {
      void openBeside(() => show(path));
      return;
    }
  }
}

/** The tab after (1) or before (-1) the one in front, going round. */
export function stepTab(direction: 1 | -1) {
  const shown = openTabs();
  if (!shown.length) return;
  const at = state.current === null ? -1 : shown.indexOf(state.current);
  const next = at < 0 ? (direction > 0 ? 0 : shown.length - 1) : (at + direction + shown.length) % shown.length;
  selectTab(shown[next]!);
}

/** Puts a tab where another one is, shifting those between. */
export function moveTab(path: string, onto: string) {
  const notes = [...tabs().notes];
  const from = notes.indexOf(path);
  const to = notes.indexOf(onto);
  if (from < 0 || to < 0 || from === to) return;
  notes.splice(from, 1);
  notes.splice(to, 0, path);
  keep({ notes, active: tabs().active });
}

/** Moves the tab in front one place along, for a keyboard. */
export function shiftTab(direction: 1 | -1) {
  const shown = openTabs();
  const at = state.current === null ? -1 : shown.indexOf(state.current);
  const other = shown[at + direction];
  if (at >= 0 && other !== undefined) moveTab(state.current!, other);
}
