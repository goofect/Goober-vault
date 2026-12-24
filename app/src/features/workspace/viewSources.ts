// Where a view panel may take its items from, as the layout reader accepts them.

export const VIEW_SOURCES = ["view", "folder", "tag", "schema", "expression", "focus"] as const;
export type ViewSourceMode = (typeof VIEW_SOURCES)[number];

/** A board needs a saved view's grouping field. */
export function viewSources(kind: unknown): readonly ViewSourceMode[] {
  return kind === "board" ? ["view"] : VIEW_SOURCES;
}
