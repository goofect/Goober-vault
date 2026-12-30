// @vitest-environment jsdom
import { deleteCharBackward, deleteCharForward, indentMore, insertNewline, moveLineDown, selectAll } from "@codemirror/commands";
import type { EditorState as State } from "@codemirror/state";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";
import { fromDisk, noteEditorExtensions } from "./extensions";
import { fromSession } from "./session";

const inert = () => {};
const views: EditorView[] = [];
afterEach(() => { for (const view of views.splice(0)) view.destroy(); });

function open(doc: string, anchor = 0): EditorView {
  const view = new EditorView({
    parent: document.body,
    state: EditorState.create({
      extensions: noteEditorExtensions({ onEdit: inert, undo: () => false, redo: () => false, onSave: inert, onBlur: inert, onFollowLink: inert }),
    }),
  });
  views.push(view);
  // As the editor loads a note.
  view.dispatch({ changes: { from: 0, insert: doc }, selection: { anchor }, annotations: fromDisk.of(true) });
  return view;
}
const type = (view: EditorView, text: string) => view.dispatch(view.state.replaceSelection(text), { userEvent: "input.type" });
const text = (state: State) => state.doc.toString();

const block = "---\nstatus: open\n---\n";
const note = `${block}First line\nSecond line\n`;

describe("hidden properties", () => {
  it("opens a note with the cursor in its text, not on the hidden block", () => {
    const view = open(note);
    expect(view.state.selection.main.head).toBe(block.length);
    type(view, "New ");
    expect(text(view.state)).toBe(`${block}New First line\nSecond line\n`);
  });

  it.each([
    ["Backspace", deleteCharBackward],
    ["Delete", deleteCharForward],
    ["Enter", insertNewline],
    ["Tab", indentMore],
    ["move line down", moveLineDown],
  ])("%s in a note just opened leaves the block as it was", (_name, command) => {
    const view = open(note);
    command(view);
    expect(text(view.state).startsWith(block)).toBe(true);
    expect(text(view.state).slice(block.length)).toContain("Second line");
  });

  it("selects and replaces all of the text without the properties", () => {
    const view = open(note);
    selectAll(view);
    expect(view.state.selection.main.from).toBe(block.length);
    type(view, "All new");
    expect(text(view.state)).toBe(`${block}All new`);
  });

  it("puts typed text on a line of its own when the note ends with the block", () => {
    const view = open(block.trimEnd());
    type(view, "T");
    type(view, "ext");
    expect(text(view.state)).toBe(`${block}Text`);
    expect(view.state.selection.main.head).toBe(view.state.doc.length);
  });

  it("changes the YAML once it is shown", () => {
    const view = open(note);
    view.dispatch({ selection: { anchor: 16 } });
    type(view, "ed");
    expect(text(view.state)).toContain("status: opened\n---\nFirst line");
  });

  it("lets a search hit in the properties show them", () => {
    const view = open(note);
    view.dispatch({ selection: { anchor: 12, head: 16 }, userEvent: "select.search" });
    expect(view.state.selection.main.from).toBe(12);
  });

  it("applies what the disk and other views wrote to the block", () => {
    for (const annotation of [fromDisk.of(true), fromSession.of(true)]) {
      const view = open(note);
      view.dispatch({ changes: { from: 12, to: 16, insert: "done" }, annotations: annotation });
      expect(text(view.state)).toBe(note.replace("open", "done"));
    }
  });
});
