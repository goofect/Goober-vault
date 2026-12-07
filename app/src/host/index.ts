// The Host API client: the only module that talks to Tauri. Every screen goes through
// `host`, so the renderer behind it can be swapped without touching the screens.

import { Channel, invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import type { Backlink, Diagnostic, Hit, HostError, LinkTarget, Metrics, NoteSource, NoteState, Rendered, Revision, SaveOutcome, TreeEntry, VaultEvent, VaultInfo } from "./types";

export type * from "./types";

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
  search: (query: string, limit = 200) => invoke<Hit[]>("search", { query, limit }),
  linkResolve: (target: string) => invoke<LinkTarget | null>("link_resolve", { target }),
  linkBacklinks: (path: string) => invoke<Backlink[]>("link_backlinks", { path }),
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
