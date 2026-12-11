// Visual rule attributes (W3.3). The core evaluates `.notes-app/rules/*.toml` and sends
// each query row the attributes that apply to it. Names are vetted `data-*` names and
// values are literals from the rule file, never text from a note. The checks here repeat
// the core's, so nothing else can reach an element even if a row is malformed.

import type { RuleAttribute, RuleEvaluation } from "../../host";

/** Where a rule's attributes may be drawn, as rule files name them. */
export type RuleTarget = "block" | "card" | "graph-node";

const VETTED_NAME = /^data-[a-z0-9][a-z0-9._-]*$/;

/** The core's rule for a rule attribute name: `data-`, lowercase, no trailing or doubled dash. */
export function isVettedAttributeName(name: string): boolean {
  return VETTED_NAME.test(name) && !name.endsWith("-") && !name.includes("--");
}

/** The attributes for one target, ready to spread onto an element. The first attribute
 *  of a name wins; the core already resolved conflicts in rule file order. */
export function ruleAttributes(
  rules: RuleEvaluation | null | undefined,
  target: RuleTarget,
): Record<string, string> {
  const out: Record<string, string> = {};
  for (const attribute of rules?.attributes ?? []) {
    if (!appliesTo(attribute, target) || !isVettedAttributeName(attribute.name)) continue;
    if (typeof attribute.value !== "string" || attribute.name in out) continue;
    out[attribute.name] = attribute.value;
  }
  return out;
}

function appliesTo(attribute: RuleAttribute, target: RuleTarget): boolean {
  return attribute.targets.includes(target);
}
