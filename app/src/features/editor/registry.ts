// Open editors, editors still finishing their last save, and text that could not be
// saved. Nothing here ever asks the person anything: saving is automatic, and text left
// in conflict is kept ("parked") until its note is opened again.

import { createSignal } from "solid-js";
import type { VaultEvent } from "../../host/types";
import type { EditorSession } from "./session";

const live = new Set<EditorSession>();
const closing = new Set<Promise<unknown>>();

/** Unsaved text by vault root, then note path. */
const [parked, setParked] = createSignal<ReadonlyMap<string, string>>(new Map());
const key = (scope: string, path: string) => `${scope}\u0000${path}`;

export function registerSession(s: EditorSession): () => void {
  live.add(s);
  return () => live.delete(s);
}

/** Keeps a closing editor's last save visible to flushEditors() until it settles. */
export function trackClosing(p: Promise<unknown>): void {
  closing.add(p);
  void p.finally(() => closing.delete(p));
}

/** Forward every vault event here; each open editor picks out its own note's events. */
export function dispatchToEditors(e: VaultEvent): void {
  for (const s of live) void s.handleEvent(e);
}

/** Saves every open editor now and waits for every save, including those of editors
 *  that were just closed. Call before the vault changes or the window goes away. */
export async function flushEditors(): Promise<void> {
  await Promise.allSettled([...[...live].map((s) => s.save()), ...closing]);
}

export function park(scope: string, path: string, text: string): void {
  setParked((m) => new Map(m).set(key(scope, path), text));
}

/** Returns and forgets the text parked for a note, if any. */
export function takeParked(scope: string, path: string): string | null {
  const k = key(scope, path);
  const text = parked().get(k);
  if (text === undefined) return null;
  setParked((m) => {
    const next = new Map(m);
    next.delete(k);
    return next;
  });
  return text;
}

/** Paths in this vault with parked text, for a list the person can reopen them from. */
export function parkedPaths(scope: string): string[] {
  const prefix = `${scope}\u0000`;
  return [...parked().keys()].filter((k) => k.startsWith(prefix)).map((k) => k.slice(prefix.length));
}
