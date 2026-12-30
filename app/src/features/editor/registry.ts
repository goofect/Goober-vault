// Open editors, editors still finishing their last save, and text that could not be
// saved. Nothing here ever asks the person anything: saving is automatic, and text left
// in conflict is kept ("parked") as a draft outside the vault until its note is opened
// again, across note switches, folder switches and quits.

import { createSignal } from "solid-js";
import type { SourceEdit, VaultEvent } from "../../host/types";
import { type DraftStore, hostDrafts } from "./contract";
import { editorSessionKey, type EditorSession, type KeptHistory } from "./session";

interface Entry {
  session: EditorSession;
  refs: number;
  onLastRelease: (session: EditorSession) => Promise<void> | void;
}

const sessions = new Map<string, Entry>();
const live = new Set<EditorSession>();
const closing = new Set<Promise<unknown>>();
/** Sessions whose last view went away and whose final save (or draft) is still settling,
 *  by session key. A session reopened meanwhile waits for it before reading the disk. */
const closingByKey = new Map<string, Promise<unknown>>();
/** Path alias used while an indexed ID is not yet available and while a close settles. */
const closingByPath = new Map<string, Promise<unknown>>();
const focusBySession = new WeakMap<EditorSession, () => void>();
let drafts: DraftStore = hostDrafts;

/** Draft writes and removals run in the order they were asked for, whoever asks. */
let draftQueue: Promise<unknown> = Promise.resolve();
function queued<T>(step: () => Promise<T>): Promise<T> {
  const next = draftQueue.then(step);
  draftQueue = next.catch(() => {});
  return next;
}
const sessionDrafts = {
  put: (path: string, text: string) => queued(() => drafts.put(path, text)),
  remove: (path: string) => queued(() => drafts.remove(path)),
};

/** The draft store is the open vault's: a session of another vault must not touch it. */
let activeVault: () => string | null = () => null;
export function useActiveVault(read: () => string | null): void {
  activeVault = read;
}
const gone = (vaultKey: string) => activeVault() !== null && activeVault() !== vaultKey;

/** Panels holding typing outside an editor session (canvas cards) save it here. */
const flushers = new Set<() => Promise<unknown> | void>();
export function registerFlush(flush: () => Promise<unknown> | void): () => void {
  flushers.add(flush);
  return () => void flushers.delete(flush);
}

/** Parked text whose draft write failed: it is only in memory until a retry stores it. */
const unstored = new Map<string, { path: string; text: string }>();
const takenUnstored = new Map<string, { path: string; text: string }>();

/** Parked notes by vault root and path; the text, or null while it is only in the store. */
const [parked, setParked] = createSignal<ReadonlyMap<string, string | null>>(new Map());
const [sessionRegistryVersion, setSessionRegistryVersion] = createSignal(0);
const key = (scope: string, path: string) => `${scope}\u0000${path}`;
const pathKey = (vaultKey: string, path: string) => JSON.stringify([vaultKey, path]);

/** Where a person was in a note: the selection, and the line at the top of the window with
 *  its distance from the window's edge. */
export interface NotePlace { anchor: number; head: number; top: number; margin: number }

/** What recently closed notes get back when they are opened again, the latest last. */
const kept = new Map<string, { place?: NotePlace; history?: KeptHistory }>();
export const KEPT_NOTES = 20;
function keep(vaultKey: string, path: string, part: { place?: NotePlace; history?: KeptHistory }): void {
  const k = pathKey(vaultKey, path);
  const next = { ...kept.get(k), ...part };
  kept.delete(k);
  kept.set(k, next);
  if (kept.size > KEPT_NOTES) kept.delete(kept.keys().next().value!);
}
export const keepPlace = (vaultKey: string, path: string, place: NotePlace) => keep(vaultKey, path, { place });
export const placeIn = (vaultKey: string, path: string) => kept.get(pathKey(vaultKey, path))?.place;

function activeAtPath(vaultKey: string, path: string): Entry | undefined {
  return [...sessions.values()].find((entry) =>
    entry.session.vaultKey === vaultKey && entry.session.path() === path,
  );
}

/** Reactive lookup for the session that backs a visible record panel. */
export function editorSessionFor(vaultKey: string, path: string): EditorSession | undefined {
  sessionRegistryVersion();
  return activeAtPath(vaultKey, path)?.session;
}

/** Keeps a note's session open while a change made to it elsewhere is prepared, so that
 *  leaving the note meanwhile saves the change with it. Returns the release. */
export function holdEditorSession(vaultKey: string, path: string): () => void {
  const entry = activeAtPath(vaultKey, path);
  return entry ? acquireSession(vaultKey, path, () => entry.session, entry.onLastRelease).release : () => {};
}

/** Reactive list for the vault-global conflicts panel. Removed-note conflicts cannot be
 *  compared against disk and stay in the editor's recovery flow. */
export function conflictedEditorSessions(vaultKey: string): EditorSession[] {
  sessionRegistryVersion();
  return [...live].filter((session) => {
    if (session.vaultKey !== vaultKey) return false;
    const status = session.status();
    return status.kind === "conflict" && status.reason !== "removed";
  });
}

/** Lets a panel return keyboard focus to the editor for the same open note. */
export function registerEditorFocus(session: EditorSession, focus: () => void): () => void {
  focusBySession.set(session, focus);
  return () => {
    if (focusBySession.get(session) === focus) focusBySession.delete(session);
  };
}

export function focusEditorForNote(vaultKey: string, path: string): void {
  const session = activeAtPath(vaultKey, path)?.session;
  if (session) focusBySession.get(session)?.();
}

/** Replaces the host's draft store; for tests. */
export function useDraftStore(store: DraftStore): void {
  drafts = store;
  unstored.clear();
  takenUnstored.clear();
}

/** Acquires the one canonical session for this vault and note entity. */
export function acquireSession(
  vaultKey: string,
  path: string,
  create: () => EditorSession,
  onLastRelease: (session: EditorSession) => Promise<void> | void,
): { session: EditorSession; created: boolean; ready: Promise<void>; release: () => void } {
  let entry = activeAtPath(vaultKey, path);
  const created = !entry;
  const k = entry?.session.registryKey ?? editorSessionKey(vaultKey, path);
  // A new session must not load before the previous one for this note has saved, or it
  // would read the old text (and miss a draft parked by that close).
  const previous = created
    ? closingByKey.get(k) ?? closingByPath.get(pathKey(vaultKey, path))
    : undefined;
  const ready = previous ? previous.then(() => {}, () => {}) : Promise.resolve();
  if (!entry) {
    const session = create();
    session.keepDraftsIn({
      put: (p, text) => (gone(session.vaultKey) ? Promise.resolve() : sessionDrafts.put(p, text)),
      remove: (p) => (gone(session.vaultKey) ? Promise.resolve() : sessionDrafts.remove(p)),
    });
    session.keepHistoryIn({
      put: (p, history) => keep(session.vaultKey, p, { history }),
      take(p) {
        const note = kept.get(pathKey(session.vaultKey, p));
        const history = note?.history;
        if (note) note.history = undefined;
        return history;
      },
    });
    entry = { session, refs: 0, onLastRelease };
    sessions.set(session.registryKey, entry);
    live.add(session);
    const registeredEntry = entry;
    session.setNoteIdentityRegistrar((id) => {
      const before = session.registryKey;
      const after = editorSessionKey(session.vaultKey, session.path(), id);
      const occupied = sessions.get(after);
      if (occupied && occupied !== registeredEntry) return false;
      if (sessions.get(before) === registeredEntry) {
        sessions.delete(before);
        sessions.set(after, registeredEntry);
      }
      return true;
    });
  }
  entry.refs++;
  setSessionRegistryVersion((version) => version + 1);
  let released = false;
  return {
    session: entry.session,
    created,
    ready,
    release() {
      if (released) return;
      released = true;
      const current = sessions.get(entry!.session.registryKey);
      if (current !== entry) return;
      entry!.refs--;
      if (entry!.refs > 0) {
        setSessionRegistryVersion((version) => version + 1);
        return;
      }
      const closedKey = entry!.session.registryKey;
      const closedPathKey = pathKey(entry!.session.vaultKey, entry!.session.path());
      sessions.delete(closedKey);
      live.delete(entry!.session);
      setSessionRegistryVersion((version) => version + 1);
      // Its text was saved or drafted before the vault changed; closing now would write
      // under the same path in the new vault.
      if (gone(entry!.session.vaultKey)) {
        entry!.session.retire();
        return;
      }
      const closed = Promise.resolve().then(() => entry!.onLastRelease(entry!.session));
      closingByKey.set(closedKey, closed);
      closingByPath.set(closedPathKey, closed);
      void closed.finally(() => {
        if (closingByKey.get(closedKey) === closed) closingByKey.delete(closedKey);
        if (closingByPath.get(closedPathKey) === closed) closingByPath.delete(closedPathKey);
      }).catch(() => {});
      trackClosing(closed);
    },
  };
}

/** Keeps a closing editor's last save visible to flushEditors() until it settles. */
export function trackClosing(p: Promise<unknown>): void {
  closing.add(p);
  void p.then(
    () => closing.delete(p),
    () => closing.delete(p),
  );
}

/** Forward every vault event here; each open editor picks out its own note's events. */
export function dispatchToEditors(e: VaultEvent): void {
  for (const s of live) {
    const before = s.registryKey;
    void s.handleEvent(e);
    const after = s.registryKey;
    if (before !== after) {
      const entry = sessions.get(before);
      if (entry?.session === s) {
        sessions.delete(before);
        sessions.set(after, entry);
        setSessionRegistryVersion((version) => version + 1);
      }
    }
  }
}

/** Entry point for a connected CLI Host request. The session performs the clean-state
 *  check and revision-checked write; no open session means there is no view to update. */
export function applyCliPatch(vaultKey: string, path: string, batches: SourceEdit[][]): Promise<void> {
  const entry = activeAtPath(vaultKey, path);
  if (!entry) return Promise.reject(new Error("The note has no open editor session."));
  return entry.session.applyCliPatch(batches);
}

/** Saves every open note, and waits for the saves of those just closed. Done before the
 *  app itself rewrites files (a rename, a migration): the rewrite then starts from the
 *  latest text, and the open editors take the new bytes in as any change on disk. */
export function saveOpenNotes(): Promise<PromiseSettledResult<unknown>[]> {
  return Promise.allSettled([...[...live].map((s) => s.save()), ...closing]);
}

/** Saves every open editor now and waits for every save, including those of editors
 *  just closed. Text that still cannot be saved (a conflict) is written as a draft, and
 *  draft writes already under way are waited for.
 *  Rejects if a draft could not be written: the caller must not let the text go. Call
 *  before the vault changes or the window closes. */
export async function flushEditors(): Promise<void> {
  const settled = [
    ...await Promise.allSettled([...flushers].map(async (flush) => flush())),
    ...await saveOpenNotes(),
    ...await Promise.allSettled([...unstored].map(([k, { path, text }]) =>
      sessionDrafts.put(path, text).then(() => void unstored.delete(k)))),
  ];
  const kept = await Promise.allSettled([...live].map(async (s) => {
    const text = await s.unsavedText();
    if (text === null) return;
    await sessionDrafts.put(s.path(), text);
    s.draftStored();
  }));
  await draftQueue;
  const failed = [...settled, ...kept].find((r) => r.status === "rejected");
  if (failed) throw (failed as PromiseRejectedResult).reason;
}

/** Keeps text that could not be saved: listed at once, written to the draft store. */
export async function park(scope: string, path: string, text: string): Promise<void> {
  const k = key(scope, path);
  setParked((m) => new Map(m).set(k, text));
  try {
    await sessionDrafts.put(path, text);
    unstored.delete(k);
  } catch (error) {
    unstored.set(k, { path, text });
    throw error;
  }
}

/** Lists the open vault's drafts (from earlier sessions) as parked notes. */
export async function loadDrafts(scope: string): Promise<void> {
  const paths = await drafts.list();
  setParked((m) => {
    const next = new Map(m);
    for (const p of paths) if (!next.has(key(scope, p))) next.set(key(scope, p), null);
    return next;
  });
}

/** The text parked for a note, if any, taken off the list (the note is being opened).
 *  The draft itself stays until the note is closed with everything saved. */
export async function takeParked(scope: string, path: string): Promise<string | null> {
  const k = key(scope, path);
  const m = parked();
  if (!m.has(k)) return null;
  const text = m.get(k) ?? (await drafts.read(path));
  // Set aside, not forgotten: a draft that is handed back still needs storing.
  const failed = unstored.get(k);
  if (failed) takenUnstored.set(k, failed);
  unstored.delete(k);
  setParked((cur) => {
    const next = new Map(cur);
    next.delete(k);
    return next;
  });
  return text;
}

/** Puts a taken draft back on the list, when it could not be restored into the editor.
 *  The returned function takes it off again, for when the editor takes it in after all. */
export function returnParked(scope: string, path: string, text: string): () => void {
  const k = key(scope, path);
  setParked((m) => new Map(m).set(k, text));
  const failed = takenUnstored.get(k);
  if (failed) unstored.set(k, failed);
  takenUnstored.delete(k);
  return () => {
    unstored.delete(k);
    setParked((m) => {
      if (m.get(k) !== text) return m;
      const next = new Map(m);
      next.delete(k);
      return next;
    });
  };
}

/** The note was closed with everything saved: its draft is no longer needed. */
export function dropDraft(path: string): Promise<void> {
  return sessionDrafts.remove(path);
}

/** Paths in this vault with parked text, for a list the person can reopen them from. */
export function parkedPaths(scope: string): string[] {
  const prefix = `${scope}\u0000`;
  return [...parked().keys()].filter((k) => k.startsWith(prefix)).map((k) => k.slice(prefix.length));
}
