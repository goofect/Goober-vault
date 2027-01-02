// One schema as its file holds it. Every change keeps the members the form does not show, and the
// order of the properties, which is the order a note's own properties are shown in.

import type { PropertyType } from "../../host";
import { names, set, type Entry } from "../relations/entry";

/** What the type list offers beyond the core's own types. */
export type FieldType = PropertyType | "links";

export const object = (value: unknown): Entry =>
  value !== null && typeof value === "object" && !Array.isArray(value) ? (value as Entry) : {};

/** The schema in a file's text, or null while the text is not a JSON object. */
export function parseSchema(text: string): Entry | null {
  try {
    const value: unknown = JSON.parse(text);
    const schema = object(value);
    return schema === value ? schema : null;
  } catch {
    return null;
  }
}

export const schemaText = (schema: Entry) => `${JSON.stringify(schema, null, 2)}\n`;

export const newSchema = (id: string) => schemaText({
  $schema: "https://json-schema.org/draft/2020-12/schema",
  $id: id,
  type: "object",
  properties: {},
  "x-notes": { match: [] },
});

export const notes = (entry: Entry) => object(entry["x-notes"]);

export const setNotes = (entry: Entry, key: string, value: unknown) =>
  set(entry, "x-notes", set(notes(entry), key, value));

/** The rules that say which notes the schema is for, or null for the older form, which only the
 *  file itself shows. */
export function matches(schema: Entry): Entry[] | null {
  const value = notes(schema).match;
  if (value === undefined) return [];
  return Array.isArray(value) ? value.map(object) : null;
}

export type RuleKind = "property" | "tag" | "folder";

/** What kind of rule this is, or null for one that only the file itself can change. */
export function ruleKind(rule: Entry): RuleKind | null {
  const keys = Object.keys(rule).sort().join();
  if (keys === "equals,property" && typeof rule.equals === "string") return "property";
  return keys === "tag" || keys === "folder" ? keys : null;
}

export const newRule = (kind: RuleKind): Entry => (kind === "property" ? { property: "", equals: "" } : { [kind]: "" });

export const fields = (schema: Entry) => Object.keys(object(schema.properties));
export const field = (schema: Entry, key: string) => object(object(schema.properties)[key]);
export const required = (schema: Entry, key: string) => names(schema, "required").includes(key);

const withFields = (schema: Entry, list: [string, unknown][]): Entry => ({ ...schema, properties: Object.fromEntries(list) });

/** Changes one property, or adds it at the end. */
export const setField = (schema: Entry, key: string, next: Entry): Entry => ({
  ...schema,
  properties: { ...object(schema.properties), [key]: next },
});

export const setRequired = (schema: Entry, key: string, on: boolean) => {
  const others = names(schema, "required").filter((name) => name !== key);
  return set(schema, "required", on ? [...others, key] : others);
};

export const removeField = (schema: Entry, key: string) =>
  withFields(setRequired(schema, key, false), Object.entries(object(schema.properties)).filter(([name]) => name !== key));

export function moveField(schema: Entry, key: string, by: -1 | 1): Entry {
  const list = Object.entries(object(schema.properties));
  const at = list.findIndex(([name]) => name === key);
  const [moved] = list.splice(at, 1);
  if (moved) list.splice(Math.max(0, at + by), 0, moved);
  return withFields(schema, list);
}

/** The type of a property, or null for one that only the file itself can say. */
export function fieldType(entry: Entry): FieldType | null {
  if (Array.isArray(entry.enum)) return "enum";
  const link = (from: Entry) => notes(from).kind === "link";
  switch (entry.type) {
    case "string":
      if (link(entry)) return "link";
      return entry.format === "date" ? "date" : entry.format === "date-time" ? "datetime" : "text";
    case "number":
    case "boolean": return entry.type;
    case "array": return link(object(entry.items)) ? "links" : "list";
    default: return null;
  }
}

const AS_WRITTEN: Record<FieldType, Entry> = {
  text: { type: "string" },
  number: { type: "number" },
  boolean: { type: "boolean" },
  date: { type: "string", format: "date" },
  datetime: { type: "string", format: "date-time" },
  link: { type: "string", "x-notes": { kind: "link" } },
  enum: { type: "string", enum: [] },
  list: { type: "array" },
  links: { type: "array", items: { type: "string", "x-notes": { kind: "link" } } },
};

/** Gives a property another type. What only its old type could use goes with it. */
export function setFieldType(entry: Entry, type: FieldType): Entry {
  const { type: _type, format: _format, enum: _enum, items: _items, default: _default, minimum: _min, maximum: _max,
    "x-notes": _notes, ...rest } = entry;
  const { "x-notes": added, ...written } = AS_WRITTEN[type];
  return set({ ...written, ...rest }, "x-notes", { ...set(notes(entry), "kind", undefined), ...object(added) });
}

export const choices = (entry: Entry) => (Array.isArray(entry.enum) ? entry.enum.map(String) : []);

/** A choice that was a number or a yes or no in the file stays one. */
export const setChoices = (entry: Entry, next: string[]): Entry => {
  const before = Array.isArray(entry.enum) ? (entry.enum as unknown[]) : [];
  return { ...entry, enum: next.map((name) => before.find((value) => String(value) === name) ?? name) };
};

/** The older top-level spelling still loads, and a change writes the newer one. */
export const extended = (schema: Entry) => names(notes(schema), "extends").concat(names(schema, "extends"));
export const setExtended = (schema: Entry, next: string[]) => setNotes(set(schema, "extends", undefined), "extends", next);
