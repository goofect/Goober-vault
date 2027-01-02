// The layout the app opens with. It is an ordinary layout file that ships with the app, so Arrange
// shows it, and can make, every part of it (REQ-WRK-04, REQ-WRK-68).

import type { LayoutButton, LayoutDocument, LayoutNode, LayoutPanelEntry } from "../../host";
import { tabWord } from "../arrange/contents";
import defaultLayout from "./defaultLayout.json";
import type { Keep } from "./fitSizes";

export const FALLBACK_LAYOUT_KEY = "fallback";
export const FALLBACK_PANEL_IDS = {
  fileTree: "fallback-file-tree",
  note: "fallback-note",
} as const;

type Raw = { tabs: Record<string, unknown>[]; keep?: Keep } | { type: string; weights: number[]; children: Raw[] };

const PANEL_IDS: Readonly<Record<string, string>> = { editor: FALLBACK_PANEL_IDS.note, file_tree: FALLBACK_PANEL_IDS.fileTree };

/** What the core makes of a node of a layout file, for the few kinds the default uses. */
function node(raw: Raw, id: string): LayoutNode {
  if ("tabs" in raw) {
    return {
      node_type: "tabs",
      id: `${id}-tabs`,
      ...(raw.keep ? { keep: raw.keep } : {}),
      panels: raw.tabs.map((panel) => {
        const kind = String(panel.kind);
        return { follow_focus: false, ...panel, id: PANEL_IDS[kind] ?? `${id}-${kind}`, name: tabWord(kind), raw: panel } as unknown as LayoutPanelEntry;
      }),
    };
  }
  return {
    node_type: "split",
    id,
    direction: raw.type as "row" | "column",
    children: raw.children.map((child, index) => ({ weight: raw.weights[index] ?? null, node: node(child, `${id}-${index}`) })),
  };
}

/** The ID that the space at this path of the file has in the window. */
export const fallbackSpaceId = (path: readonly (string | number)[]): string =>
  [path[0] === "docks" ? "fallback" : "fallback-main", ...path.slice(1).filter((part) => part !== "children"), "tabs"].join("-");

const panelOf = (kind: string) => {
  const find = (raw: Raw): Record<string, unknown> | undefined =>
    "tabs" in raw ? raw.tabs.find((panel) => panel.kind === kind) : raw.children.map(find).find(Boolean);
  return find(defaultLayout.root as Raw) ?? find(defaultLayout.docks.left as Raw);
};

/** The menus on the folder's name and over a note, where a layout does not name its own. */
export const FOLDER_MENU = panelOf("file_tree")!.menu as readonly LayoutButton[];
export const NOTE_MENU = panelOf("editor")!.menu as readonly LayoutButton[];

/** A copy, so that what is made from it can be changed. */
export const fallbackLayoutRaw = (): unknown => structuredClone(defaultLayout);

export function fallbackLayoutDocument(dockSize: number): LayoutDocument {
  return {
    spec: {
      format: 2,
      id: FALLBACK_LAYOUT_KEY,
      name: null,
      root: node(defaultLayout.root as Raw, "fallback-main"),
      docks: [{ id: "left", side: "left", size: dockSize, strip: "folded", hidden: false, root: node(defaultLayout.docks.left as Raw, "fallback-left") }],
    },
    hash: FALLBACK_LAYOUT_KEY,
    read_only: true,
    diagnostics: [],
    raw: {},
  };
}
