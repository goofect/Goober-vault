// The pictures a button of a layout can show in place of its words, by the name its file writes
// (REQ-WRK-32). Kept apart from the button so that Arrange can offer the same list.

import type { Component } from "solid-js";
import {
  AlertIcon, ArrangeIcon, BackIcon, BackupIcon, CommandsIcon, DarkLightIcon, ExportIcon, FilesIcon, FolderIcon, ForwardIcon, GoToNoteIcon, GraphicIcon, ImportIcon,
  LibraryIcon, LinkIcon, MoreIcon, NewFolderIcon, NewNoteIcon, NoteIcon, OutlineIcon, PlusIcon, PropertiesIcon, RelationsIcon, SearchIcon,
  SettingsIcon, SidebarIcon, StyleIcon, TableViewIcon, TagIcon, TrashIcon,
} from "../icons";

export const LAYOUT_ICONS: Readonly<Record<string, Component<{ "aria-hidden"?: "true" }>>> = {
  "go-to-note": GoToNoteIcon,
  search: SearchIcon,
  commands: CommandsIcon,
  views: TableViewIcon,
  library: LibraryIcon,
  problems: AlertIcon,
  trash: TrashIcon,
  layout: ArrangeIcon,
  settings: SettingsIcon,
  back: BackIcon,
  forward: ForwardIcon,
  more: MoreIcon,
  plus: PlusIcon,
  "new-note": NewNoteIcon,
  "new-folder": NewFolderIcon,
  note: NoteIcon,
  files: FilesIcon,
  folder: FolderIcon,
  tags: TagIcon,
  outline: OutlineIcon,
  links: LinkIcon,
  relations: RelationsIcon,
  properties: PropertiesIcon,
  style: StyleIcon,
  sidebar: SidebarIcon,
  light: DarkLightIcon,
  backup: BackupIcon,
  import: ImportIcon,
  export: ExportIcon,
  sparkle: GraphicIcon,
};
