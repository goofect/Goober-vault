// Opening a vault, its snapshot, tree, diagnostics and note identities.

import { invoke } from "@tauri-apps/api/core";
import { read, adopt, generation, localToday } from "../transport";
import type { Diagnostic, EmbedLoad, NoteIdentityReview, NoteName, OpenedVault, TreeEntry, VaultInfo, VaultSnapshot, WorkspaceConflict, WorkspaceProblem } from "../types";

export const vaultApi = {
  /** Remembers a local folder for this device's index and drafts (D66). */
  /** Remembers a local folder for this device's stores; refused inside `vault` (D66). */
  /** Rescans the open vault's files; Refresh in a read-only vault (D69). */
  vaultRefresh: () => invoke<void>("vault_refresh"),
  /** Explicitly backs up a bad vault.json and assigns a new ID (D77). */
  vaultIdentityRecreate: () => invoke<string | null>("vault_identity_recreate", { generation }),
  indexLocationSet: (path: string, vault?: string) =>
    invoke<void>("index_location_set", { path, vault: vault ?? null }),
  /** Opens a vault. `readOnly` opens it with an in-memory index and nothing written, for
   *  when no local folder can hold its stores (D66). */
  async vaultOpen(
    path: string,
    options: { duplicate?: "copy" | "move"; readOnly?: boolean } = {},
  ): Promise<{ info: VaultInfo; vaultKey: string; readOnly: boolean }> {
    const opened = await invoke<OpenedVault>("vault_open", {
      path,
      duplicate: options.duplicate ?? null,
      readOnly: options.readOnly ?? false,
    });
    adopt(opened.generation);
    return { info: opened.info, vaultKey: opened.vault_key, readOnly: opened.read_only };
  },
  /** Tree, totals and diagnostics, read together from one vault session. */
  vaultSnapshot: () => read<VaultSnapshot>("vault_snapshot"),
  treeList: () => read<TreeEntry[]>("tree_list"),
  vaultInfo: () => read<VaultInfo>("vault_info"),
  diagnostics: () => read<Diagnostic[]>("vault_diagnostics"),
  workspaceProblems: () => read<WorkspaceProblem[]>("workspace_problems", { today: localToday() }),
  workspaceConflicts: () => read<WorkspaceConflict[]>("workspace_conflicts"),
  noteIdentityReviews: () => read<NoteIdentityReview[]>("note_identity_reviews"),
  noteIdentityId: (path: string) => read<string | null>("note_identity_id", { path }),
  noteName: (path: string) => read<NoteName | null>("note_name", { path }),
  noteSchemaIds: (path: string) => read<string[]>("note_schema_ids", { path }),
  noteIdentityPath: (noteId: string) => read<string | null>("note_identity_path", { noteId }),
  noteIdentityRelink: (fromPath: string, toPath: string) =>
    invoke<string>("note_identity_relink", { fromPath, toPath }),
  /** An embed's target and, for a note, its rendering, from one vault session. */
  embedLoad: (target: string, currentPath: string) => read<EmbedLoad | null>("embed_load", { target, currentPath }),
};
