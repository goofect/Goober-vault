// The icon of each command that has one, so that the palette, menus and buttons show the same
// picture for the same action. Keyed by command id.

import type { Component } from "solid-js";
import {
  AlertIcon, FilesIcon, FillIcon, FoldIcon, FolderOpenIcon, NewFolderIcon, NewNoteIcon, OutlineIcon,
  RenameIcon, SearchIcon, StyleIcon, TagIcon, TrashIcon, UndoIcon,
  ArrangeIcon, BackupIcon, CommandsIcon, DarkLightIcon, ExportIcon, GoToNoteIcon, ImportIcon, SidebarIcon, ZoomInIcon, ZoomOutIcon,
} from "../icons";

export type CommandIcon = Component<{ "aria-hidden"?: "true" }>;

export const commandIcons: Readonly<Record<string, CommandIcon>> = {
  "palette.open": CommandsIcon,
  "note.open": GoToNoteIcon,
  "open-folder": FolderOpenIcon,
  "create-folder": NewFolderIcon,
  search: SearchIcon,
  "focus-files": FilesIcon,
  "toggle-sidebar": SidebarIcon,
  "show-tags": TagIcon,
  "show-outline": OutlineIcon,
  "toggle-theme": DarkLightIcon,
  "zoom-in": ZoomInIcon,
  "zoom-out": ZoomOutIcon,
  "new-note": NewNoteIcon,
  "new-folder": NewFolderIcon,
  rename: RenameIcon,
  "undo-rename": UndoIcon,
  trash: TrashIcon,
  "show-trash": TrashIcon,
  "undo-trash": UndoIcon,
  "style.maker.open": StyleIcon,
  "layout.style": StyleIcon,
  "layout.fill": FillIcon,
  "layout.fold": FoldIcon,
  "layout.arrange": ArrangeIcon,
  "show-problems": AlertIcon,
  "import-vault": ImportIcon,
  "export-obsidian": ExportIcon,
  "backup-workspace": BackupIcon,
};
