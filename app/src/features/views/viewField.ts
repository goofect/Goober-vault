import type { FormulaValue, QueryRow, SavedViewField } from "../../host";

function displayValue(value: unknown): string {
  if (value === null || value === undefined) return "—";
  if (Array.isArray(value)) return value.map(displayValue).join(", ");
  if (typeof value === "object") return JSON.stringify(value) ?? String(value);
  return String(value);
}

function displayFormula(value: FormulaValue): string {
  switch (value.type) {
    case "null": return "—";
    case "list": return value.value.map(displayFormula).join(", ");
    default: return String(value.value);
  }
}

export function fileName(path: string): string {
  const leaf = path.split("/").at(-1) ?? path;
  return leaf.replace(/\.md$/i, "");
}

/** The folder a note is in, or nothing for one at the top: the part its name does not say. */
export function folderName(path: string): string {
  return path.split("/").slice(0, -1).join("/");
}

/** The fields a row draws beside its title: the title and the folder already say name and path. */
export function besideName(fields: readonly SavedViewField[]): SavedViewField[] {
  return fields.filter((field) => typeof field === "string" || (field.file !== "name" && field.file !== "path"));
}

export function fieldKey(field: SavedViewField): string {
  return typeof field === "string" ? field : `file:${field.file}`;
}

export function fieldLabel(field: SavedViewField): string {
  return typeof field === "string" ? field : field.file;
}

export function fieldValue(row: QueryRow, field: SavedViewField): string {
  if (typeof field !== "string") {
    switch (field.file) {
      case "name": return fileName(row.note);
      case "path": return row.note;
      case "modified": return row.modified === null ? "—" : new Date(row.modified).toLocaleString();
    }
  }
  const formula = row.formulas[field];
  if (formula) return displayFormula(formula.value);
  const property = row.properties.find((candidate) => candidate.key === field);
  if (!property) return "—";
  return property.conflicted ? "Conflict" : displayValue(property.value);
}
