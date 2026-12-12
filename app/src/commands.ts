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
  {
    id: "layout.edit",
    title: "Edit workspace layout",
    run: () => {
      const layoutId = state.activeLayoutId;
      if (layoutId) window.dispatchEvent(new CustomEvent("workspace:layout-edit", { detail: { layoutId } }));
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

export function commandsForCurrentWorkspace(): Command[] {
  const layoutId = state.activeLayoutId;
  const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
  const baseCommands = layoutId && document
    ? commands
    : commands.filter((command) => command.id !== "layout.edit");
  const dockCommands: Command[] = (layoutId ? document?.spec.docks ?? [] : []).map((dock) => ({
    id: `dock.toggle.${dock.id}`,
    title: `Toggle dock: ${dock.id}`,
    run: () => window.dispatchEvent(new CustomEvent("workspace:toggle-dock", {
      detail: { layoutId, dockId: dock.id },
    })),
  }));
  return [...baseCommands, ...dockCommands];
}

type ResolvedKeyBinding = {
  chord: string;
  command: Command;
  when: string | null;
  layer: "default" | "vault";
  order: number;
};

function normalizeChord(chord: string): string {
  const parts = chord.split("+").map((part) => part.trim().toLowerCase());
  const key = parts.pop() ?? "";
  const modifiers = new Set(parts);
  return [...["mod", "shift", "alt"].filter((modifier) => modifiers.has(modifier)), key].join("+");
}

function resolvedKeyBindings(registry: readonly Command[]): ResolvedKeyBinding[] {
  const byId = new Map(registry.map((command) => [command.id, command]));
  const bindings = new Map<string, ResolvedKeyBinding>();
  let order = 0;
  for (const command of registry) {
    if (!command.keys) continue;
    const chord = normalizeChord(command.keys);
    bindings.set(JSON.stringify([chord, null]), { chord, command, when: null, layer: "default", order: order++ });
  }
  for (const binding of state.keymapFile?.bindings ?? []) {
    const command = byId.get(binding.command);
    if (!command) continue;
    const chord = normalizeChord(binding.chord);
    bindings.set(JSON.stringify([chord, binding.when]), { chord, command, when: binding.when, layer: "vault", order: order++ });
  }
  return [...bindings.values()];
}

function displayChord(chord: string): string {
  return chord.split("+").map((part) => {
    if (part === "mod") return "Mod";
    if (part === "shift") return "Shift";
    if (part === "alt") return "Alt";
    return part.length === 1 ? part.toUpperCase() : `${part[0]?.toUpperCase()}${part.slice(1)}`;
  }).join("+");
}

export function keyLabelsForCommand(commandId: string, registry: readonly Command[] = commandsForCurrentWorkspace()): string[] {
  return [...new Set(resolvedKeyBindings(registry)
    .filter((binding) => binding.command.id === commandId)
    .map((binding) => `${displayChord(binding.chord)}${binding.when ? ` (${binding.when})` : ""}`))];
}

function matches(chord: string, e: KeyboardEvent): boolean {
  const parts = chord.split("+");
  const key = parts.pop();
  if (!key) return false;
  const want = new Set(parts);
  const mod = isMac ? e.metaKey : e.ctrlKey;
  return (
    e.key.toLowerCase() === key &&
    mod === want.has("mod") &&
    e.shiftKey === want.has("shift") &&
    e.altKey === want.has("alt")
  );
}

type ScopeSpecificity = { distance: number; constraints: number; contextRank: number };

function ancestorDistance(target: Element, selector: string, predicate?: (element: Element) => boolean): number | null {
  let current: Element | null = target;
  let distance = 0;
  while (current) {
    if (current.matches(selector) && (!predicate || predicate(current))) return distance;
    current = current.parentElement;
    distance += 1;
  }
  return null;
}

function specificityFor(when: string | null, event: KeyboardEvent): ScopeSpecificity | null {
  if (when === null || when === "global") return { distance: Number.POSITIVE_INFINITY, constraints: 0, contextRank: 0 };
  const target = event.target instanceof Element ? event.target : document.activeElement;
  if (!(target instanceof Element)) return null;

  const conditions = when.split("&&").map((condition) => condition.trim()).filter(Boolean);
  if (conditions.length === 0) return { distance: Number.POSITIVE_INFINITY, constraints: 0, contextRank: 0 };
  const distances: number[] = [];
  let contextRank = 0;
  for (const condition of conditions) {
    let distance: number | null = null;
    if (condition === "editor") {
      distance = ancestorDistance(target, ".cm-editor");
      contextRank = Math.max(contextRank, 4);
    } else if (condition.startsWith("panel:") && condition.length > "panel:".length) {
      const kind = condition.slice("panel:".length);
      distance = ancestorDistance(target, "[data-panel-kind], [data-view-kind]", (element) =>
        element.getAttribute("data-panel-kind") === kind || element.getAttribute("data-view-kind") === kind);
      contextRank = Math.max(contextRank, 3);
    } else if (condition === "palette") {
      distance = ancestorDistance(target, ".command-palette[open]");
      contextRank = Math.max(contextRank, 2);
    } else if (condition === "modal") {
      distance = ancestorDistance(target, "dialog[open], [aria-modal='true']");
      contextRank = Math.max(contextRank, 1);
    } else {
      return null;
    }
    if (distance === null) return null;
    distances.push(distance);
  }
  return {
    // A context rooted closer to the focused target is more specific (editor inside panel).
    distance: Math.min(...distances),
    constraints: conditions.length,
    contextRank,
  };
}

function compareBindings(
  left: ResolvedKeyBinding & { specificity: ScopeSpecificity },
  right: ResolvedKeyBinding & { specificity: ScopeSpecificity },
): number {
  // Sort least-specific first so the final matching binding is the one whose scope
  // contains the focused target most narrowly (editor, then panel, then global).
  return right.specificity.distance - left.specificity.distance
    || left.specificity.constraints - right.specificity.constraints
    || left.specificity.contextRank - right.specificity.contextRank
    || (left.layer === right.layer ? 0 : left.layer === "vault" ? 1 : -1)
    || left.order - right.order;
}

export function installKeys() {
  const onKeyDown = (e: KeyboardEvent) => {
    const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
    const candidates = resolvedKeyBindings(commandsForCurrentWorkspace())
      .filter((binding) => matches(binding.chord, e))
      .map((binding) => ({ ...binding, specificity: specificityFor(binding.when, e) }))
      .filter((binding): binding is ResolvedKeyBinding & { specificity: ScopeSpecificity } => binding.specificity !== null)
      .filter((binding) => !typing || (binding.when !== null && binding.when !== "global"))
      .sort(compareBindings);
    const cmd = candidates.at(-1)?.command;
    if (cmd) {
      e.preventDefault();
      cmd.run();
    }
  };
  window.addEventListener("keydown", onKeyDown);
  return () => window.removeEventListener("keydown", onKeyDown);
}
