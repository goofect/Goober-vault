import { describe, expect, it } from "vitest";
import type { RuleEvaluation } from "../../host";
import { ruleStyleAttribute, ruleStyleTags, ruleStyleVariables, safeRuleStyleText } from "./styleTokens";

const evaluation = (styles: RuleEvaluation["styles"]): RuleEvaluation => ({ styles, diagnostics: [] });

describe("typed rule styles", () => {
  it("maps the exact target's closed token set to fixed custom properties", () => {
    const rules = evaluation([
      {
        target: "row",
        set: {
          accent: "var(--color-danger)",
          surface: "white",
          ink: "#111",
          border: "red",
          badge_text: "P1",
          badge_icon: "flag",
          opacity: 0.5,
          strikethrough: true,
        },
      },
      { target: "card", set: { accent: "blue" } },
    ]);
    expect(ruleStyleVariables(rules, "row")).toEqual({
      "--rule-accent": "var(--color-danger)",
      "--rule-surface": "white",
      "--rule-ink": "#111",
      "--rule-border": "red",
      "--rule-badge-text": '"P1"',
      "--rule-badge-icon": "flag",
      "--rule-opacity": "0.5",
      "--rule-strikethrough": "line-through",
    });
    expect(ruleStyleVariables(rules, "card")).toEqual({ "--rule-accent": "blue" });
    expect(ruleStyleVariables(rules, "node")).toEqual({});
  });

  it("emits only the selected target's valid style tags and omits the value when absent", () => {
    const rules = evaluation([
      { target: "row", set: { style_tag: ["dense", "pinned"] } },
      { target: "card", set: { style_tag: ["board"] } },
    ]);
    expect(ruleStyleTags(rules, "row")).toBe("dense pinned");
    expect(ruleStyleTags(rules, "card")).toBe("board");
    expect(ruleStyleTags(evaluation([{ target: "block", set: {} }]), "block")).toBeUndefined();
    expect(ruleStyleTags(undefined, "note")).toBeUndefined();
  });

  it("drops malformed, duplicate, and excess host tags at the renderer boundary", () => {
    const tags = ["alpha", "bad_name", "beta", "alpha", "linebreak\n", "éclair", "gamma", "delta", "epsilon", "zeta", "eta", "theta", "iota"];
    const rules = evaluation([{ target: "node", set: { style_tag: tags } as never }]);
    expect(ruleStyleTags(rules, "node")).toBe("alpha beta gamma delta epsilon zeta eta theta");
    expect(ruleStyleTags(evaluation([{ target: "node", set: { style_tag: [] } }]), "node")).toBeUndefined();
  });

  it("rejects unsafe or malformed host values and serializes only custom properties", () => {
    const rules = evaluation([{
      target: "block",
      set: {
        accent: "red; color: blue",
        surface: "url(https://example.invalid/x)",
        ink: "var(--safe-ink)",
        opacity: 3,
        strikethrough: false,
      },
    } as never]);
    const variables = ruleStyleVariables(rules, "block");
    expect(variables).toEqual({ "--rule-ink": "var(--safe-ink)", "--rule-strikethrough": "none" });
    expect(ruleStyleAttribute(variables)).toBe("--rule-ink: var(--safe-ink);--rule-strikethrough: none");
  });

  it("returns no variables when the row has no styles", () => {
    expect(ruleStyleVariables(undefined, "block")).toEqual({});
    expect(ruleStyleVariables(null, "note")).toEqual({});
  });

  it("checks plain text tokens before renderers use them", () => {
    expect(safeRuleStyleText("P1")).toBe(true);
    expect(safeRuleStyleText("x; color: red")).toBe(false);
  });
});
