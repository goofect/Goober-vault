// App state in one Solid store. Payloads from the core are applied with reconcile(), so
// only the rows that actually changed update in the DOM.

import { batch } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { errorText, host } from "../host";
import type { Diagnostic, Hit, Metrics, Rendered, TreeEntry, VaultEvent, VaultInfo } from "../host";

const LAST_FOLDER = "notes.lastFolder"; // a preference only; the vault holds all content

/** A search hit with a stable key, so reconcile() keeps rows that are still in the results. */
export type SearchRow = Hit & { key: string };
const hitKey = (h: Hit) => `${h.kind}:${h.path}:${h.line ?? ""}`;

interface State {
  info: VaultInfo | null;
  entries: TreeEntry[];
  diagnostics: Diagnostic[];
  // Tree state is keyed by path. Entry ids are positions in the latest walk and shift
  // whenever a file is added or removed, so they must not outlive one snapshot.
  expanded: Record<string, boolean>; // folder path -> open
  cursor: string | null; // path of the tree row with keyboard focus
  current: string | null; // path of the open note
  note: Rendered | null;
  scrollToLine: number | null;
  query: string;
  hits: SearchRow[];
  opening: boolean;
  error: string | null;
  notice: string | null;
  metrics: Metrics | null;
}

export const [state, setState] = createStore<State>({
  info: null,
  entries: [],
  diagnostics: [],
  expanded: {},
  cursor: null,
  current: null,
  note: null,
  scrollToLine: null,
  query: "",
  hits: [],
  opening: false,
  error: null,
  notice: null,
  metrics: null,
});

let idByPath = new Map<string, number>();
let refreshSeq = 0;
let noteSeq = 0;

export async function pickAndOpenFolder() {
  const path = await host.pickFolder();
  if (path) await openFolder(path);
}

export async function openFolder(path: string) {
  setState({ opening: true, error: null, notice: null });
  try {
    await host.vaultOpen(path);
    await refreshVaultSnapshot();
    batch(() => {
      setState({ expanded: {}, cursor: null, current: null, note: null, query: "", hits: [] });
    });
    localStorage.setItem(LAST_FOLDER, path);
  } catch (e) {
    setState("error", errorText(e));
  } finally {
    setState("opening", false);
  }
}

async function refreshVaultSnapshot() {
  const seq = ++refreshSeq;
  try {
    const [info, entries, diagnostics] = await Promise.all([host.vaultInfo(), host.treeList(), host.diagnostics()]);
    if (seq !== refreshSeq) return;
    idByPath = new Map(entries.map((e) => [e.path, e.id]));
    batch(() => {
      setState("info", info);
      setState("entries", reconcile(entries, { key: "path" }));
      setState("diagnostics", reconcile(diagnostics));
    });
  } catch (e) {
    setState("error", errorText(e));
  }
}

export async function handleVaultEvent(event: VaultEvent) {
  if (event.type === "opened") {
    setState("info", event.info);
    if (event.index_rebuilt) setState("notice", `Rebuilt the search index: ${event.index_rebuilt}`);
    await refreshVaultSnapshot();
    return;
  }
  if (event.type === "index_failed") {
    setState("error", event.message);
    return;
  }
  if (event.type === "diagnostics_changed") {
    try {
      setState("diagnostics", reconcile(await host.diagnostics()));
      setState("info", await host.vaultInfo());
    } catch (e) {
      setState("error", errorText(e));
    }
    return;
  }
  if (event.type === "file_renamed" && state.current === event.from) {
    setState("current", event.to);
  } else if (event.type === "file_removed" && state.current === event.path) {
    setState({ current: null, note: null });
  }
  if (event.type === "index_updated") {
    const current = state.current;
    await refreshVaultSnapshot();
    if (state.query.trim()) void runSearch(state.query);
    if (current && state.current === current && idByPath.has(current)) void openNote(current);
  }
}

export async function reopenLastFolder() {
  const last = localStorage.getItem(LAST_FOLDER);
  if (last) await openFolder(last);
}

export async function openNote(path: string, line: number | null = null) {
  const id = idByPath.get(path);
  const entry = id === undefined ? undefined : state.entries[id];
  if (!entry) return;
  if (entry.kind !== "note") {
    setState("notice", `${entry.name} is not a note. Attachments open in a later stage.`);
    return;
  }
  const seq = ++noteSeq;
  try {
    const note = await host.noteRender(path);
    if (seq !== noteSeq) return;
    batch(() => {
      setState({ current: path, note, scrollToLine: line, cursor: entry.path, error: null, notice: null });
      revealInTree(entry);
    });
  } catch (e) {
    setState("error", errorText(e));
  }
}

/** Follows a [[wikilink]] or relative Markdown link from the open note. */
export async function followLink(target: string) {
  const resolved = await host.linkResolve(target);
  if (!resolved) {
    setState("notice", `No note called “${target}” in this folder.`);
  } else {
    await openNote(resolved.path, resolved.line);
    if (resolved.fragment_missing) setState("notice", `The link target “${target}” exists, but its heading or block was not found.`);
  }
}

/** Opens every folder above an entry. Parent ids are only used within this snapshot. */
function revealInTree(entry: TreeEntry) {
  let parent = entry.parent;
  while (parent !== null) {
    const folder = state.entries[parent];
    if (!folder) break;
    setState("expanded", folder.path, true);
    parent = folder.parent;
  }
}

export function setExpanded(path: string, open: boolean) {
  setState("expanded", path, open);
}

let searchSeq = 0;
export async function runSearch(query: string) {
  setState("query", query);
  const seq = ++searchSeq;
  if (!query.trim()) {
    setState("hits", []);
    return;
  }
  try {
    const hits = await host.search(query);
    if (seq === searchSeq) setState("hits", reconcile(hits.map((h) => ({ ...h, key: hitKey(h) })), { key: "key" }));
  } catch (e) {
    setState("error", errorText(e));
  }
}

export async function refreshMetrics() {
  try {
    setState("metrics", await host.metrics());
  } catch {
    /* metrics are informational; a failed read is not worth an error line */
  }
}
