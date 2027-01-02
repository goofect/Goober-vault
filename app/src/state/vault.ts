// App state in one Solid store. Payloads from the core are applied with reconcile(), so
// only the rows that actually changed update in the DOM.

import { batch } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { errorText, host } from "../host";
import type { Diagnostic, Hit, KeymapFile, LayoutRegistry, Metrics, TreeEntry, VaultEvent, VaultInfo } from "../host";
import { vaultLifecycle } from "./lifecycle";
import { clearExtensions, refreshExtensions } from "../features/extensions/registry";
import { deliverQueryDelta } from "../features/rules";
import { loadActiveTheme } from "../features/theme/apply";
import { parseRef } from "../features/library/refs";
import { openReference } from "../features/library/state";
import { splitRelation } from "../features/editor/typedLink";
import { setConceptCardRequest, setDefineRelationRequest, setDefineTypeRequest } from "../features/definitions/dialogState";
import { refreshThemes } from "../features/theme/themeChoice";

const LAST_FOLDER = "notes.lastFolder"; // a preference only; the vault holds all content

/** A search hit with a stable key, so reconcile() keeps rows that are still in the results. */
export type SearchRow = Hit & { key: string };
const hitKey = (h: Hit) => `${h.kind}:${h.path}:${h.line ?? ""}`;

interface State {
  info: VaultInfo | null;
  vaultKey: string | null;
  entries: TreeEntry[];
  diagnostics: Diagnostic[];
  // Tree state is keyed by path. Entry ids are positions in the latest walk and shift
  // whenever a file is added or removed, so they must not outlive one snapshot.
  expanded: Record<string, boolean>; // folder path -> open
  cursor: string | null; // path of the tree row with keyboard focus
  cursorVia: string | null; // the folder listing that row, when the note lives elsewhere
  via: string | null; // the listing folder the open note was opened from, if any
  current: string | null; // path of the open note; the editor owns its text
  treeParents: { owner: string; note: string; parents: string[] } | null;
  scrollToLine: number | null;
  query: string;
  hits: SearchRow[];
  opening: boolean;
  error: string | null;
  notice: string | null;
  metrics: Metrics | null;
  /** Counts index updates, so views built from the index know to read it again. */
  indexVersion: number;
  /** Changes whenever vault-wide diagnostics may have changed. */
  problemsVersion: number;
  /** Changes when a note path may have changed, so entity-ID references can resolve again. */
  noteIdentityVersion: number;
  /** The latest rename event, for views that need to preserve canonical identity across its paths. */
  lastFileRename: { from: string; to: string; inApp: boolean } | null;
  /** Changes for individual paths whose file or identity resolution was updated. */
  filePathVersion: Record<string, number>;
  /** Current declared layout files, refreshed after watcher events. */
  layoutRegistry: LayoutRegistry | null;
  /** Key bindings declared by the vault, overlaid on the code fallback. */
  keymapFile: KeymapFile | null;
  /** Layout selected for this running workspace; empty selects the code fallback. */
  activeLayoutId: string | null;
  /** Vault key after device-local workspace state has loaded for the status controls. */
  workspaceStateLoadedFor: string | null;
  /** What the sidebar lists when no search is typed. */
  sidebarView: "files" | "tags" | "outline";
  /** The vault is open read-only: no local folder can hold its stores (D66). */
  readOnly: boolean;
}

export const [state, setState] = createStore<State>({
  info: null,
  vaultKey: null,
  entries: [],
  diagnostics: [],
  expanded: {},
  cursor: null,
  cursorVia: null,
  via: null,
  current: null,
  treeParents: null,
  scrollToLine: null,
  query: "",
  hits: [],
  opening: false,
  error: null,
  notice: null,
  metrics: null,
  indexVersion: 0,
  problemsVersion: 0,
  noteIdentityVersion: 0,
  lastFileRename: null,
  filePathVersion: {},
  layoutRegistry: null,
  keymapFile: null,
  activeLayoutId: null,
  workspaceStateLoadedFor: null,
  sidebarView: "files",
  readOnly: false,
});

/** A read refused because another folder opened meanwhile: its answer no longer applies,
 *  and the newer folder's own reads follow. Not an error to show. */
const isVaultChanged = (e: unknown) => (e as { code?: unknown } | null)?.code === "vault_changed";

function showError(e: unknown) {
  if (!isVaultChanged(e)) setState("error", errorText(e));
}

let idByPath = new Map<string, number>();
let treeTimer: ReturnType<typeof setTimeout> | undefined;
let refreshSeq = 0;
let layoutRefreshSeq = 0;
let keymapRefreshSeq = 0;

export async function pickAndOpenFolder() {
  const path = await host.pickFolder();
  if (path) await openFolder(path);
}

export async function createAndOpenFolder() {
  try {
    const path = await host.createFolder();
    if (path) await openFolder(path);
  } catch (e) {
    setState("error", errorText(e));
  }
}

const errorCode = (e: unknown) => (e && typeof e === "object" && "code" in e ? String(e.code) : null);

/** The folder picker for an unusable data folder is offered once per session (D66). A
 *  decline is not stored anywhere, so the next start offers it again. */
let folderPickerOffered = false;

/** Opens a vault, answering the host's questions with the person: which local folder to
 *  keep this device's stores in when the default is unusable (D66), and whether a folder
 *  carrying a known vault ID is a copy or the same vault moved (D67). With no usable
 *  folder the vault opens read-only. Null when they cancel. */
async function openAnswering(
  path: string,
  duplicate?: "copy" | "move",
): Promise<{ info: VaultInfo; vaultKey: string; readOnly: boolean } | null> {
  try {
    return await host.vaultOpen(path, { duplicate });
  } catch (e) {
    const code = errorCode(e);
    if (code === "index_location_needed") {
      if (!folderPickerOffered) {
        folderPickerOffered = true;
        const folder = await host.pickFolder(`${errorText(e)} Choose a local folder for this device's index and drafts`);
        if (folder) {
          try {
            await host.indexLocationSet(folder, path);
            return openAnswering(path, duplicate);
          } catch (chosen) {
            // The chosen folder cannot be used either: open read-only and say why.
            setState("notice", errorText(chosen));
          }
        }
      }
      return host.vaultOpen(path, { readOnly: true });
    }
    if (code === "duplicate_vault_id" && !duplicate) {
      const answer = await host.askCopyOrMove(
        `${errorText(e)}\n\nA copy gets its own identity, index and drafts. A moved vault keeps them.`,
      );
      if (!answer) {
        setState("notice", "The folder was not opened.");
        return null;
      }
      return openAnswering(path, answer);
    }
    throw e;
  }
}

/** From the read-only banner: rescan the vault's files into the in-memory index (D69). */
export async function refreshReadOnly() {
  try {
    await host.vaultRefresh();
  } catch (e) {
    setState("error", errorText(e));
  }
}

/** From the read-only banner: choose a local folder, remember it, and open the vault
 *  again with its stores. */
export async function chooseDataFolder() {
  const root = state.info?.root;
  if (!root) return;
  try {
    const folder = await host.pickFolder("Choose a local folder for this device's index and drafts");
    if (!folder) return;
    await host.indexLocationSet(folder, root);
    await openFolder(root);
  } catch (e) {
    setState("error", errorText(e));
  }
}

/** Recovers an invalid synced identity only after an explicit confirmation (D77). */
export async function backupAndRecreateVaultIdentity() {
  const root = state.info?.root;
  const identityIssue = state.diagnostics.find((issue) => issue.kind === "invalid_vault_identity");
  if (!root || !state.readOnly || !identityIssue) return;
  const confirmed = await host.askYesNo(
    "This will preserve any current vault.json as a backup and write a new vault ID. Drafts and other per-vault state under the old ID will not reattach. Continue?",
    "Back up and recreate vault identity",
  );
  if (!confirmed) return;
  try {
    const backup = await host.vaultIdentityRecreate();
    await openFolder(root);
    if (!state.error) {
      setState(
        "notice",
        backup
          ? `Vault identity recreated. The previous file is backed up at ${backup}.`
          : "Vault identity recreated. The previous ID's per-vault state will not reattach.",
      );
    }
  } catch (e) {
    setState("error", errorText(e));
  }
}

export async function openFolder(path: string) {
  setState({ opening: true, error: null, notice: null });
  try {
    // Close the note and let its save finish while the old vault is still the open one.
    setState("current", null);
    await vaultLifecycle().beforeSwitch();
    const opened = await openAnswering(path);
    if (!opened) return;
    const { info, vaultKey, readOnly } = opened;
    // A dialog opened in the folder before belongs to it.
    setDefineRelationRequest(null);
    setDefineTypeRequest(null);
    setState({ vaultKey, readOnly, layoutRegistry: null, keymapFile: null, activeLayoutId: null, workspaceStateLoadedFor: null });
    await refreshVaultSnapshot();
    await refreshLayouts();
    await refreshKeymap();
    clearExtensions();
    void refreshExtensions();
    void vaultLifecycle().opened(info.root).catch(showError);
    batch(() => {
      setState({ expanded: {}, cursor: null, cursorVia: null, via: null, current: null, treeParents: null, query: "", hits: [] });
    });
    localStorage.setItem(LAST_FOLDER, path);
  } catch (e) {
    setState("error", errorText(e));
  } finally {
    setState("opening", false);
  }
}

/** Re-reads the folder's layouts. The watcher ignores the app's own writes, so whoever writes one calls this. */
export async function refreshLayouts() {
  const vaultKey = state.vaultKey;
  if (!vaultKey) return;
  const seq = ++layoutRefreshSeq;
  try {
    const registry = await host.layoutsList();
    if (seq !== layoutRefreshSeq || state.vaultKey !== vaultKey) return;
    batch(() => {
      // The first list after a folder opens picks the layout the folder names (REQ-WRK-50).
      const first = state.layoutRegistry === null;
      setState("layoutRegistry", registry);
      const named = registry.layouts.find((layout) => layout.spec.id === registry.default);
      if (first && named && state.activeLayoutId === null) setState("activeLayoutId", named.spec.id);
    });
  } catch (e) {
    if (seq === layoutRefreshSeq && state.vaultKey === vaultKey) showError(e);
  }
}

async function refreshKeymap() {
  const vaultKey = state.vaultKey;
  if (!vaultKey) return;
  const seq = ++keymapRefreshSeq;
  try {
    const keymapFile = await host.keymapRead();
    if (seq !== keymapRefreshSeq || state.vaultKey !== vaultKey) return;
    setState("keymapFile", keymapFile);
  } catch (e) {
    if (seq === keymapRefreshSeq && state.vaultKey === vaultKey) showError(e);
  }
}

async function refreshVaultSnapshot() {
  const seq = ++refreshSeq;
  try {
    // One command, one vault session: the tree, totals and issues always match.
    const { info, entries, diagnostics } = await host.vaultSnapshot();
    if (seq !== refreshSeq) return;
    idByPath = new Map(entries.map((e) => [e.path, e.id]));
    batch(() => {
      setState("info", info);
      setState("entries", reconcile(entries, { key: "path" }));
      setState("diagnostics", reconcile(diagnostics));
    });
  } catch (e) {
    showError(e);
  }
}

export async function handleVaultEvent(event: VaultEvent) {
  // Live-query deltas belong to whoever started the query (W3 styles, views).
  if (event.type === "query_updated") {
    deliverQueryDelta(event.delta);
    return;
  }
  if (event.type === "opened") {
    batch(() => {
      setState("info", event.info);
      setState("filePathVersion", {});
      setState("lastFileRename", null);
    });
    if (event.index_rebuilt) setState("notice", `Rebuilt the search index: ${event.index_rebuilt}`);
    await refreshVaultSnapshot();
    return;
  }
  if (event.type === "index_failed") {
    setState("error", event.message);
    return;
  }
  if (event.type === "diagnostics_changed") {
    setState("problemsVersion", (version) => version + 1);
    await refreshVaultSnapshot();
    return;
  }
  if (event.type === "schema_status_updated") {
    setState("problemsVersion", (version) => version + 1);
    return;
  }
  if (event.type === "layouts_changed") {
    setState("problemsVersion", (version) => version + 1);
    await refreshLayouts();
    return;
  }
  if (event.type === "keymap_changed") {
    await refreshKeymap();
    return;
  }
  if (event.type === "themes_changed") {
    // The vault's own stylesheet lives in the themes folder too.
    await Promise.all([
      loadActiveTheme(),
      refreshThemes(),
      import("../features/theme/freeFormCss").then((css) => css.loadFreeFormCss()),
    ]);
    return;
  }
  if (event.type === "file_changed" || event.type === "note_saved") {
    setState("filePathVersion", event.path, (version = 0) => version + 1);
    return;
  }
  // Tree state is keyed by path: follow renames so the cursor and open folders stay.
  if (event.type === "file_renamed") {
    batch(() => {
      if (state.cursor === event.from) setState("cursor", event.to);
      if (state.expanded[event.from]) setState("expanded", event.to, true);
      setState("filePathVersion", event.from, (version = 0) => version + 1);
      setState("filePathVersion", event.to, (version = 0) => version + 1);
      setState("noteIdentityVersion", (version) => version + 1);
      setState("lastFileRename", { from: event.from, to: event.to, inApp: event.in_app });
    });
  }
  // Folders and attachments change the tree without changing the index.
  if (event.type === "file_created" || event.type === "file_removed" || event.type === "file_renamed") {
    if (event.type !== "file_renamed") {
      setState("filePathVersion", event.path, (version = 0) => version + 1);
    }
    clearTimeout(treeTimer);
    treeTimer = setTimeout(() => void refreshVaultSnapshot(), 30);
    return;
  }
  // The open note's own changes, renames and removal are the editor's to handle.
  if (event.type === "index_updated") {
    setState((current) => ({
      indexVersion: current.indexVersion + 1,
      problemsVersion: current.problemsVersion + 1,
    }));
    await refreshVaultSnapshot();
    if (state.query.trim()) void runSearch(state.query);
  }
}

export async function reopenLastFolder() {
  const last = localStorage.getItem(LAST_FOLDER);
  if (last) await openFolder(last);
}

/** Whether the folder's tree has a note at this path. */
export function noteInTree(path: string): boolean {
  const id = idByPath.get(path);
  return id !== undefined && state.entries[id]?.kind === "note";
}

/** `via` is the folder that lists the note, when it is opened from there (REQ-WRK-61). */
export async function openNote(path: string, line: number | null = null, via: string | null = null) {
  const id = idByPath.get(path);
  const entry = id === undefined ? undefined : state.entries[id];
  if (!entry) return;
  if (entry.kind !== "note") {
    if (/\.canvas$/i.test(entry.name)) void import("../features/canvas/transfer").then((m) => m.offerCanvas(entry.path));
    else setState("notice", `${entry.name} is not a note. Attachments open in a later stage.`);
    return;
  }
  // Asking for the same line again must scroll to it again.
  if (line !== null && state.scrollToLine === line) setState("scrollToLine", null);
  batch(() => {
    setState({ current: path, via, scrollToLine: line, cursor: entry.path, cursorVia: via, error: null, notice: null });
    if (via === null) revealInTree(entry);
  });
}

/** Reopens a note that has unsaved text kept from a conflict, even if it is gone from
 *  the tree (deleted or moved on disk): the editor shows the text and the choices. */
export function openUnsaved(path: string) {
  setState({ current: path, via: null, scrollToLine: null, error: null, notice: null });
}

/** A note this app just created: opened at once, before the next tree refresh lists it. */
export function openCreated(path: string) {
  setState({ current: path, via: null, cursor: path, cursorVia: null, scrollToLine: null, error: null, notice: null });
}

/** The editor followed the open note to a new path (renamed or moved on disk). */
export function notePathChanged(path: string) {
  const id = idByPath.get(path);
  const entry = id === undefined ? undefined : state.entries[id];
  batch(() => {
    setState({ current: path, cursor: path });
    if (entry) revealInTree(entry);
  });
}

/** A link written from the note's own folder, with a `./` or `../` step. These are not resolved. */
export const isRelativeLink = (target: string) => /(^|\/)\.{1,2}\//.test(target.split("#", 1)[0]!);

/** Opens the card of the declared concept a `scheme:id` link names. False when none is. */
async function showConcept(link: string): Promise<boolean> {
  const { conceptsApi } = await import("../host/api/concepts");
  // A link that names no concept is followed as any other link.
  const card = await conceptsApi.card(link).catch(() => null);
  if (card) setConceptCardRequest(card);
  return !!card;
}

/** Follows a [[wikilink]] or relative Markdown link from the open note. */
export async function followLink(written: string, onMissing?: () => Promise<void> | void) {
  // A link value can still hold the relation it states: `supports:: Alpha` names Alpha.
  const { target } = splitRelation(written);
  const article = parseRef(target);
  if (article) {
    openReference(article);
    return;
  }
  if (/^[^/:]+:/.test(target) && await showConcept(target)) return;
  if (/^[a-z][a-z0-9+.-]*:/i.test(target)) {
    setState("notice", `Links outside the folder don't open yet: ${target}`);
    return;
  }
  let resolved;
  try {
    resolved = await host.linkResolve(target);
  } catch (e) {
    showError(e);
    return;
  }
  if (!resolved) {
    if (isRelativeLink(target)) {
      // It may name a note that exists, and no note can be created under this name.
      setState("notice", `Links with ./ or ../ don’t open yet: ${target}`);
    } else if (onMissing) {
      try {
        await onMissing();
      } catch (error) {
        showError(error);
      }
    } else {
      setState("notice", `No note called “${target}” in this folder.`);
    }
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

/** Puts the tree cursor on a note's own row, opening the folders above it. */
export function revealNote(path: string) {
  const id = idByPath.get(path);
  const entry = id === undefined ? undefined : state.entries[id];
  if (!entry) return;
  batch(() => {
    setState({ cursor: path, cursorVia: null });
    revealInTree(entry);
  });
}

export function setExpanded(path: string, open: boolean) {
  setState("expanded", path, open);
}

/** Search syntax beyond words: `#tag` (and `tag:tag`) lists notes with that tag or one
 *  nested under it; `[key]` notes with that property, `[key:value]` with that value. */
async function searchFor(query: string): Promise<Hit[]> {
  const asNames = (paths: string[]): Hit[] => paths.map((path) => ({ path, kind: "name", line: null, snippet: "" }));
  const tag = /^(?:#|tag:#?)([^\s#]+)$/.exec(query);
  if (tag) return asNames(await host.tagNotes(tag[1]));
  const prop = /^\[([^\]:]+)(?::\s*([^\]]*))?\]$/.exec(query);
  if (prop) return asNames(await host.propertyNotes(prop[1].trim(), prop[2]?.trim() || undefined));
  return host.search(query);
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
    const hits = await searchFor(query.trim());
    if (seq === searchSeq) setState("hits", reconcile(hits.map((h) => ({ ...h, key: hitKey(h) })), { key: "key" }));
  } catch (e) {
    showError(e);
  }
}

export async function refreshMetrics() {
  try {
    setState("metrics", await host.metrics());
  } catch {
    /* metrics are informational; a failed read is not worth an error line */
  }
}
