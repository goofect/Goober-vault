// One relation's declaration as the file holds it. Every change keeps the members the panel
// does not know, and removes a member rather than writing an empty one.

export type Entry = Readonly<Record<string, unknown>>;

const isText = (value: unknown): value is string => typeof value === "string";
const object = (value: unknown): Entry | null =>
  value !== null && typeof value === "object" && !Array.isArray(value) ? (value as Entry) : null;

export function parseEntry(source: string): Entry {
  try {
    return object(JSON.parse(source)) ?? {};
  } catch {
    return {};
  }
}

export const text = (entry: Entry, key: string) => (isText(entry[key]) ? (entry[key] as string) : "");

export const flag = (entry: Entry, key: string) => entry[key] === true;

export function names(entry: Entry, key: string): string[] {
  const value = entry[key];
  if (isText(value)) return [value];
  return Array.isArray(value) ? value.filter(isText) : [];
}

export function set(entry: Entry, key: string, value: unknown): Entry {
  const empty = value === undefined || value === null || value === "" || value === false
    || (Array.isArray(value) && value.length === 0)
    || (object(value) !== null && Object.keys(value as object).length === 0);
  if (!empty) return { ...entry, [key]: value };
  const next = { ...entry };
  delete next[key];
  return next;
}

/** The number typed, or nothing for anything that is not one. */
export function typedNumber(raw: string): number | undefined {
  const value = Number(raw);
  return raw.trim() && Number.isFinite(value) ? value : undefined;
}

export const numberText = (entry: Entry, key: string) =>
  typeof entry[key] === "number" ? String(entry[key]) : "";

/** `cardinality: "one"` is the older way to say at most 1. */
export const maxText = (entry: Entry) => numberText(entry, "max") || (entry.cardinality === "one" ? "1" : "");

export function setMax(entry: Entry, raw: string): Entry {
  const max = typedNumber(raw);
  let next = set(entry, "max", max === 1 ? undefined : max);
  if (max === 1) next = set(next, "cardinality", "one");
  // A declared "many" keeps a parent's maximum out, so it goes only when a maximum replaces it.
  else if (next.cardinality === "one" || max !== undefined) next = set(next, "cardinality", undefined);
  return next;
}

/** A depth means nothing without the chain it limits, and the file is refused with one. */
export function setTransitive(entry: Entry, on: boolean): Entry {
  const next = set(entry, "transitive", on);
  return on ? next : set(next, "max_depth", undefined);
}

export const rules = (entry: Entry): [string, Entry][] =>
  Object.entries(object(entry.qualifiers) ?? {}).map(([key, rule]) => [key, object(rule) ?? {}]);

const withRules = (entry: Entry, list: [string, Entry][]): Entry => {
  const next = { ...entry };
  if (list.length) next.qualifiers = Object.fromEntries(list);
  else delete next.qualifiers;
  return next;
};

/** Changes one qualifier rule, or adds it. An empty rule stays: it declares the key. */
export function setRule(entry: Entry, key: string, rule: Entry): Entry {
  const list = rules(entry);
  const at = list.findIndex(([name]) => name === key);
  if (at < 0) list.push([key, rule]);
  else list[at] = [key, rule];
  return withRules(entry, list);
}

export const removeRule = (entry: Entry, key: string) =>
  withRules(entry, rules(entry).filter(([name]) => name !== key));
