import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import { ruleLineAttributes, setRuleLineAttributes } from "./lineAttributes";

function view(doc: string) {
  const parent = document.createElement("div");
  document.body.append(parent);
  return new EditorView({ parent, state: EditorState.create({ doc, extensions: [ruleLineAttributes()] }) });
}

const lineAttribute = (v: EditorView, line: number, name: string) =>
  (v.contentDOM.children[line - 1] as HTMLElement | undefined)?.getAttribute(name) ?? null;

describe("rule line attributes", () => {
  it("draws attributes on every line of a block and replaces them on the next update", () => {
    const v = view("one\ntwo\nthree\nfour");
    v.dispatch({ effects: setRuleLineAttributes.of([{ from: 2, to: 3, attributes: { "data-level": "high" } }]) });
    expect([1, 2, 3, 4].map((line) => lineAttribute(v, line, "data-level"))).toEqual([null, "high", "high", null]);

    v.dispatch({ effects: setRuleLineAttributes.of([{ from: 4, to: 4, attributes: { "data-level": "low" } }]) });
    expect([1, 2, 3, 4].map((line) => lineAttribute(v, line, "data-level"))).toEqual([null, null, null, "low"]);
    v.destroy();
  });

  it("keeps attributes on their block while lines are inserted above it", () => {
    const v = view("one\ntwo\nthree");
    v.dispatch({ effects: setRuleLineAttributes.of([{ from: 3, to: 3, attributes: { "data-stale": "true" } }]) });
    v.dispatch({ changes: { from: 0, insert: "new\n" } });
    expect(lineAttribute(v, 4, "data-stale")).toBe("true");
    expect(lineAttribute(v, 3, "data-stale")).toBeNull();
    v.destroy();
  });

  it("ignores lines past the end and keeps the earlier entry's value on a shared line", () => {
    const v = view("one\ntwo");
    v.dispatch({
      effects: setRuleLineAttributes.of([
        { from: 1, to: 9, attributes: { "data-level": "first" } },
        { from: 2, to: 2, attributes: { "data-level": "second", "data-extra": "x" } },
      ]),
    });
    expect(lineAttribute(v, 2, "data-level")).toBe("first");
    expect(lineAttribute(v, 2, "data-extra")).toBe("x");
    v.destroy();
  });
});
