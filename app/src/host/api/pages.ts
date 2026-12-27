// A note's pages and the other folders a note is listed in. Not spread into `host`: the
// screens that need these import them, so most stay out of the entry bundle.

import { invoke } from "@tauri-apps/api/core";
import { read } from "../transport";
import type { NoteFolders, PageOp, SourceEdit } from "../types";

export const pagesApi = {
  /** The edits for one change to a note's pages, on the editor's text. */
  pageEdits: (text: string, change: PageOp) => invoke<SourceEdit[]>("page_edits", { text, change }),
  notePages: (path: string) => read<string[]>("note_pages", { path }),
  noteFolders: () => read<NoteFolders>("note_folders"),
  /** Lists a note in a folder ("" is the top) opening these pages; null takes it out. */
  noteFolderSet: (path: string, folder: string, pages: string[] | null) =>
    invoke<NoteFolders>("note_folder_set", { path, folder, pages }),
  notePageRename: (path: string, from: string, to: string) =>
    invoke<NoteFolders>("note_page_rename", { path, from, to }),
};
