// Front matter as properties: reading the YAML a note starts with into rows, and writing
// one row back. Only the YAML people write by hand for properties is understood:
//
//   key: value          text, number, true/false, or empty
//   key: [a, b]         a list on one line
//   key:                a list, one item per line
//     - a
//
// Anything else (nested maps, multi-line strings) is a "complex" property: shown, never
// rewritten. Edits replace only the lines of the property changed, so the rest of the
// front matter keeps its exact bytes.

import type { Text } from "@codemirror/state";

export type PropertyKind = "text" | "number" | "bool" | "list" | "empty" | "complex";

export interface Property {
  key: string;
  kind: PropertyKind;
  /** Text, number, true/false as written (unquoted); the raw YAML for complex ones. */
  value: string;
  items: string[];
  /** A list written on one line (`[a, b]`) rather than one item per line. */
  flow: boolean;
  /** Document offsets: start of the key's line, end of its last line. */
  from: number;
  to: number;
}

export interface FrontMatter {
  properties: Property[];
  /** Start of the closing `---` line: where a new property goes. */
  insertAt: number;
  /** End of the closing `---` line. */
  end: number;
}

const KEY_LINE = /^("(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^\s#:'"][^:]*?):(?:[ \t]+(.*?))?[ \t]*$/;
const LIST_ITEM = /^[ \t]*-(?:[ \t]+(.*?))?[ \t]*$/;

/** Front matter: `---` on the first line, up to the next `---` or `...` line. */
export function readFrontMatter(doc: Text): FrontMatter | null {
  if (doc.lines < 2 || doc.line(1).text.trimEnd() !== "---") return null;
  let closing = 0;
  for (let n = 2; n <= doc.lines; n++) {
    const text = doc.line(n).text.trimEnd();
    if (text === "---" || text === "...") {
      closing = n;
      break;
    }
  }
  if (!closing) return null;

  const properties: Property[] = [];
  let n = 2;
  while (n < closing) {
    const line = doc.line(n);
    if (!line.text.trim() || /^\s*#/.test(line.text)) {
      n++;
      continue;
    }
    // Lines that belong to this property: indented, or `- item`.
    let last = n;
    while (last + 1 < closing && /^([ \t]|-([ \t]|$))/.test(doc.line(last + 1).text)) last++;
    const from = line.from;
    const to = doc.line(last).to;
    const m = KEY_LINE.exec(line.text);
    if (!m) {
      properties.push({ key: line.text.trim(), kind: "complex", value: doc.sliceString(from, to), items: [], flow: false, from, to });
      n = last + 1;
      continue;
    }
    const key = unquote(m[1]);
    const raw = m[2] ?? "";
    const more: string[] = [];
    for (let k = n + 1; k <= last; k++) more.push(doc.line(k).text);

    let prop: Omit<Property, "from" | "to">;
    if (more.length > 0) {
      const items = more.map((l) => LIST_ITEM.exec(l));
      prop =
        raw === "" && items.every(Boolean)
          ? { key, kind: "list", value: "", items: items.map((i) => unquote(i![1] ?? "")), flow: false }
          : { key, kind: "complex", value: doc.sliceString(from, to), items: [], flow: false };
    } else if (raw === "") {
      prop = { key, kind: "empty", value: "", items: [], flow: false };
    } else if (/^\[.*\]$/.test(raw)) {
      prop = { key, kind: "list", value: "", items: splitFlow(raw.slice(1, -1)), flow: true };
    } else if (/^[{|>&*!]/.test(raw) || /\s#/.test(raw.replace(/"(?:[^"\\]|\\.)*"|'(?:[^']|'')*'/g, ""))) {
      prop = { key, kind: "complex", value: doc.sliceString(from, to), items: [], flow: false };
    } else if (/^(true|false)$/i.test(raw)) {
      prop = { key, kind: "bool", value: raw.toLowerCase(), items: [], flow: false };
    } else if (/^-?\d+(\.\d+)?$/.test(raw)) {
      prop = { key, kind: "number", value: raw, items: [], flow: false };
    } else {
      prop = { key, kind: "text", value: unquote(raw), items: [], flow: false };
    }
    properties.push({ ...prop, from, to });
    n = last + 1;
  }
  return { properties, insertAt: doc.line(closing).from, end: doc.line(closing).to };
}

function unquote(s: string): string {
  const t = s.trim();
  if (t.length >= 2 && t.startsWith('"') && t.endsWith('"')) {
    try {
      return JSON.parse(t) as string;
    } catch {
      return t.slice(1, -1);
    }
  }
  if (t.length >= 2 && t.startsWith("'") && t.endsWith("'")) return t.slice(1, -1).replace(/''/g, "'");
  return t;
}

/** Splits `a, "b, c", d` on commas outside quotes. */
function splitFlow(s: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote = "";
  for (const ch of s) {
    if (quote) {
      if (ch === quote) quote = "";
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === ",") {
      out.push(cur);
      cur = "";
      continue;
    }
    cur += ch;
  }
  out.push(cur);
  return out.map(unquote).filter((v) => v !== "");
}

/** A YAML scalar that reads back as this exact string. */
export function yamlScalar(v: string): string {
  const plain =
    v !== "" &&
    v === v.trim() &&
    !/^[-?:,[\]{}#&*!|>'"%@`]/.test(v) &&
    !/: |\s#|[\n\t]/.test(v) &&
    !/:$/.test(v) &&
    !/^(true|false|yes|no|on|off|null|~)$/i.test(v) &&
    !/^[-+]?(\d[\d_]*)?(\.\d+)?([eE][-+]?\d+)?$/.test(v) &&
    !/^0[xo]/i.test(v);
  return plain ? v : JSON.stringify(v);
}

function yamlKey(k: string): string {
  return /^[^\s#:'"[\]{},&*!|>%@`-][^:#]*$/.test(k) && k === k.trim() ? k : JSON.stringify(k);
}

/** The YAML lines for one property, joined with the document's line break. */
export function writeProperty(p: Pick<Property, "key" | "kind" | "value" | "items" | "flow">, lineBreak: string): string {
  const key = yamlKey(p.key);
  switch (p.kind) {
    case "empty":
      return `${key}:`;
    case "bool":
    case "number":
      return `${key}: ${p.value}`;
    case "list":
      if (p.items.length === 0) return `${key}: []`;
      return p.flow
        ? `${key}: [${p.items.map(yamlScalar).join(", ")}]`
        : [`${key}:`, ...p.items.map((i) => `  - ${yamlScalar(i)}`)].join(lineBreak);
    case "text":
      return `${key}: ${yamlScalar(p.value)}`;
    case "complex":
      return p.value;
  }
}

/** The new property after a person typed `input` into its value field. */
export function withValue(p: Property, input: string): Property {
  if (p.kind === "list") {
    return { ...p, items: input.split(",").map((s) => s.trim()).filter(Boolean) };
  }
  if (input.trim() === "") return { ...p, kind: "empty", value: "" };
  if (p.kind === "number" && /^-?\d+(\.\d+)?$/.test(input.trim())) return { ...p, value: input.trim() };
  return { ...p, kind: "text", value: input };
}
