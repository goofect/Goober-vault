// `[[name:: target]]` states the relation `name` to `target` (REQ-ONT-35). The same split as
// the core's `split_relation`; both are held to spec/obsidian-syntax.json.

const TYPED = /^([\p{Alphabetic}\p{N}_ -]+)::\s*/u;

export interface TypedTarget {
  relation: string | null;
  target: string;
  /** How many characters of the input stand before the target. */
  prefix: number;
}

/** Splits what stands between `[[` and `]]`, or a link value without its brackets. */
export function splitRelation(inner: string): TypedTarget {
  const m = TYPED.exec(inner);
  const relation = m?.[1].trim();
  const rest = m ? inner.slice(m[0].length) : "";
  if (!m || !relation || !rest.trim() || rest.startsWith("|") || rest.startsWith("\\|")) {
    return { relation: null, target: inner, prefix: 0 };
  }
  return { relation, target: rest, prefix: m[0].length };
}
