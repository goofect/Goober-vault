// W3 style tokens are mapped through this fixed table. Rule files cannot pick DOM
// attribute names or CSS properties, and the browser repeats the core's value checks.

import type { RuleEvaluation, RuleStyleTokens } from "../../host";

export type RuleTarget = "note" | "block" | "row" | "card" | "node";

const STRING_PROPERTIES = [
  ["accent", "--rule-accent"],
  ["surface", "--rule-surface"],
  ["ink", "--rule-ink"],
  ["border", "--rule-border"],
  ["badge_text", "--rule-badge-text"],
  ["badge_icon", "--rule-badge-icon"],
] as const satisfies ReadonlyArray<readonly [keyof RuleStyleTokens, string]>;
const STYLE_TAG_PATTERN = /^[a-z][a-z0-9-]{0,31}$/;

export function safeRuleStyleText(value: unknown): value is string {
  if (typeof value !== "string" || !value.trim() || value.length > 256) return false;
  const folded = value.toLowerCase();
  return !/[\p{Cc};{}\\]/u.test(value)
    && !folded.includes("url(")
    && !folded.includes("expression(")
    && !folded.includes("!important");
}

/** Return only the fixed CSS variables for one exact target. */
export function ruleStyleVariables(
  rules: RuleEvaluation | null | undefined,
  target: RuleTarget,
): Record<string, string> {
  const tokens = rules?.styles.find((style) => style.target === target)?.set;
  if (!tokens) return {};

  const variables: Record<string, string> = {};
  for (const [token, property] of STRING_PROPERTIES) {
    const value = tokens[token];
    if (safeRuleStyleText(value)) {
      variables[property] = token === "badge_text" ? `"${value.replaceAll('"', '\\"')}"` : value;
    }
  }
  if (typeof tokens.opacity === "number" && Number.isFinite(tokens.opacity) && tokens.opacity >= 0 && tokens.opacity <= 1) {
    variables["--rule-opacity"] = String(tokens.opacity);
  }
  if (typeof tokens.strikethrough === "boolean") {
    variables["--rule-strikethrough"] = tokens.strikethrough ? "line-through" : "none";
  }
  return variables;
}

/** Space-separated, validated value for an item's data-style attribute. */
export function safeRuleStyleTags(value: unknown): string | undefined {
  if (!Array.isArray(value)) return undefined;
  const tags: string[] = [];
  for (const tag of value) {
    if (
      typeof tag !== "string"
      || !STYLE_TAG_PATTERN.test(tag)
      || /[^a-z0-9-]/.test(tag)
      || tags.includes(tag)
    ) continue;
    if (tags.length === 8) break;
    tags.push(tag);
  }
  return tags.length ? tags.join(" ") : undefined;
}

export function ruleStyleTags(
  rules: RuleEvaluation | null | undefined,
  target: RuleTarget,
): string | undefined {
  return safeRuleStyleTags(rules?.styles.find((style) => style.target === target)?.set.style_tag);
}

/** Fixed custom-property declaration string for CodeMirror's line decoration. */
export function ruleStyleAttribute(variables: Record<string, string>): string {
  return Object.entries(variables).map(([property, value]) => `${property}: ${value}`).join(";");
}
