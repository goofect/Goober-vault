// Creating, importing, exporting, backing up, renaming, trashing and restoring files.

import { invoke } from "@tauri-apps/api/core";
import type { BackupOptions, BackupReport, DraftRestoreOutcome, ImportReport, RenameReport, TrashEntry } from "../types";

export const filesApi = {
  /** Creates a note (".md" is added if missing); never replaces a file. Returns its path. */
  noteCreate: (path: string, text = "") => invoke<string>("note_create", { path, text }),
  /** Saves a pasted or dropped file next to a note; never replaces a file. Returns its path. */
  attachmentSave: (notePath: string, name: string, bytes: Uint8Array) =>
    invoke<string>("attachment_save", bytes, {
      headers: { "x-note-path": encodeURIComponent(notePath), "x-file-name": encodeURIComponent(name) },
    }),
  vaultImport: (source: string, destination: string) =>
    invoke<ImportReport>("vault_import", { source, destination }),
  vaultExportObsidian: (destination: string) =>
    invoke<ImportReport>("vault_export_obsidian", { destination }),
  vaultBackupWorkspace: (destination: string, options: BackupOptions) =>
    invoke<BackupReport>("vault_backup_workspace", { destination, options }),
  /** Restores unsaved drafts from a backup of this vault; without `confirmed` it only counts them. */
  vaultRestoreDrafts: (backup: string, confirmed: boolean) =>
    invoke<DraftRestoreOutcome>("vault_restore_drafts", { backup, confirmed }),
  folderCreate: (path: string) => invoke<void>("folder_create", { path }),
  /** Renames or moves a note, attachment or folder and rewrites the links to it. */
  pathRename: (from: string, to: string) => invoke<RenameReport>("path_rename", { from, to }),
  /** Undoes the last rename, restoring links in notes not edited since. */
  renameUndo: () => invoke<RenameReport>("rename_undo"),
  /** Moves to the vault's .trash folder. Returns the new path. */
  pathTrash: (path: string) => invoke<string>("path_trash", { path }),
  /** What the .trash folder holds, the last deleted first. */
  trashList: () => invoke<TrashEntry[]>("trash_list"),
  /** Brings back what .trash holds under this name; never replaces a file. Returns its path. */
  trashRestore: (name: string) => invoke<string>("trash_restore", { name }),
};
