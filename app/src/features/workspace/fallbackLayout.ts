import type { LayoutDocument } from "../../host";

export const FALLBACK_LAYOUT_KEY = "fallback";
export const FALLBACK_PANEL_IDS = {
  fileTree: "fallback-file-tree",
  note: "fallback-note",
  record: "fallback-record",
} as const;

export function fallbackLayoutRaw(): unknown {
  return {
    format: 2,
    id: "",
    root: { tabs: [{ kind: "editor" }] },
    docks: {
      left: { tabs: [{ kind: "file_tree" }] },
      right: { tabs: [{ kind: "record", follow_focus: true }] },
    },
  };
}

export function fallbackLayoutDocument(dockSize: number): LayoutDocument {
  return {
    spec: {
      format: 2,
      id: FALLBACK_LAYOUT_KEY,
      name: null,
      root: {
        node_type: "tabs",
        id: "fallback-main-tabs",
        panels: [{
          id: FALLBACK_PANEL_IDS.note,
          name: "Note",
          kind: "editor",
          follow_focus: false,
          raw: { kind: "editor" },
        }],
      },
      docks: [
        {
          id: "left",
          side: "left",
          size: dockSize,
          strip: "folded",
          hidden: false,
          root: {
            node_type: "tabs",
            id: "fallback-left-tabs",
            panels: [{
              id: FALLBACK_PANEL_IDS.fileTree,
              name: "Files",
              kind: "file_tree",
              raw: { kind: "file_tree" },
            }],
          },
        },
        {
          id: "right",
          side: "right",
          size: dockSize,
          strip: "folded",
          hidden: false,
          root: {
            node_type: "tabs",
            id: "fallback-right-tabs",
            panels: [{
              id: FALLBACK_PANEL_IDS.record,
              name: "Properties",
              kind: "record",
              follow_focus: true,
              raw: { kind: "record", follow_focus: true },
            }],
          },
        },
      ],
    },
    hash: FALLBACK_LAYOUT_KEY,
    read_only: true,
    diagnostics: [],
    raw: {},
  };
}
