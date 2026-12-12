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

describe("rule line styles", () => {
  it("draws variables on every line of a block and replaces them on the next update", () => {
    const editor = view("one\ntwo\nthree\nfour");
    editor.dispatch({ effects: setRuleLineStyles.of([{ from: 2, to: 3, variables: { "--note-accent": "red" } }]) });
    expect([1, 2, 3, 4].map((line) => lineVariable(editor, line, "--note-accent"))).toEqual(["", "red", "red", ""]);

    editor.dispatch({ effects: setRuleLineStyles.of([{ from: 4, to: 4, variables: { "--note-surface": "white" } }]) });
    expect([1, 2, 3, 4].map((line) => lineVariable(editor, line, "--note-accent"))).toEqual(["", "", "", ""]);
    expect(lineVariable(editor, 4, "--note-surface")).toBe("white");
    editor.destroy();
  });

  it("keeps variables on their block while lines are inserted above it", () => {
    const editor = view("one\ntwo\nthree");
    editor.dispatch({ effects: setRuleLineStyles.of([{ from: 3, to: 3, variables: { "--note-opacity": "0.5" } }]) });
    editor.dispatch({ changes: { from: 0, insert: "new\n" } });
    expect(lineVariable(editor, 4, "--note-opacity")).toBe("0.5");
    expect(lineVariable(editor, 3, "--note-opacity")).toBe("");
    editor.destroy();
  });

  it("ignores lines past the end and keeps the earlier block's value on a shared line", () => {
    const editor = view("one\ntwo");
    editor.dispatch({
      effects: setRuleLineStyles.of([
        { from: 1, to: 9, variables: { "--note-accent": "red" } },
        { from: 2, to: 2, variables: { "--note-accent": "blue", "--note-ink": "black" } },
      ]),
    });
    expect(lineVariable(editor, 2, "--note-accent")).toBe("red");
    expect(lineVariable(editor, 2, "--note-ink")).toBe("black");
    editor.destroy();
  });
});
