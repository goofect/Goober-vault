import { afterEach, describe, expect, it } from "vitest";
import type { RuleEvaluation } from "../../host";
import { ruleAttributes } from "./attributes";
import { CanvasStyleTable } from "./canvasStyle";

function pane(css: string) {
  const style = document.createElement("style");
  style.textContent = css;
  document.head.append(style);
  const root = document.createElement("div");
  root.className = "pane-root";
  document.body.append(root);
  return { root, style };
}

afterEach(() => {
  document.head.querySelectorAll("style").forEach((node) => node.remove());
  document.body.innerHTML = "";
});

describe("the attribute-to-style table", () => {
  it("reads what the stylesheet draws for the same attributes a block or card would carry", () => {
    const { root } = pane(`
      [data-level="high"] { background-color: rgb(200, 0, 0); color: rgb(255, 255, 255); }
      [data-stale="true"] { opacity: 0.5; border-top: 3px solid rgb(0, 0, 200); }
    `);
    const table = new CanvasStyleTable(root);
    expect(table.styleFor("graph-node", { "data-level": "high" })).toEqual({
      fill: "rgb(200, 0, 0)",
      text: "rgb(255, 255, 255)",
    });
    expect(table.styleFor("graph-node", { "data-stale": "true" })).toEqual({
      opacity: 0.5,
      stroke: "rgb(0, 0, 200)",
      strokeWidth: 3,
    });
  });

  it("gives nothing for attributes the stylesheet does not style, and leaves no probe behind", () => {
    const { root } = pane(`[data-level="high"] { background-color: rgb(200, 0, 0); }`);
    const table = new CanvasStyleTable(root);
    expect(table.styleFor("graph-node", { "data-level": "low" })).toEqual({});
    expect(root.children.length).toBe(0);
  });

  it("ignores unvetted names and lets a target-specific rule apply", () => {
    const { root } = pane(`
      [data-rule-target="graph-node"][data-level="high"] { background-color: rgb(0, 128, 0); }
      [style-x] { background-color: rgb(1, 2, 3); }
    `);
    const table = new CanvasStyleTable(root);
    expect(table.styleFor("graph-node", { "data-level": "high", "style-x": "1" })).toEqual({ fill: "rgb(0, 128, 0)" });
    expect(table.styleFor("card", { "data-level": "high" })).toEqual({});
  });

  it("caches answers until cleared", () => {
    const { root, style } = pane(`[data-level="high"] { background-color: rgb(200, 0, 0); }`);
    const table = new CanvasStyleTable(root);
    expect(table.styleFor("graph-node", { "data-level": "high" }).fill).toBe("rgb(200, 0, 0)");
    style.textContent = `[data-level="high"] { background-color: rgb(0, 0, 200); }`;
    expect(table.styleFor("graph-node", { "data-level": "high" }).fill).toBe("rgb(200, 0, 0)");
    table.clear();
    expect(table.styleFor("graph-node", { "data-level": "high" }).fill).toBe("rgb(0, 0, 200)");
  });

  it("gives a block and a graph node with the same rule the same attributes and the same style", () => {
    const { root } = pane(`[data-level="high"] { background-color: rgb(200, 0, 0); }`);
    const rules: RuleEvaluation = {
      attributes: [{ name: "data-level", value: "high", rule_id: "level", targets: ["block", "graph-node"] }],
      diagnostics: [],
    };
    const block = ruleAttributes(rules, "block");
    const node = ruleAttributes(rules, "graph-node");
    expect(node).toEqual(block);
    const element = document.createElement("div");
    for (const [name, value] of Object.entries(block)) element.setAttribute(name, value);
    root.append(element);
    expect(new CanvasStyleTable(root).styleFor("graph-node", node).fill).toBe(getComputedStyle(element).backgroundColor);
  });
});
