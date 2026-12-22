// @vitest-environment jsdom
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";
import { livePreview } from "./livePreview";
import { obsidianMarkdown } from "./markdownSyntax";

afterEach(() => document.body.replaceChildren());

describe("a web image in Live Preview (REQ-EDT-22)", () => {
  it.each(["https://example.com/a.png", "http://example.com/a.png", "//example.com/a.png"])(
    "draws a placeholder for %s and requests nothing",
    (url) => {
      const doc = `![Alpha](${url})\n\nx\n`;
      const view = new EditorView({
        parent: document.body,
        state: EditorState.create({
          doc,
          selection: { anchor: doc.length },
          extensions: [markdown({ base: markdownLanguage, extensions: obsidianMarkdown }), livePreview()],
        }),
      });
      ensureSyntaxTree(view.state, doc.length, 5000);
      view.dispatch({});
      expect(document.querySelector(".cm-lp-image img")).toBeNull();
      expect(document.querySelector(".cm-lp-image")?.textContent).toBe(`Web image not loaded: ${url}`);
      view.destroy();
    },
  );
});
