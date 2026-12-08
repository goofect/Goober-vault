// @vitest-environment jsdom
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { codeFolding, foldCode, foldedRanges } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import { obsidianMarkdown } from "./markdownSyntax";
import { composing, composingField, focusEffect, livePreview, livePreviewPlugin } from "./livePreview";

function makeView(doc: string) {
  const parent = document.createElement("div");
  document.body.append(parent);
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc,
      extensions: [markdown({ base: markdownLanguage, extensions: obsidianMarkdown }), codeFolding(), livePreview()],
    }),
  });
  return { view, parent };
}

function atomicSets(view: EditorView) {
  return view.state.facet(EditorView.atomicRanges).map((provider) => provider(view));
}

function hasRange(view: EditorView, from: number, to: number): boolean {
  let found = false;
  for (const set of atomicSets(view)) {
    set.between(from, to, (a, b) => {
      if (a === from && b === to) found = true;
    });
  }
  return found;
}

describe("live preview views", () => {
  it("keeps line decorations steady during composition, then applies the pending selection", async () => {
    const source = "**bold**\nplain";
    const { view, parent } = makeView(source);
    try {
      view.dispatch({ effects: focusEffect(true), selection: { anchor: source.indexOf("plain") + 2 } });
      expect(hasRange(view, 0, 2)).toBe(true);

      view.contentDOM.dispatchEvent(new Event("compositionstart", { bubbles: true }));
      expect(composing(view.state)).toBe(true);
      view.dispatch({ selection: { anchor: 2 } });
      expect(hasRange(view, 0, 2)).toBe(true);
      expect(view.state.doc.toString()).toBe(source);

      view.contentDOM.dispatchEvent(new Event("compositionend", { bubbles: true }));
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(view.state.field(composingField)).toBe(false);
      expect(hasRange(view, 0, 2)).toBe(false);
      expect(view.state.doc.toString()).toBe(source); // canceled input did not alter committed text
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("keeps block widgets in state decorations and reuses equal widget DOM", () => {
    const { view, parent } = makeView("Before\n\n![[Entry]]\n\nAfter");
    try {
      const widget = view.dom.querySelector(".cm-lp-embed");
      expect(widget).not.toBeNull();
      expect(view.plugin(livePreviewPlugin)).toBeTruthy();
      view.dispatch({ changes: { from: view.state.doc.length, insert: "\nmore" } });
      expect(view.dom.querySelector(".cm-lp-embed")).toBe(widget);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("uses the state-backed folding field for Markdown folds", () => {
    const { view, parent } = makeView("# Heading\nbody\n\n## Next\nend");
    try {
      expect(foldCode(view)).toBe(true);
      let count = 0;
      foldedRanges(view.state).between(0, view.state.doc.length, () => {
        count++;
      });
      expect(count).toBe(1);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("provides multi-line marks from state decorations", () => {
    const { view, parent } = makeView("<!-- first\nsecond -->");
    try {
      expect(view.dom.querySelector(".cm-lp-comment")).not.toBeNull();
    } finally {
      view.destroy();
      parent.remove();
    }
  });
});
