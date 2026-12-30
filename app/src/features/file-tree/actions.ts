// File actions: new note, new folder, rename or move, move to trash and back, undo a rename.
// Creating makes the file at once (no naming step, no save step); renaming is done
// afterwards, in place. Trash is the vault's .trash folder, so nothing asks to confirm.

import { createSignal } from "solid-js";
import { errorText, host, type RenameReport, type TreeEntry } from "../../host";
import { openCreated, setState, state } from "../../state/vault";
import { saveOpenNotes } from "../editor/registry";
import { closeTrashed, openBeside } from "../tabs/tabState";

/** The tree row being renamed in place, if any. A read-only vault starts no rename. */
export const [renaming, setRenamingPath] = createSignal<string | null>(null);
export const setRenaming = (path: string | null) => {
  if (path !== renaming()) {
    renameDraft = null;
    setRenameError(null);
  }
  setRenamingPath(state.readOnly ? null : path);
};
/** Why the name in the open rename field was refused, shown beside the field. */
export const [renameError, setRenameError] = createSignal<string | null>(null);
/** What has been typed in the open rename field, and where the cursor is. Kept here because the
 *  field is drawn anew when the rows above it come or go. */
export let renameDraft: { path: string; value: string; start: number; end: number } | null = null;
export const keepRenameDraft = (path: string, field: HTMLInputElement) => {
  renameDraft = { path, value: field.value, start: field.selectionStart ?? 0, end: field.selectionEnd ?? 0 };
};
/** A note just created: its title gets the cursor, so typing names it. */
export const [titleFocus, setTitleFocus] = createSignal<string | null>(null);
/** The last rename or move, while it can still be undone from the status bar. */
export const [lastRename, setLastRename] = createSignal<RenameReport | null>(null);

/** What was last moved to the trash: its name there, the path it had, and the note that was
 *  open in it. */
interface Trashed { vaultKey: string | null; name: string; from: string; open: string | null }
const [trashed, setTrashed] = createSignal<Trashed | null>(null);
/** The same, while it can still be undone from the status bar. */
export const lastTrashed = () => (trashed()?.vaultKey === state.vaultKey ? trashed() : null);
/** Counts what went into and out of the trash here, for the list of it to follow. */
export const [trashChanges, setTrashChanges] = createSignal(0);

const entryAt = (path: string | null): TreeEntry | undefined =>
  path === null ? undefined : state.entries.find((e) => e.path === path);

const parentOf = (path: string) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");
const join = (dir: string, name: string) => (dir ? `${dir}/${name}` : name);

/** Where new things go: into the folder at the tree cursor, beside the note at the
 *  cursor, or else beside the open note; at the top of the vault otherwise. */
export function targetFolder(): string {
  if (state.cursorVia !== null && state.cursor !== null) return state.cursorVia;
  const at = entryAt(state.cursor) ?? entryAt(state.current);
  if (!at) return state.current ? parentOf(state.current) : "";
  return at.kind === "folder" ? at.path : parentOf(at.path);
}

/** Why a rename was refused, in words for beside the field it was typed in. */
function renameProblem(e: unknown, to: string): string {
  if ((e as { code?: string }).code !== "already_exists") return errorText(e);
  return `“${to.split("/").pop()!.replace(/\.md$/i, "")}” already exists. Choose another name.`;
}

function fail(e: unknown) {
  setState({ error: errorText(e), notice: null });
}

/** Tries "Untitled", "Untitled 2", … until one is free. */
async function firstFree<T>(base: string, make: (name: string) => Promise<T>): Promise<T> {
  for (let n = 1; n < 1000; n++) {
    const name = n === 1 ? base : `${base} ${n}`;
    try {
      return await make(name);
    } catch (e) {
      if ((e as { code?: string }).code !== "already_exists") throw e;
    }
  }
  throw { code: "already_exists", message: `Too many notes named “${base}”.` };
}

/** Makes "Untitled.md" in the target folder and opens it. */
export async function newNote(folder = targetFolder()) {
  try {
    const path = await firstFree("Untitled", (name) => host.noteCreate(join(folder, name), ""));
    if (folder) setState("expanded", folder, true);
    setTitleFocus(path);
    openCreated(path);
  } catch (e) {
    fail(e);
  }
}

/** Makes a note with the name that was typed and found nothing. */
export async function newNoteNamed(name: string) {
  const folder = targetFolder();
  try {
    const path = await host.noteCreate(join(folder, /\.md$/i.test(name) ? name : `${name}.md`), "");
    if (folder) setState("expanded", folder, true);
    openCreated(path);
  } catch (e) {
    fail(e);
  }
}

/** Makes "Untitled folder" in the target folder and starts renaming it. */
export async function newFolder(folder = targetFolder()) {
  try {
    const path = await firstFree("Untitled folder", async (name) => {
      const p = join(folder, name);
      await host.folderCreate(p);
      return p;
    });
    if (folder) setState("expanded", folder, true);
    setState("cursor", path);
    setRenaming(path);
  } catch (e) {
    fail(e);
  }
}

/** The path a rename field's text means: a name in the same folder, or (with a "/") a
 *  path from the top of the vault. A note keeps ".md" without it being typed. */
export function renameTarget(entry: TreeEntry, typed: string): string | null {
  let name = typed.trim().replace(/^\/+|\/+$/g, "");
  if (!name) return null;
  if (entry.kind === "note" && !/\.md$/i.test(name)) name += ".md";
  return name.includes("/") ? name : join(parentOf(entry.path), name);
}

function reportMove(r: RenameReport, verb: string) {
  setLastRename(r);
  const n = r.rewritten.length;
  const links = n ? ` Links updated in ${n} ${n === 1 ? "note" : "notes"}.` : "";
  const skipped = r.skipped.length ? ` Not updated, edited meanwhile, read-only, only in the cloud or not UTF-8: ${r.skipped.join(", ")}.` : "";
  const unchecked = r.unchecked ? ` Links were not checked in ${r.unchecked} cloud-only ${r.unchecked === 1 ? "note" : "notes"}.` : "";
  setState({ notice: `${verb}.${links}${skipped}${unchecked}`, error: null });
}

async function move(from: string, to: string) {
  await saveOpenNotes();
  const r = await host.pathRename(from, to);
  if (state.cursor === from) setState("cursor", to);
  reportMove(r, parentOf(from) === parentOf(to) ? `Renamed to ${to.split("/").pop()}` : `Moved to ${parentOf(to) || "the top of the folder"}`);
}

/** Renames or moves a note, attachment or folder; links to it follow. */
export async function moveTo(from: string, to: string) {
  if (to === from) return;
  try {
    await move(from, to);
  } catch (e) {
    fail(e);
  }
}

/** The note's title was edited: rename its file in the same folder. Throws the reason on
 *  failure, for the title field to show beside the typed name. */
export async function renameFromTitle(path: string, name: string) {
  if (/[\\/]/.test(name)) throw new Error("A title cannot contain / or \\. Drag the note to move it.");
  const to = (path.includes("/") ? path.slice(0, path.lastIndexOf("/") + 1) : "") + `${name}.md`;
  try {
    await saveOpenNotes();
    const r = await host.pathRename(path, to);
    if (state.cursor === path) setState("cursor", to);
    if (titleFocus() === path) setTitleFocus(null);
    reportMove(r, `Renamed to ${name}`);
  } catch (e) {
    throw new Error(renameProblem(e, to));
  }
}

/** Renames to what was typed in the row's field. With `keepOpen`, a refused name leaves the
 *  field as it is with the reason beside it, and the answer is false. */
export async function commitRename(entry: TreeEntry, typed: string, keepOpen = false): Promise<boolean> {
  const to = renameTarget(entry, typed);
  if (!keepOpen) {
    setRenaming(null);
    if (to) await moveTo(entry.path, to);
    return true;
  }
  try {
    if (to && to !== entry.path) await move(entry.path, to);
  } catch (e) {
    setRenameError(renameProblem(e, to!));
    return false;
  }
  if (renaming() === entry.path) setRenaming(null);
  return true;
}

export async function undoRename() {
  try {
    await saveOpenNotes();
    const r = await host.renameUndo();
    setLastRename(null);
    const [back] = r.moved;
    if (back && state.cursor === back[0]) setState("cursor", back[1]);
    const n = r.rewritten.length;
    setState({ notice: `Moved back.${n ? ` Links restored in ${n} ${n === 1 ? "note" : "notes"}.` : ""}`, error: null });
  } catch (e) {
    fail(e);
  }
}

/** Moves to the vault's .trash folder at once; links to it are left as they are. */
export async function trash(path: string) {
  try {
    // What was typed last goes to the trash with the note.
    await saveOpenNotes();
    const { vaultKey, current } = state;
    const to = await host.pathTrash(path);
    closeTrashed(path);
    setTrashed({
      vaultKey,
      name: to.split("/").pop()!,
      from: path,
      open: current === path || current?.startsWith(`${path}/`) ? current : null,
    });
    setTrashChanges((n) => n + 1);
    setState({ notice: `Moved ${path.split("/").pop()} to the trash.`, error: null });
  } catch (e) {
    fail(e);
  }
}

/** Brings something back from the trash to where it was. Returns its path, or null if it could
 *  not be. */
export async function restore(name: string, from: string | null): Promise<string | null> {
  try {
    const to = await host.trashRestore(name);
    if (lastTrashed()?.name === name) setTrashed(null);
    const moved = from === null || to === from ? ""
      : parentOf(to) === parentOf(from) ? ` ${from.split("/").pop()} is taken.`
        : " Its old folder could not be used.";
    setState({ notice: `Restored ${to.split("/").pop()} to ${parentOf(to) || "the top of the folder"}.${moved}`, error: null });
    return to;
  } catch (e) {
    fail(e);
    return null;
  } finally {
    setTrashChanges((n) => n + 1);
  }
}

/** Takes back the last move to the trash. The note that was open in it opens again. */
export async function undoTrash() {
  const last = lastTrashed();
  if (!last) return;
  const to = await restore(last.name, last.from);
  if (to === null || last.open === null) return;
  const { notice } = state;
  await openBeside(() => openCreated(to + last.open!.slice(last.from.length)));
  setState({ notice });
}

/** The tree cursor's entry, or the open note: what keyboard commands act on. */
export function selected(): TreeEntry | undefined {
  return entryAt(state.cursor) ?? entryAt(state.current);
}
