// Every action is a named command with an optional key. The palette lists this registry.

import { lastRename, newFolder, newNote, selected, setRenaming, trash, undoRename } from "./features/file-tree/actions";
import { backupWorkspace, exportObsidian, importVault, restoreDrafts } from "./features/catalog";
import { toggleSidebar } from "./features/sidebar/Sidebar";
import { openCommandPalette } from "./features/commands/paletteState";
import { editorSessionFor } from "./features/editor/registry";
import { pickAndOpenFolder, setState, state } from "./state/vault";
import { notifyAppearanceChanged } from "./state/appearance";
import { errorText, host, type ZoomChange } from "./host";
import { EditorView } from "@codemirror/view";
import { keymapSpecificity, matchesKeymapWhen, type KeymapFocusContext } from "./keymapWhen";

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

/** `applies` says whether an unbinding with that `when` removes built-in defaults here. */
function resolvedKeyBindings(
  registry: readonly Command[],
  applies: (when: string | null) => boolean = (when) => when === null,
): ResolvedKeyBinding[] {
  const byId = new Map(registry.map((command) => [command.id, command]));
  const bindings = new Map<string, ResolvedKeyBinding>();
  let order = 0;
  for (const command of registry) {
    if (!command.keys) continue;
    const chord = normalizeChord(command.keys);
    bindings.set(JSON.stringify([chord, null]), { chord, command, when: null, layer: "default", order: order++ });
  }
  for (const binding of state.keymapFile?.bindings ?? []) {
    if (binding.command === null || binding.command.startsWith("-")) {
      const chord = normalizeChord(binding.chord);
      const id = binding.command?.slice(1);
      if (!applies(binding.when)) continue;
      for (const [key, bound] of bindings) {
        if (bound.layer === "default" && bound.chord === chord && (id === undefined || bound.command.id === id)) {
          bindings.delete(key);
        }
      }
      continue;
    }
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

function focusContextFor(event: KeyboardEvent): KeymapFocusContext {
  const target = event.target instanceof Element ? event.target : document.activeElement;
  const element = target instanceof HTMLElement ? target : null;
  // A pane that shows one note marks it; anywhere else the focused note is the open one.
  const note = element?.closest<HTMLElement>("[data-note-path]")?.dataset.notePath ?? state.current;
  const status = note && state.vaultKey ? editorSessionFor(state.vaultKey, note)?.status().kind : undefined;
  const context: KeymapFocusContext = {
    has_active_note: note !== null,
    is_dirty: ["dirty", "saving", "conflict", "error"].includes(status ?? ""),
  };
  const schema = [...document.querySelectorAll<HTMLElement>("[data-schema-id]")]
    .find((pane) => pane.dataset.notePath === note)?.dataset.schemaId;
  if (schema) context.schema = schema;
  if (!element) return context;

  const editor = EditorView.findFromDOM(element);
  const panel = element.closest<HTMLElement>("[data-view-kind]")?.dataset.viewKind
    ?? element.closest<HTMLElement>("[data-panel-kind]")?.dataset.panelKind
    ?? (editor ? "editor" : undefined);
  if (panel) context.panel = panel;
  if (editor) {
    context.editor_mode = "live_preview";
    context.has_selection = !editor.state.selection.main.empty;
  }
  return context;
}

function compareBindings(
  left: ResolvedKeyBinding & { specificity: number },
  right: ResolvedKeyBinding & { specificity: number },
): number {
  return (left.layer === right.layer ? 0 : left.layer === "vault" ? 1 : -1)
    || left.specificity - right.specificity
    || left.order - right.order;
}

export function installKeys() {
  const onKeyDown = (e: KeyboardEvent) => {
    const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
    const context = focusContextFor(e);
    const candidates = resolvedKeyBindings(commandsForCurrentWorkspace(), (when) => matchesKeymapWhen(when, context))
      .filter((binding) => matches(binding.chord, e))
      .map((binding) => ({ ...binding, specificity: keymapSpecificity(binding.when) }))
      .filter((binding): binding is ResolvedKeyBinding & { specificity: number } =>
        binding.specificity !== null && matchesKeymapWhen(binding.when, context))
      .filter((binding) => !typing || binding.when !== null)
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
