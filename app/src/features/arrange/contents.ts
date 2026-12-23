// What a space can hold: the panel kinds that need nothing chosen, and the saved views of the folder.
// Labels are for the kinds the app supplies (REQ-WRK-03); names come from the person's own files.

import type { SavedViewSpec } from "../../host";
import type { Item, Space } from "./arrangeTree";

const LABELS: Readonly<Record<string, string>> = {
  editor: "Note",
  file_tree: "Files",
  record: "Properties",
  search: "Search",
  tags: "Tags",
  outline: "Outline",
  links: "Links",
  buttons: "Buttons",
  heading: "Heading",
  diagnostics: "Problems",
  list: "List",
  table: "Table",
  board: "Board",
  tree: "Tree",
  canvas: "Canvas",
};

export interface Choice {
  key: string;
  label: string;
  panel: Record<string, unknown>;
}

export const PANEL_CHOICES: readonly Choice[] = [
  { key: "editor", label: LABELS.editor, panel: { kind: "editor" } },
  { key: "file_tree", label: LABELS.file_tree, panel: { kind: "file_tree" } },
  { key: "record", label: LABELS.record, panel: { kind: "record", follow_focus: true } },
  ...["search", "tags", "outline", "links"].map((kind) => ({ key: kind, label: LABELS[kind], panel: { kind } })),
  { key: "diagnostics", label: LABELS.diagnostics, panel: { kind: "diagnostics" } },
  { key: "buttons", label: LABELS.buttons, panel: { kind: "buttons", items: [] } },
  { key: "heading", label: LABELS.heading, panel: { kind: "heading", text: "Heading" } },
];

export function viewChoices(views: readonly SavedViewSpec[]): Choice[] {
  return views.map((view) => {
    const label = view.name || view.id;
    return {
      key: `view:${view.id}`,
      label,
      panel: view.kind === "graph"
        ? { kind: "canvas", name: label, view: view.id }
        : { kind: view.kind, name: label, source: { view: view.id } },
    };
  });
}

/** Which choice a panel is, or null for one set up by hand (a pinned note, a folder list). */
export function choiceOf(panel: Readonly<Record<string, unknown>>): string | null {
  const { kind, source, view, target } = panel;
  if (target !== undefined) return null;
  if (kind === "canvas" && typeof view === "string") return `view:${view}`;
  if (source !== undefined) {
    const viewId = source !== null && typeof source === "object" ? (source as Record<string, unknown>).view : undefined;
    return typeof viewId === "string" ? `view:${viewId}` : null;
  }
  return PANEL_CHOICES.some((choice) => choice.key === kind) ? String(kind) : null;
}

export function labelOf(item: Item): string {
  const { name, kind, text } = item.panel;
  if (typeof name === "string" && name.trim()) return name.trim();
  if (kind === "heading" && typeof text === "string" && text.trim()) return text.trim();
  return (typeof kind === "string" && LABELS[kind]) || "Unavailable panel";
}

export function titleOf(space: Space): string {
  if (space.unknown) return "Unavailable part";
  return space.items.length ? space.items.map(labelOf).join(" + ") : "Empty space";
}
