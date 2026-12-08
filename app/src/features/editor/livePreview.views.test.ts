// @vitest-environment jsdom
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { codeFolding, foldCode, foldedRanges } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { describe, expect, it, vi } from "vitest";
import { obsidianMarkdown } from "./markdownSyntax";
import { composing, composingField, focusEffect, livePreview, livePreviewPlugin, previewHooks, type PreviewHooks } from "./livePreview";

function makeView(doc: string, hooks: PreviewHooks = {}) {
  const parent = document.createElement("div");
  document.body.append(parent);
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc,
      extensions: [markdown({ base: markdownLanguage, extensions: obsidianMarkdown }), previewHooks.of(hooks), codeFolding(), livePreview()],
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

  it("mounts editable mirrors only near the viewport and cleans them up when they leave", async () => {
    class FakeIntersectionObserver {
      static instances: FakeIntersectionObserver[] = [];
      constructor(private readonly callback: IntersectionObserverCallback) { FakeIntersectionObserver.instances.push(this); }
      observe() {}
      disconnect() {}
      unobserve() {}
      takeRecords(): IntersectionObserverEntry[] { return []; }
      trigger(isIntersecting: boolean) {
        this.callback([{ isIntersecting, target: document.body } as unknown as IntersectionObserverEntry], this as unknown as IntersectionObserver);
      }
    }
    vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);
    let mounted = 0;
    let cleaned = 0;
    const hooks: PreviewHooks = {
      embed: async () => ({ path: "Target.md", html: "<p>Static text</p>", line: null }),
      ancestorPaths: () => new Set(["Parent.md"]),
      mountMirror: (_content, _container, ancestors) => {
        mounted++;
        expect([...ancestors]).toEqual(["Parent.md", "Target.md"]);
        return () => { cleaned++; };
      },
    };
    const { view, parent } = makeView("![[Target]]", hooks);
    try {
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(mounted).toBe(0);
      expect(view.dom.querySelector(".cm-lp-embed-static")?.textContent).toBe("Static text");
      FakeIntersectionObserver.instances.at(-1)?.trigger(true);
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(mounted).toBe(1);
      FakeIntersectionObserver.instances.at(-1)?.trigger(false);
      expect(cleaned).toBe(1);
    } finally {
      view.destroy();
      parent.remove();
      vi.unstubAllGlobals();
    }
  });

  it("stops recursive mirrors when a target is already in the path-scoped ancestor set", async () => {
    const mountMirror = vi.fn(() => () => {});
    const { view, parent } = makeView("![[Target]]", {
      embed: async () => ({ path: "Target.md", html: "<p>Target</p>", line: null }),
      ancestorPaths: () => new Set(["Target.md"]),
      mountMirror,
    });
    try {
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(view.dom.querySelector(".cm-lp-embed-message")?.textContent).toBe("Embed cycle stopped.");
      expect(mountMirror).not.toHaveBeenCalled();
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
