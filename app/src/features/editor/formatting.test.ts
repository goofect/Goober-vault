import { EditorSelection, EditorState } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import { toggleMark, toggleTaskLines } from "./formatting";

/** Runs a command on `doc`, where `|` marks the ends of the selection (one `|` is a cursor). */
function run(command: (view: EditorView) => boolean, doc: string, readOnly = false): string {
  const at = doc.indexOf("|");
  const rest = doc.slice(at + 1).indexOf("|");
  let state = EditorState.create({
    doc: doc.replace(/\|/g, ""),
    selection: EditorSelection.single(at, rest < 0 ? at : at + rest),
    extensions: EditorState.readOnly.of(readOnly),
  });
  command({ get state() { return state; }, dispatch: (spec: object) => { state = state.update(spec).state; } } as unknown as EditorView);
  const { from, to } = state.selection.main;
  const text = state.doc.toString();
  return from === to ? `${text.slice(0, from)}|${text.slice(from)}` : `${text.slice(0, from)}|${text.slice(from, to)}|${text.slice(to)}`;
}

describe("toggleMark", () => {
  const bold = toggleMark("**");
  const italic = toggleMark("*");
  it("wraps and unwraps the selection", () => {
    expect(run(bold, "a |word| b")).toBe("a **|word|** b");
    expect(run(bold, "a **|word|** b")).toBe("a |word| b");
    expect(run(bold, "a |**word**| b")).toBe("a |word| b");
    expect(run(italic, "|word|")).toBe("*|word|*");
    expect(run(italic, "*|word|*")).toBe("|word|");
  });
  it("leaves bold alone when italic is toggled inside it", () => {
    expect(run(italic, "**|word|**")).toBe("***|word|***");
    expect(run(italic, "***|word|***")).toBe("**|word|**");
  });
  it("puts the cursor between new marks and takes them away again", () => {
    expect(run(bold, "a |")).toBe("a **|**");
    expect(run(bold, "a **|**")).toBe("a |");
  });
  it("steps over the closing mark after typing, and leaves no stars behind", () => {
    expect(run(bold, "a **word|**")).toBe("a **word**|");
    expect(run(bold, "a **word |** b")).toBe("a **word **| b");
    expect(run(italic, "* a *word|*")).toBe("* a *word*|");
    expect(run(italic, "***word|***")).toBe("***word*|**");
    expect(run(bold, "***word*|**")).toBe("***word***|");
  });
  it("still opens new marks before marked text", () => {
    expect(run(bold, "|**word**")).toBe("**|****word**");
    expect(run(bold, "**a** |**word**")).toBe("**a** **|****word**");
  });
  it("changes nothing in a read-only note", () => {
    expect(run(bold, "|word|", true)).toBe("|word|");
  });
});

describe("toggleTaskLines", () => {
  it("completes open tasks and reopens complete ones", () => {
    expect(run(toggleTaskLines, "- [ ] one|")).toBe("- [x] one|");
    expect(run(toggleTaskLines, "  1. [x] one|")).toBe("  1. [ ] one|");
    expect(run(toggleTaskLines, "|- [ ] a\n- [x] b\nplain|")).toBe("|- [x] a\n- [ ] b\nplain|");
  });
  it("does nothing on a line with no task", () => {
    expect(run(toggleTaskLines, "- one|")).toBe("- one|");
  });
});
