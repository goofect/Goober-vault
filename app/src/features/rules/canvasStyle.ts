// The shared attribute-to-style table (W3.4). A canvas cannot use CSS, so a canvas pane
// asks what the stylesheet would draw for an element with the same rule attributes and
// gets plain values back. The person's `user-override` CSS stays the one place that maps
// attributes to visuals, so a block, a card and a graph node with the same attributes
// look alike, and theme scopes apply because the probe sits inside the pane's root.

import type { RuleTarget } from "./attributes";
import { isVettedAttributeName } from "./attributes";

/** What a canvas draws for one element. A field is present only when the rule
 *  attributes changed it from the unstyled element, so a canvas keeps its own default. */
export interface CanvasStyle {
  fill?: string;
  stroke?: string;
  strokeWidth?: number;
  text?: string;
  opacity?: number;
  fontWeight?: string;
}

/** Each canvas field and the computed CSS property it reads. This is the whole table. */
export const STYLE_TABLE: ReadonlyArray<readonly [keyof CanvasStyle, string]> = [
  ["fill", "background-color"],
  ["stroke", "border-top-color"],
  ["strokeWidth", "border-top-width"],
  ["text", "color"],
  ["opacity", "opacity"],
  ["fontWeight", "font-weight"],
];

const NUMERIC = new Set<keyof CanvasStyle>(["strokeWidth", "opacity"]);
/** A border's colour follows the text colour by default, so a stroke counts only when
 *  the stylesheet draws a border at all. */
const BORDER = new Set<keyof CanvasStyle>(["stroke", "strokeWidth"]);

function read(style: CSSStyleDeclaration): Record<string, string> {
  const values = Object.fromEntries(STYLE_TABLE.map(([, property]) => [property, style.getPropertyValue(property).trim()]));
  values["border-top-style"] = style.getPropertyValue("border-top-style").trim();
  return values;
}

const drawsBorder = (values: Record<string, string>) => !["", "none", "hidden"].includes(values["border-top-style"]!);

/** Answers style questions for one pane. Results are cached by target and attributes
 *  until `clear()`, which a pane calls when its theme or appearance changes. */
export class CanvasStyleTable {
  private readonly cache = new Map<string, CanvasStyle>();

  constructor(private readonly root: HTMLElement) {}

  styleFor(target: RuleTarget, attributes: Record<string, string>): CanvasStyle {
    const names = Object.keys(attributes).filter(isVettedAttributeName).sort();
    const key = JSON.stringify([target, names.map((name) => [name, attributes[name]])]);
    const cached = this.cache.get(key);
    if (cached) return cached;

    const probe = (withAttributes: boolean) => {
      const element = document.createElement("div");
      element.className = "rule-style-probe";
      element.setAttribute("data-rule-target", target);
      element.setAttribute("aria-hidden", "true");
      element.style.position = "absolute";
      element.style.visibility = "hidden";
      element.style.pointerEvents = "none";
      if (withAttributes) for (const name of names) element.setAttribute(name, attributes[name]!);
      return element;
    };
    const plain = probe(false);
    const styled = probe(true);
    this.root.append(plain, styled);
    const base = read(getComputedStyle(plain));
    const ruled = read(getComputedStyle(styled));
    plain.remove();
    styled.remove();

    const style: CanvasStyle = {};
    for (const [field, property] of STYLE_TABLE) {
      if (BORDER.has(field) && !drawsBorder(ruled)) continue;
      const value = ruled[property];
      if (!value || value === base[property]) continue;
      if (NUMERIC.has(field)) {
        const number = Number.parseFloat(value);
        if (Number.isFinite(number)) (style as Record<string, number>)[field] = number;
      } else {
        (style as Record<string, string>)[field] = value;
      }
    }
    this.cache.set(key, style);
    return style;
  }

  clear(): void {
    this.cache.clear();
  }
}
