import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import { ruleLineStyles, setRuleLineStyles } from "./lineStyles";

function view(doc: string) {
  const parent = document.createElement("div");
  document.body.append(parent);
  return new EditorView({ parent, state: EditorState.create({ doc, extensions: [ruleLineStyles()] }) });
}

const lineVariable = (view: EditorView, line: number, name: string) =>
  (view.contentDOM.children[line - 1] as HTMLElement | undefined)?.style.getPropertyValue(name) ?? "";
const lineStyleTags = (view: EditorView, line: number) =>
  (view.contentDOM.children[line - 1] as HTMLElement | undefined)?.getAttribute("data-style");

describe("rule line styles", () => {
  it("draws variables on every line of a block and replaces them on the next update", () => {
    const editor = view("one\ntwo\nthree\nfour");
    editor.dispatch({ effects: setRuleLineStyles.of([{ from: 2, to: 3, variables: { "--rule-accent": "red" } }]) });
    expect([1, 2, 3, 4].map((line) => lineVariable(editor, line, "--rule-accent"))).toEqual(["", "red", "red", ""]);

    editor.dispatch({ effects: setRuleLineStyles.of([{ from: 4, to: 4, variables: { "--rule-surface": "white" } }]) });
    expect([1, 2, 3, 4].map((line) => lineVariable(editor, line, "--rule-accent"))).toEqual(["", "", "", ""]);
    expect(lineVariable(editor, 4, "--rule-surface")).toBe("white");
    editor.destroy();
  });

  it("keeps variables on their block while lines are inserted above it", () => {
    const editor = view("one\ntwo\nthree");
    editor.dispatch({ effects: setRuleLineStyles.of([{ from: 3, to: 3, variables: { "--rule-opacity": "0.5" } }]) });
    editor.dispatch({ changes: { from: 0, insert: "new\n" } });
    expect(lineVariable(editor, 4, "--rule-opacity")).toBe("0.5");
    expect(lineVariable(editor, 3, "--rule-opacity")).toBe("");
    editor.destroy();
  });

  it("emits style tags on tag-only block lines and removes the attribute when cleared", () => {
    const editor = view("one\ntwo\nthree");
    editor.dispatch({ effects: setRuleLineStyles.of([{ from: 2, to: 2, variables: {}, styleTags: "block focus" }]) });
    expect(lineStyleTags(editor, 2)).toBe("block focus");
    expect(lineStyleTags(editor, 1)).toBeNull();

    editor.dispatch({ effects: setRuleLineStyles.of([]) });
    expect(lineStyleTags(editor, 2)).toBeNull();
    editor.destroy();
  });

  it("ignores lines past the end and keeps the earlier block's value on a shared line", () => {
    const editor = view("one\ntwo");
    editor.dispatch({
      effects: setRuleLineStyles.of([
        { from: 1, to: 9, variables: { "--rule-accent": "red" } },
        { from: 2, to: 2, variables: { "--rule-accent": "blue", "--rule-ink": "black" } },
      ]),
    });
    expect(lineVariable(editor, 2, "--rule-accent")).toBe("red");
    expect(lineVariable(editor, 2, "--rule-ink")).toBe("black");
    editor.destroy();
  });
});
