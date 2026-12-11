import { describe, expect, it } from "vitest";
import type { RuleEvaluation } from "../../host";
import { isVettedAttributeName, ruleAttributes } from "./attributes";

const evaluation = (attributes: RuleEvaluation["attributes"]): RuleEvaluation => ({ attributes, diagnostics: [] });

describe("rule attributes", () => {
  it("accepts only the core's vetted data attribute names", () => {
    expect(isVettedAttributeName("data-level")).toBe(true);
    expect(isVettedAttributeName("data-a.b_c-d")).toBe(true);
    for (const name of ["level", "data-", "data-Level", "data--x", "data-x-", "data-x y", "onclick", "style"]) {
      expect(isVettedAttributeName(name)).toBe(false);
    }
  });

  it("returns the attributes for one target and drops anything unvetted", () => {
    const rules = evaluation([
      { name: "data-level", value: "high", rule_id: "a", targets: ["block", "card"] },
      { name: "data-stale", value: "true", rule_id: "b", targets: ["card"] },
      { name: "style", value: "color: red", rule_id: "c", targets: ["block"] },
      { name: "data-level", value: "low", rule_id: "d", targets: ["block"] },
    ]);
    expect(ruleAttributes(rules, "block")).toEqual({ "data-level": "high" });
    expect(ruleAttributes(rules, "card")).toEqual({ "data-level": "high", "data-stale": "true" });
    expect(ruleAttributes(rules, "graph-node")).toEqual({});
  });

  it("gives nothing for a row without rules", () => {
    expect(ruleAttributes(undefined, "block")).toEqual({});
    expect(ruleAttributes(null, "card")).toEqual({});
  });
});
