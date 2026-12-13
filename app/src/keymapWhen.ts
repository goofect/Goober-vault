type SimpleAtomKind = "selection" | "dirty" | "clean";
type Atom = { kind: "panel" | "schema"; value: string; negated: boolean }
  | { kind: SimpleAtomKind; negated: boolean };

export type KeymapFocusContext = {
  panel?: string;
  schemas?: readonly string[];
  selection?: boolean;
  dirty?: boolean;
  clean?: boolean;
};

function parse(source: string): Atom[] | null {
  if (!source.trim()) return null;
  const atoms: Atom[] = [];
  for (const clause of source.split("&&")) {
    let value = clause.trim();
    const negated = value.startsWith("!");
    if (negated) value = value.slice(1);
    if (!value || /[\s&|!()]/.test(value)) return null;

    if (value === "selection" || value === "dirty" || value === "clean") {
      atoms.push({ kind: value as SimpleAtomKind, negated });
      continue;
    }
    const separator = value.indexOf(":");
    const kind = value.slice(0, separator);
    const target = value.slice(separator + 1);
    if ((kind !== "panel" && kind !== "schema") || separator < 0 || !target) return null;
    atoms.push({ kind, value: target, negated });
  }
  return atoms.length ? atoms : null;
}

function matchesAtom(atom: Atom, context: KeymapFocusContext): boolean {
  switch (atom.kind) {
    case "panel": return context.panel === atom.value;
    case "schema": return context.schemas?.includes(atom.value) ?? false;
    case "selection": return context.selection === true;
    case "dirty": return context.dirty === true;
    case "clean": return context.clean === true;
  }
}

export function keymapSpecificity(when: string | null): number | null {
  return when === null ? 0 : parse(when)?.length ?? null;
}

export function matchesKeymapWhen(when: string | null, context: KeymapFocusContext): boolean {
  if (when === null) return true;
  const atoms = parse(when);
  return atoms !== null && atoms.every((atom) =>
    atom.negated ? !matchesAtom(atom, context) : matchesAtom(atom, context));
}
