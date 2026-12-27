export type NewViewKind = "table" | "list" | "board" | "tree" | "graph";

export interface NewView {
  kind: NewViewKind;
  name: string;
  /** Empty for every note. */
  folder: string;
  /** The properties a table or list shows. */
  fields: string[];
  /** The property a board's columns come from. */
  column: string;
  /** The relation a tree or graph follows. */
  relation: string;
}

/** What a view still needs before it can be drawn, or null. */
export function missingAnswer(view: NewView): string | null {
  if (view.kind === "board" && !view.column.trim()) return "Say which property makes the columns.";
  if ((view.kind === "tree" || view.kind === "graph") && !view.relation.trim()) return "Say which relation to follow.";
  return null;
}

/** The `view` block for these answers, as the core's `parse_view_block` reads it. */
export function viewBlockText(view: NewView): string {
  const folder = view.folder.trim().replace(/\/+$/, "");
  const spec: Record<string, unknown> = { kind: view.kind };
  if (view.name.trim()) spec.name = view.name.trim();
  spec.source = folder ? { folder } : "notes";
  if ((view.kind === "table" || view.kind === "list") && view.fields.length) {
    spec.fields = [{ file: "name" }, ...view.fields];
  }
  if (view.kind === "board") spec.column_field = view.column.trim();
  if (view.kind === "tree") spec.tree = { predicate: view.relation.trim() };
  if (view.kind === "graph") spec.edge_predicates = [view.relation.trim()];
  return `\`\`\`view\n${JSON.stringify(spec)}\n\`\`\``;
}
