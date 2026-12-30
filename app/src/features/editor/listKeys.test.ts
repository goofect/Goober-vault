// @vitest-environment jsdom
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorSelection, EditorState } from "@codemirror/state";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";
import { noteEditorExtensions } from "./extensions";

// jsdom has no layout, so a view that is drawn would fail to measure itself.
Range.prototype.getClientRects = () => [] as unknown as DOMRectList;

let view: EditorView | undefined;
afterEach(() => view?.destroy());

/** Presses keys in a note, where `|` marks the ends of the selection (one `|` is a cursor). */
function press(doc: string, ...keys: string[]): string {
  const [before, inside, after] = doc.split("|") as [string, string, string?];
  view = new EditorView({
    parent: document.body,
    state: EditorState.create({
      doc: before + inside + (after ?? ""),
      selection: EditorSelection.single(before.length, after === undefined ? before.length : before.length + inside.length),
      extensions: noteEditorExtensions({ onEdit() {}, onBlur() {} } as never),
    }),
  });
  for (const name of keys) {
    ensureSyntaxTree(view.state, view.state.doc.length, 5000);
    const key = name.replace("Shift-", "");
    runScopeHandlers(view, new KeyboardEvent("keydown", { key, keyCode: key === "Tab" ? 9 : 13, shiftKey: key !== name } as KeyboardEventInit), "editor");
  }
  const { from, to } = view.state.selection.main;
  const text = view.state.doc.toString();
  return from === to ? `${text.slice(0, from)}|${text.slice(from)}` : `${text.slice(0, from)}|${text.slice(from, to)}|${text.slice(to)}`;
}

/** The note as written after Tab, which Shift+Tab has to bring back. */
function thereAndBack(doc: string): string {
  const there = press(doc, "Tab");
  expect(press(doc, "Tab", "Shift-Tab")).toBe(doc);
  return there;
}

describe("Tab in a list", () => {
  it("puts a numbered item under the one above, counts both lists on, and brings it back", () => {
    expect(thereAndBack("1. a\n2. b|\n3. c\n4. d")).toBe("1. a\n   1. b|\n2. c\n3. d");
    expect(thereAndBack("1. a\n   1. b\n2. c|")).toBe("1. a\n   1. b\n   2. c|");
    expect(thereAndBack("1) a\n2) |")).toBe("1) a\n   1) |");
    expect(thereAndBack("> 1. a\n> 2. b|")).toBe("> 1. a\n>    1. b|");
  });
  it("starts an item where the text above it starts, however wide its number is", () => {
    expect(thereAndBack("9. a\n10. b\n11. c|")).toBe("9. a\n10. b\n    1. c|");
    expect(thereAndBack("1. a\n- b|")).toBe("1. a\n   - b|");
  });
  it("indents bullets and tasks by two spaces, or as the items beside them are", () => {
    expect(thereAndBack("- a\n- b|")).toBe("- a\n  - b|");
    expect(thereAndBack("- [ ] a\n- [ ] b|")).toBe("- [ ] a\n  - [ ] b|");
    expect(thereAndBack("- a\n\t- b\n- c|\n\t- d")).toBe("- a\n\t- b\n\t- c|\n\t\t- d");
  });
  it("takes along what is under an item", () => {
    expect(thereAndBack("1. a\n2. b|\n   more\n\n   - c\n3. d")).toBe("1. a\n   1. b|\n      more\n\n      - c\n2. d");
    // The text of `b` moves by a column when its number gets shorter.
    expect(press("8. x\n9. a|\n10. b\n    - c", "Tab")).toBe("8. x\n   1. a|\n9. b\n   - c");
  });
  it("leaves an item with nothing to go under", () => {
    expect(press("1. a|\n2. b", "Tab")).toBe("1. a|\n2. b");
    expect(press("1. a\n2. b|", "Tab", "Tab", "Tab")).toBe("1. a\n   1. b|");
  });
  it("moves every selected item", () => {
    expect(thereAndBack("1. a\n2. |b\n3. c|\n4. d")).toBe("1. a\n   1. |b\n   2. c|\n2. d");
    expect(press("|1. a\n2. b\n3. c|", "Tab")).toBe("|1. a\n   1. b\n   2. c|");
  });
  it("puts the items below under one that comes out", () => {
    expect(press("1. a\n   1. b|\n   2. c\n   3. d\n2. e", "Shift-Tab")).toBe("1. a\n2. b|\n   1. c\n   2. d\n3. e");
    expect(press("9. a\n   1. b|\n   2. c", "Shift-Tab")).toBe("9. a\n10. b|\n    1. c");
    expect(press("- a\n\t- b|\n\t\t- x\n\t- c", "Shift-Tab")).toBe("- a\n- b|\n\t- x\n\t- c");
  });
  it("indents other text as before", () => {
    expect(press("plain|", "Tab")).toBe("  plain|");
    expect(press("  plain|", "Shift-Tab")).toBe("plain|");
    expect(press("  - a|", "Shift-Tab")).toBe("- a|");
    expect(press("---\ntags:\n- a\n- b|\n---\n", "Tab")).toBe("---\ntags:\n- a\n  - b|\n---\n");
    expect(press("|plain\n\n- a\n- b|", "Tab")).toBe("  |plain\n  \n  - a\n  - b|");
  });
});

describe("Enter on an empty item", () => {
  it("steps out a level at a time, with no gap", () => {
    expect(press("- a\n  - b\n  - |", "Enter")).toBe("- a\n  - b\n- |");
    expect(press("- a\n  - b\n  - |", "Enter", "Enter")).toBe("- a\n  - b\n|");
    expect(press("1. a\n   1. b\n   2. |", "Enter")).toBe("1. a\n   1. b\n2. |");
  });
  it("still continues a list from an item with text", () => {
    expect(press("- a|", "Enter")).toBe("- a\n- |");
  });
});
