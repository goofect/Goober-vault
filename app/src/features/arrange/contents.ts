// What a space can hold: the panel kinds that need nothing chosen, and the saved views of the folder.
// Labels are for the kinds the app supplies (REQ-WRK-03); names come from the person's own files.

import type { LayoutOrnament, SavedViewSpec } from "../../host";
import type { Item, Space } from "./arrangeTree";

export const LABELS: Readonly<Record<string, string>> = {
  editor: "Note",
  file_tree: "Files",
  record: "Properties",
  search: "Search",
  tags: "Tags",
  outline: "Outline",
  links: "Links",
  relations: "Relations",
  trash: "Trash",
  buttons: "Buttons",
  heading: "Heading",
  text: "Text",
  picture: "Picture",
  line: "Line",
  ornament: "Ornament",
  diagnostics: "Problems",
  list: "List",
  table: "Table",
  board: "Board",
  tree: "Tree",
  canvas: "Canvas",
};

/** The drawn shapes the app supplies, by the names a person picks them by. */
export const ORNAMENTS: ReadonlyArray<{ ornament: LayoutOrnament; label: string }> = [
  { ornament: "burst", label: "Starburst" },
  { ornament: "sparkle", label: "Sparkle" },
  { ornament: "curl", label: "Curl" },
  { ornament: "dots", label: "Dots" },
  { ornament: "arch", label: "Arch" },
];

export interface Choice {
  key: string;
  label: string;
  panel: Record<string, unknown>;
}

export const PANEL_CHOICES: readonly Choice[] = [
  { key: "editor", label: LABELS.editor, panel: { kind: "editor" } },
  { key: "file_tree", label: LABELS.file_tree, panel: { kind: "file_tree" } },
  { key: "record", label: LABELS.record, panel: { kind: "record", follow_focus: true } },
  ...["search", "tags", "outline", "links", "relations", "trash"].map((kind) => ({ key: kind, label: LABELS[kind], panel: { kind } })),
  { key: "diagnostics", label: LABELS.diagnostics, panel: { kind: "diagnostics" } },
  { key: "buttons", label: LABELS.buttons, panel: { kind: "buttons", items: [] } },
  { key: "heading", label: LABELS.heading, panel: { kind: "heading", text: "Heading" } },
  { key: "text", label: LABELS.text, panel: { kind: "text", text: "Text" } },
  { key: "picture", label: LABELS.picture, panel: { kind: "picture", image: "" } },
  { key: "line", label: LABELS.line, panel: { kind: "line" } },
  { key: "ornament", label: LABELS.ornament, panel: { kind: "ornament", ornament: "burst" } },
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

/** What a panel is called on the plan: its own name, or else what it shows. */
export function labelOf(item: Item): string {
  const { name, kind, text, image, ornament } = item.panel;
  if (typeof name === "string" && name.trim()) return name.trim();
  if (kind === "heading" && typeof text === "string" && text.trim()) return text.trim();
  if (kind === "text" && typeof text === "string" && text.trim()) {
    const line = text.trim().split("\n")[0];
    return line.length > 24 ? `${line.slice(0, 23)}…` : line;
  }
  if (kind === "picture" && typeof image === "string" && image) return image.slice(image.lastIndexOf("/") + 1);
  if (kind === "ornament") return ORNAMENTS.find((each) => each.ornament === ornament)?.label ?? LABELS.ornament;
  return (typeof kind === "string" && LABELS[kind]) || "Unavailable panel";
}

export function titleOf(space: Space): string {
  if (space.unknown) return "Unavailable part";
  return space.items.length ? space.items.map(labelOf).join(" + ") : "Empty space";
}
