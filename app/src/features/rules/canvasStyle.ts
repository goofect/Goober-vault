// Converts the typed rule tokens to the small set of canvas drawing fields. CSS custom
// properties are resolved inside the pane root so theme scopes apply to canvas nodes too.

import type { RuleStyleTokens } from "../../host";
import { ruleStyleVariables, safeRuleStyleText, type RuleTarget } from "./styleTokens";

export interface CanvasStyle {
  fill?: string;
  stroke?: string;
  strokeWidth?: number;
  text?: string;
  opacity?: number;
  strikethrough?: boolean;
  badgeText?: string;
  badgeIcon?: string;
}

export class CanvasStyleTable {
  private readonly cache = new Map<string, CanvasStyle>();

  constructor(private readonly root: HTMLElement) {}

  styleFor(target: RuleTarget, tokens: RuleStyleTokens): CanvasStyle {
    const variables = ruleStyleVariables({ styles: [{ target, set: tokens }], diagnostics: [] }, target);
    const key = JSON.stringify([target, variables]);
    const cached = this.cache.get(key);
    if (cached) return cached;

    const probe = document.createElement("div");
    probe.className = "rule-style-probe";
    probe.setAttribute("aria-hidden", "true");
    probe.style.position = "absolute";
    probe.style.visibility = "hidden";
    probe.style.pointerEvents = "none";
    for (const [property, value] of Object.entries(variables)) probe.style.setProperty(property, value);
    if (variables["--rule-surface"] || variables["--rule-accent"]) {
      probe.style.backgroundColor = "var(--rule-surface, var(--rule-accent, transparent))";
    }
    if (variables["--rule-ink"]) probe.style.color = "var(--rule-ink)";
    if (variables["--rule-border"] || variables["--rule-accent"]) {
      probe.style.borderTopStyle = "solid";
      probe.style.borderTopWidth = "1px";
      probe.style.borderTopColor = "var(--rule-border, var(--rule-accent, transparent))";
    }
    if (variables["--rule-opacity"] !== undefined) probe.style.opacity = "var(--rule-opacity)";
    if (variables["--rule-strikethrough"]) probe.style.textDecorationLine = "var(--rule-strikethrough)";
    this.root.append(probe);
    const computed = getComputedStyle(probe);
    const style: CanvasStyle = {};
    const surface = tokens.surface ?? tokens.accent;
    if (surface && (variables["--rule-surface"] || variables["--rule-accent"])) {
      style.fill = computed.backgroundColor.startsWith("var(") ? surface : computed.backgroundColor;
    }
    if (tokens.ink && variables["--rule-ink"]) {
      style.text = computed.color.startsWith("var(") ? tokens.ink : computed.color;
    }
    if (variables["--rule-border"] || variables["--rule-accent"]) {
      style.stroke = computed.borderTopColor.startsWith("var(") ? tokens.border ?? tokens.accent : computed.borderTopColor;
      style.strokeWidth = Number.parseFloat(computed.borderTopWidth);
    }
    if (variables["--rule-opacity"] !== undefined) {
      const opacity = Number.parseFloat(computed.opacity);
      style.opacity = Number.isFinite(opacity) ? opacity : tokens.opacity;
    }
    if (typeof tokens.strikethrough === "boolean") style.strikethrough = tokens.strikethrough;
    if (safeRuleStyleText(tokens.badge_text)) style.badgeText = tokens.badge_text;
    if (variables["--rule-badge-icon"]) style.badgeIcon = variables["--rule-badge-icon"];
    probe.remove();

    this.cache.set(key, style);
    return style;
  }

  clear(): void {
    this.cache.clear();
  }
}
