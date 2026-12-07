// Every action is a named command with an optional key. Whether a command palette lists
// them is a design decision pending from Claude Design (docs/design-request.md).

import { pickAndOpenFolder } from "./state/vault";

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
}

export const commands: Command[] = [
  { id: "open-folder", title: "Open folder", keys: "Mod+O", run: () => void pickAndOpenFolder() },
  { id: "search", title: "Search the folder", keys: "Mod+Shift+F", run: () => focus(".search-field") },
  { id: "focus-files", title: "Go to files", keys: "Mod+Shift+E", run: () => focus(".tree") },
  { id: "focus-note", title: "Go to note", keys: "Mod+Shift+N", run: () => focus(".cm-content") },
  { id: "toggle-theme", title: "Switch light and dark", keys: "Mod+Shift+L", run: toggleTheme },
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
  window.addEventListener("keydown", (e) => {
    const cmd = commands.find((c) => c.keys && matches(c.keys, e));
    if (cmd) {
      e.preventDefault();
      cmd.run();
    }
  });
}
