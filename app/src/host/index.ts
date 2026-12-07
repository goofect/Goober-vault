// The Host API client: the only module that talks to Tauri. Every screen goes through
// `host`, so the renderer behind it can be swapped without touching the screens.

import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import type { Backlink, CloseRequest, Diagnostic, Hit, HostError, LinkSuggestion, LinkTarget, Metrics, NoteAnchors, NoteSource, NoteState, PropertyKey, RenameReport, Rendered, Revision, SaveOutcome, TagCount, TreeEntry, VaultEvent, VaultInfo } from "./types";

export type * from "./types";

const CLOSE_FLUSH_TIMEOUT_MS = 15_000;
const CLOSE_REQUESTED_EVENT = "host://close-requested";

// Retain the channel for the lifetime of the renderer while Rust holds its callback.
let eventChannel: Channel<VaultEvent> | undefined;

export const host = {
  async pickFolder(): Promise<string | null> {
    const picked = await open({ directory: true, multiple: false, title: "Open folder" });
    return typeof picked === "string" ? picked : null;
  },
  vaultOpen: (path: string) => invoke<VaultInfo>("vault_open", { path }),
  treeList: () => invoke<TreeEntry[]>("tree_list"),
  vaultInfo: () => invoke<VaultInfo>("vault_info"),
  diagnostics: () => invoke<Diagnostic[]>("vault_diagnostics"),
  noteRender: (path: string) => invoke<Rendered>("note_render", { path }),
  noteRead: (path: string) => invoke<NoteSource>("note_read", { path }),
  noteCheck: (path: string, base: Revision) =>
    invoke<NoteState>("note_check", { path, base }),
  noteSave: (path: string, text: string, base: Revision) =>
    invoke<SaveOutcome>("note_save", { path, text, base }),
  draftPut: (path: string, text: string) => invoke<void>("draft_put", { path, text }),
  draftList: () => invoke<string[]>("draft_list"),
  draftRead: (path: string) => invoke<string | null>("draft_read", { path }),
  draftDelete: (path: string) => invoke<void>("draft_delete", { path }),
  /**
   * Registers the UI's bounded save flush for native window-close and app-quit requests.
   * A thrown handler or one that takes more than 15 seconds cancels that close request.
   */
  async onCloseRequested(handler: () => Promise<void>): Promise<() => void> {
    let work: Promise<boolean> | null = null;
    const flush = (): Promise<boolean> => {
      if (!work) {
        const current = Promise.resolve()
          .then(handler)
          .then(() => true, (error: unknown) => {
            console.error("Close was canceled because editor saves did not finish:", error);
            return false;
          });
        work = current.finally(() => { work = null; });
      }

      const current = work!;
      let timer: ReturnType<typeof setTimeout> | undefined;
      const timeout = new Promise<boolean>((resolve) => {
        timer = setTimeout(() => resolve(false), CLOSE_FLUSH_TIMEOUT_MS);
      });
      return Promise.race([current, timeout]).finally(() => {
        if (timer !== undefined) clearTimeout(timer);
      });
    };

    const unlisten = await listen<CloseRequest>(CLOSE_REQUESTED_EVENT, async ({ payload }) => {
      const allow = await flush();
      try {
        await invoke<void>("close_request_complete", { requestId: payload.requestId, allow });
      } catch (error) {
        console.error("Could not finish the close request:", error);
      }
    });

    try {
      await invoke<void>("close_handler_ready", { ready: true });
    } catch (error) {
      unlisten();
      throw error;
    }

    let disposed = false;
    return () => {
      if (disposed) return;
      disposed = true;
      unlisten();
      void invoke<void>("close_handler_ready", { ready: false }).catch((error: unknown) => {
        console.error("Could not unregister the close handler:", error);
      });
    };
  },
  search: (query: string, limit = 200) => invoke<Hit[]>("search", { query, limit }),
  linkResolve: (target: string) => invoke<LinkTarget | null>("link_resolve", { target }),
  linkBacklinks: (path: string) => invoke<Backlink[]>("link_backlinks", { path }),
  assetUrl: (path: string) => invoke<string>("asset_url", { path }),
  /** Creates a note (".md" is added if missing); never replaces a file. Returns its path. */
  noteCreate: (path: string, text = "") => invoke<string>("note_create", { path, text }),
  folderCreate: (path: string) => invoke<void>("folder_create", { path }),
  /** Renames or moves a note, attachment or folder and rewrites the links to it. */
  pathRename: (from: string, to: string) => invoke<RenameReport>("path_rename", { from, to }),
  /** Undoes the last rename, restoring links in notes not edited since. */
  renameUndo: () => invoke<RenameReport>("rename_undo"),
  /** Moves to the vault's .trash folder. Returns the new path. */
  pathTrash: (path: string) => invoke<string>("path_trash", { path }),
  /** Notes to offer while typing `[[query`, by name or alias. */
  linkSuggest: (query: string, limit = 50) => invoke<LinkSuggestion[]>("link_suggest", { query, limit }),
  /** Headings and block IDs of one note, for `[[Note#` and `[[Note#^`. */
  noteAnchors: (path: string) => invoke<NoteAnchors>("note_anchors", { path }),
  tagList: () => invoke<TagCount[]>("tag_list"),
  /** Notes with the tag or a tag nested under it. */
  tagNotes: (tag: string) => invoke<string[]>("tag_notes", { tag }),
  /** Notes whose front matter has `key` (equal to, or for a list containing, `value`). */
  propertyNotes: (key: string, value?: string) => invoke<string[]>("property_notes", { key, value: value ?? null }),
  propertyKeys: () => invoke<PropertyKey[]>("property_keys"),
  propertyValues: (key: string, limit = 100) => invoke<string[]>("property_values", { key, limit }),
  subscribe(onEvent: (e: VaultEvent) => void): Promise<void> {
    eventChannel = new Channel<VaultEvent>();
    eventChannel.onmessage = onEvent;
    return invoke<void>("vault_subscribe", { onEvent: eventChannel });
  },
  uiReady: () => invoke<number>("ui_ready"),
  metrics: () => invoke<Metrics>("metrics"),
};

/** Words for any error the host returns, or anything else thrown. */
export function errorText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as HostError).message);
  return String(e);
}
