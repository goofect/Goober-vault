// @vitest-environment node
import { describe, expect, it } from "vitest";
import { EditorState } from "@codemirror/state";
import { allowsSliceChange, singleBlockChangeFilter } from "./splitCheck";
import { fromSession } from "./session";

describe("slice split guard", () => {
  it("accepts edits whose post-edit text remains one block", () => {
    const state = EditorState.create({ doc: "One block", extensions: singleBlockChangeFilter((text) => !text.includes("\n\n")) });
    const transaction = state.update({ changes: { from: state.doc.length, insert: " changed" } });
    expect(transaction.newDoc.toString()).toBe("One block changed");
  });

  it("synchronously rejects a structural split and fails closed until WASM is ready", () => {
    const check = (text: string) => text.includes("\n\n") ? false : null;
    expect(allowsSliceChange("one\n\ntwo", () => false)).toBe(false);
    expect(allowsSliceChange("one", check)).toBe(false);
    const state = EditorState.create({ doc: "One block", extensions: singleBlockChangeFilter(() => false) });
    const transaction = state.update({ changes: { from: state.doc.length, insert: "\n\nSecond block" } });
    expect(transaction.newDoc.toString()).toBe("One block");
  });

  it("never refuses the session's own updates to the mirror", () => {
    // Splitting from the source note is allowed (REQ-EDT-11); the mirror must follow it, and a
    // mirror whose validator is not ready must still show the source's changes.
    for (const check of [() => false, () => null]) {
      const state = EditorState.create({ doc: "One block", extensions: singleBlockChangeFilter(check) });
      const transaction = state.update({
        changes: { from: 3, insert: "\n\nSplit" },
        annotations: fromSession.of(true),
      });
      expect(transaction.newDoc.toString()).toBe("One\n\nSplit block");
    }
  });
});
