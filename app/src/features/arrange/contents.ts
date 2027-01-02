// What a space can hold: the panel kinds that need nothing chosen, and the saved views of the folder.
// Names are for the kinds the app supplies (REQ-WRK-03); the rest come from the person's own files.

import type { LayoutOrnament, SavedViewSpec } from "../../host";
import type { Item, Space } from "./arrangeTree";

/** The word on each kind's tab, as the core names it (REQ-WRK-05). */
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
  label: "Label",
  property: "Property",
  path: "Path",
  surface: "Surface",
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

export type PieceGroup = "Typography" | "Buttons" | "Fields" | "Navigation" | "Collections" | "Data display" | "Layout" | "Media" | "Your views";

/** One piece in the gallery. `label` is its standard name, one word like the component libraries use,
 *  and `LABELS` holds the plain word that also finds it. */
export interface Piece extends Choice {
  group: PieceGroup;
  /** Shown before "More pieces". */
  common?: boolean;
  /** Words or a drawing: added over the window at this size, and not as a space of its own. */
  size?: { width: number; height: number };
}

/** Every kind the app supplies, by the name it has in the Layout editor, and by a name of its own where
 *  its `form` draws it another way (REQ-WRK-73). Files keep the kind they name. */
const NAMES: Readonly<Record<string, string>> = {
  editor: "NoteEditor",
  file_tree: "FileTree",
  record: "PropertyForm",
  search: "SearchList",
  tags: "TagGroup",
  outline: "OutlineTree",
  links: "LinkList",
  relations: "RelationList",
  trash: "TrashList",
  buttons: "ButtonGroup",
  heading: "Heading",
  text: "Text",
  picture: "Image",
  line: "Separator",
  ornament: "Shape",
  diagnostics: "ProblemList",
  list: "ListView",
  table: "Table",
  board: "Board",
  tree: "TreeView",
  canvas: "GraphView",
  "buttons:filled": "Button",
  "buttons:toggle": "ToggleButton",
  "buttons:switch": "Switch",
  "buttons:link": "Link",
  "buttons:bar": "Toolbar",
  "search:field": "SearchField",
  label: "Label",
  "label:badge": "Badge",
  property: "TextField",
  "property:text": "TextField",
  "property:number": "NumberField",
  "property:date": "DateField",
  "property:select": "Select",
  "property:checkbox": "Checkbox",
  path: "Breadcrumbs",
  surface: "Surface",
};

/** The key a panel has in the gallery: its kind, and how it is drawn. */
const keyOf = ({ kind, form }: Readonly<Record<string, unknown>>) => typeof form === "string" ? `${String(kind)}:${form}` : String(kind);
const nameOf = (panel: Readonly<Record<string, unknown>>) => NAMES[keyOf(panel)] ?? NAMES[String(panel.kind)];

/** `key` is the kind, and the form after a colon where it has one. */
const piece = (key: string, group: PieceGroup, more: Partial<Piece> & { members?: Record<string, unknown> } = {}): Piece => {
  const { members, ...rest } = more;
  const [kind, form] = key.split(":") as [string, string?];
  return { key, label: NAMES[key]!, group, panel: { kind, ...(form && { form }), ...members }, ...rest };
};
const field = (form: string, height = 64) => piece(`property:${form}`, "Fields", { members: { property: "" }, size: { width: 240, height } });

export const PIECES: readonly Piece[] = [
  piece("heading", "Typography", { common: true, members: { text: "Heading" }, size: { width: 320, height: 72 } }),
  piece("text", "Typography", { common: true, members: { text: "Text" }, size: { width: 280, height: 120 } }),
  piece("label", "Typography", { members: { value: "notes" }, size: { width: 160, height: 40 } }),
  piece("buttons", "Buttons", { common: true, members: { items: [{ command: "new-note" }] }, size: { width: 280, height: 56 } }),
  piece("buttons:filled", "Buttons", { members: { items: [{ command: "new-note" }] }, size: { width: 160, height: 56 } }),
  piece("buttons:toggle", "Buttons", { members: { items: [{ command: "side.left" }] }, size: { width: 160, height: 56 } }),
  piece("search:field", "Fields", { size: { width: 280, height: 56 } }),
  field("text"),
  field("number"),
  field("date"),
  field("select"),
  field("checkbox", 48),
  piece("buttons:switch", "Fields", { members: { items: [{ command: "toggle-density" }] }, size: { width: 200, height: 48 } }),
  piece("record", "Fields", { members: { follow_focus: true } }),
  piece("file_tree", "Navigation"),
  piece("outline", "Navigation", { common: true }),
  piece("path", "Navigation", { size: { width: 320, height: 40 } }),
  piece("buttons:link", "Navigation", { members: { items: [{ note: "" }] }, size: { width: 200, height: 40 } }),
  piece("search", "Navigation", { common: true }),
  piece("tags", "Collections"),
  piece("links", "Collections"),
  piece("relations", "Collections"),
  piece("diagnostics", "Collections"),
  piece("trash", "Collections"),
  piece("editor", "Data display"),
  piece("label:badge", "Data display", { members: { value: "problems" }, size: { width: 160, height: 40 } }),
  piece("surface", "Layout", { size: { width: 320, height: 200 } }),
  piece("buttons:bar", "Layout", {
    members: { items: [{ command: "note.back", icon: "back" }, { command: "note.forward", icon: "forward" }, { command: "search", icon: "search" }, { command: "new-note", icon: "plus" }] },
    size: { width: 200, height: 56 },
  }),
  piece("line", "Layout", { size: { width: 320, height: 20 } }),
  piece("picture", "Media", { common: true, members: { image: "" }, size: { width: 280, height: 200 } }),
  piece("ornament", "Media", { members: { ornament: "burst" }, size: { width: 120, height: 120 } }),
];

export function viewChoices(views: readonly SavedViewSpec[]): Piece[] {
  return views.map((view) => {
    const label = view.name || view.id;
    return {
      key: `view:${view.id}`,
      label,
      group: "Your views",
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
  const key = keyOf(panel);
  return PIECES.some((choice) => choice.key === key) ? key : null;
}

/** What a panel's tab says while its file gives it no name, as the core writes it. */
export const tabWord = (kind: unknown): string => (typeof kind === "string" && LABELS[kind]) || "";

/** The pieces that one kind can be drawn as, each by its name and its `form`. */
export const formsOf = (kind: unknown) => PIECES.filter(({ panel }) => panel.kind === kind).map(({ label, panel }) => ({ label, form: panel.form as string | undefined }));

/** What a panel is called in the editor: its own name, or else what it shows. */
export function labelOf(item: Item): string {
  const { name, kind, text, image, ornament, property } = item.panel;
  if (typeof name === "string" && name.trim()) return name.trim();
  if (kind === "heading" && typeof text === "string" && text.trim()) return text.trim();
  if (kind === "property" && typeof property === "string" && property) return property;
  if ((kind === "text" || kind === "label") && typeof text === "string" && text.trim()) {
    const line = text.trim().split("\n")[0];
    return line.length > 24 ? `${line.slice(0, 23)}…` : line;
  }
  if (kind === "picture" && typeof image === "string" && image) return image.slice(image.lastIndexOf("/") + 1);
  if (kind === "ornament") return ORNAMENTS.find((each) => each.ornament === ornament)?.label ?? NAMES.ornament!;
  return (typeof kind === "string" && nameOf(item.panel)) || "Unavailable panel";
}

export function titleOf(space: Space): string {
  if (space.unknown) return "Unavailable part";
  return space.items.length ? space.items.map(labelOf).join(" + ") : "Empty space";
}
