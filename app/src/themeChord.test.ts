// @vitest-environment jsdom
// The built-in chords must not take a key the note editor already uses.
import { EditorState } from "@codemirror/state";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import { commands } from "./commands";
import { noteEditorExtensions } from "./features/editor/extensions";

const isMac = navigator.platform.toLowerCase().includes("mac");

describe("theme shortcut", () => {
  it("is bound to nothing in the note editor and shared with no other command", () => {
    const theme = commands.find((command) => command.id === "toggle-theme")!;
    const parts = theme.keys!.toLowerCase().split("+");
    const letter = parts.pop()!;
    expect(parts).toEqual(["mod", "shift"]);
    expect(commands.filter((command) => command.keys === theme.keys)).toEqual([theme]);

    const view = new EditorView({
      parent: document.body,
      state: EditorState.create({ doc: "item item", extensions: noteEditorExtensions({} as never) }),
    });
    view.dispatch({ selection: { anchor: 0, head: 4 } });
    // CodeMirror resolves a shifted letter through the key code, as a browser reports it.
    const event = new KeyboardEvent("keydown", {
      key: letter.toUpperCase(), keyCode: letter.toUpperCase().charCodeAt(0),
      shiftKey: true, metaKey: isMac, ctrlKey: !isMac,
    });
    expect(runScopeHandlers(view, event, "editor")).toBe(false);
    view.destroy();
  });
});
