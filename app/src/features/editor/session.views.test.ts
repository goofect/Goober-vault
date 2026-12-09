// @vitest-environment jsdom
import { EditorState } from "@codemirror/state";
import { historyField } from "@codemirror/commands";
import { EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import type { NoteSource, NoteState, Revision, SaveOutcome, SourceEdit } from "../../host/types";
import type { EditorBackend } from "./contract";
import { EditorSession, fromSession, type EditorBuffer } from "./session";

const revision: Revision = { size: 5, mtime_ms: 1, hash: "r0" };

const backend: EditorBackend = {
  async read(path): Promise<NoteSource> {
    return { path, text: "hello", revision, note_entity_id: null, lossy: false, vault_read_only: false };
  },
  async save(_path, text): Promise<SaveOutcome> {
    return { outcome: "saved", revision: { ...revision, size: text.length, hash: "r1" } };
  },
  async saveEdits(_path, _batches): Promise<SaveOutcome> {
    return { outcome: "saved", revision: { ...revision, hash: "r1" } };
  },
  async applyEdits(source, batches) {
    return batches.reduce((text, edits) => apply(text, edits), source);
  },
  async check(): Promise<NoteState> {
    return { state: "unchanged" };
  },
};

function apply(source: string, edits: SourceEdit[]): string {
  let text = source;
  for (const edit of [...edits].sort((a, b) => b.from - a.from)) {
    text = text.slice(0, edit.from) + edit.insert + text.slice(edit.to);
  }
  return text;
}

function buffer(view: EditorView): EditorBuffer {
  return {
    getText: () => view.state.doc.toString(),
    replaceText(text) {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
      });
    },
    applyEdits(edits) {
      view.dispatch({
        changes: edits,
        annotations: [fromSession.of(true)],
      });
    },
    setReadOnly: () => {},
  };
}

describe("canonical editor sessions", () => {
  it("shares edits and undo while keeping each view's selection", async () => {
    const leftHost = document.createElement("div");
    const rightHost = document.createElement("div");
    document.body.append(leftHost, rightHost);
    const left = new EditorView({ parent: leftHost, state: EditorState.create() });
    const right = new EditorView({ parent: rightHost, state: EditorState.create() });
    const leftBuffer = buffer(left);
    const rightBuffer = buffer(right);
    const session = new EditorSession("vault-a", "Entry.md", backend, 60_000);
    const detachLeft = session.attachBuffer(leftBuffer);
    const detachRight = session.attachBuffer(rightBuffer);

    try {
      await session.load();
      expect(left.state.field(historyField, false)).toBeUndefined();
      expect(right.state.field(historyField, false)).toBeUndefined();
      right.dispatch({ selection: { anchor: 2 } });
      const edits = [{ from: 5, to: 5, insert: "!" }];
      left.dispatch({ changes: edits, selection: { anchor: 6 } });
      session.noteEdit(edits, leftBuffer, left.state.selection, "input.type");

      expect(left.state.doc.toString()).toBe("hello!");
      expect(right.state.doc.toString()).toBe("hello!");
      expect(left.state.selection.main.head).toBe(6);
      expect(right.state.selection.main.head).toBe(2);

      expect(session.undo()).toBe(true);
      expect(left.state.doc.toString()).toBe("hello");
      expect(right.state.doc.toString()).toBe("hello");
      expect(left.state.selection.main.head).toBe(5);
      expect(right.state.selection.main.head).toBe(2);
      expect(session.redo()).toBe(true);
      expect(left.state.doc.toString()).toBe("hello!");
      expect(right.state.doc.toString()).toBe("hello!");
    } finally {
      detachLeft();
      detachRight();
      await session.close();
      left.destroy();
      right.destroy();
      leftHost.remove();
      rightHost.remove();
    }
  });
});
