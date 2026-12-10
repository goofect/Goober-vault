// Every action is a named command with an optional key. The palette lists this registry.

import { lastRename, newFolder, newNote, selected, setRenaming, trash, undoRename } from "./features/file-tree/actions";
import { backupWorkspace, exportObsidian, importVault, restoreDrafts } from "./features/catalog";
import { toggleSidebar } from "./features/sidebar/Sidebar";
import { openCommandPalette } from "./features/commands/paletteState";
import { pickAndOpenFolder, setState, state } from "./state/vault";
import { notifyAppearanceChanged } from "./state/appearance";
import { errorText, host, type ZoomChange } from "./host";

export interface Command {
  id: string;
  title: string;
  /** "Mod" is Cmd on macOS and Ctrl elsewhere. */
  keys?: string;
  run: () => void;
}

const isMac = navigator.platform.toLowerCase().includes("mac");

function focus(selector: string) {
  document.querySelector<HTMLElement>(selector)?.focus();
}

function toggleTheme() {
  const root = document.documentElement;
  const dark =
    root.dataset.theme === "dark" ||
    (!root.dataset.theme && matchMedia("(prefers-color-scheme: dark)").matches);
  root.dataset.theme = dark ? "light" : "dark";
  notifyAppearanceChanged();
}

function toggleDensity() {
  const root = document.documentElement;
  if (root.dataset.density === "compact") delete root.dataset.density;
  else root.dataset.density = "compact";
  notifyAppearanceChanged();
}

function zoom(change: ZoomChange) {
  host.windowZoom(change).catch((error: unknown) => {
    setState("error", `Zoom could not be saved: ${errorText(error)}`);
  });
}

export const commands: Command[] = [
  { id: "palette.open", title: "Open command palette", keys: "Mod+P", run: openCommandPalette },
  { id: "open-folder", title: "Open folder", keys: "Mod+O", run: () => void pickAndOpenFolder() },
  { id: "search", title: "Search the folder", keys: "Mod+Shift+F", run: () => focus(".search-field") },
  { id: "focus-files", title: "Go to files", keys: "Mod+Shift+E", run: () => focus(".tree") },
  { id: "focus-note", title: "Go to note", keys: "Mod+Shift+N", run: () => focus(".cm-content") },
  { id: "toggle-sidebar", title: "Show or hide the sidebar", keys: "Mod+\\", run: toggleSidebar },
  { id: "show-tags", title: "Show tags", run: () => setState({ sidebarView: "tags", query: "", hits: [] }) },
  { id: "toggle-theme", title: "Switch light and dark", keys: "Mod+Shift+L", run: toggleTheme },
  { id: "toggle-density", title: "Toggle compact density", run: toggleDensity },
  { id: "zoom-in", title: "Zoom in", keys: "Mod+=", run: () => zoom("in") },
  { id: "zoom-out", title: "Zoom out", keys: "Mod+-", run: () => zoom("out") },
  { id: "zoom-reset", title: "Reset zoom", keys: "Mod+0", run: () => zoom("reset") },
  { id: "new-note", title: "New note", keys: "Mod+N", run: () => { if (state.info) void newNote(); } },
  { id: "new-folder", title: "New folder", keys: "Mod+Shift+D", run: () => { if (state.info) void newFolder(); } },
  {
    id: "rename",
    title: "Rename or move",
    keys: "F2",
    run: () => {
      const e = selected();
      if (!e) return;
      setState("cursor", e.path);
      setRenaming(e.path);
    },
  },
  {
    id: "trash",
    title: "Move to trash",
    run: () => {
      const e = selected();
      if (e) void trash(e.path);
    },
  },
  { id: "import-vault", title: "Import a vault into a new folder", run: () => void importVault() },
  { id: "export-obsidian", title: "Export notes for Obsidian", run: () => void exportObsidian() },
  { id: "backup-workspace", title: "Back up this vault's app data", run: () => void backupWorkspace() },
  {
    id: "backup-workspace-drafts",
    title: "Back up this vault's app data with unsaved drafts",
    run: () => void backupWorkspace(true),
  },
  { id: "restore-drafts", title: "Restore unsaved drafts from a backup", run: () => void restoreDrafts() },
  { id: "undo-rename", title: "Undo rename or move", run: () => { if (lastRename()) void undoRename(); } },
];

function matches(keys: string, e: KeyboardEvent): boolean {
  const parts = keys.split("+");
  const key = parts.pop()!.toLowerCase();
  const want = new Set(parts);
  const mod = isMac ? e.metaKey : e.ctrlKey;
  return (
    e.key.toLowerCase() === key &&
    mod === want.has("Mod") &&
    e.shiftKey === want.has("Shift") &&
    e.altKey === want.has("Alt")
  );
}

export function installKeys() {
  const onKeyDown = (e: KeyboardEvent) => {
    const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
    const cmd = typing ? undefined : commands.find((c) => c.keys && matches(c.keys, e));
    if (cmd) {
      e.preventDefault();
      cmd.run();
    }
  };
  window.addEventListener("keydown", onKeyDown);
  return () => window.removeEventListener("keydown", onKeyDown);
}
