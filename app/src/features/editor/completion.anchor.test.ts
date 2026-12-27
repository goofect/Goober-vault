// @vitest-environment jsdom
import { completionStatus, startCompletion } from "@codemirror/autocomplete";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { describe, expect, it, vi } from "vitest";
import { suggestions } from "./completion";

describe("completion popover positioning", () => {
  it("marks the autocomplete popover for scoped anchor positioning", async () => {
    const supports = vi.fn(() => true);
    vi.stubGlobal("CSS", { supports });
    const parent = document.createElement("div");
    document.body.append(parent);
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: "[[it",
        selection: { anchor: 4 },
        extensions: [suggestions({
          notes: async () => [{ path: "item.md", title: "item", alias: null }],
          anchors: async () => ({ headings: [], blocks: [] }),
          tags: async () => [],
        })],
      }),
    });

    try {
      expect(startCompletion(view)).toBe(true);
      await new Promise((resolve) => setTimeout(resolve, 100));

      const popover = parent.querySelector(".cm-tooltip-autocomplete");
      expect(popover).not.toBeNull();
      expect(popover?.classList.contains("cm-completion-anchor")).toBe(true);
      expect(popover?.classList.contains("cm-completion-rect-fallback")).toBe(false);
      expect(supports).toHaveBeenCalledWith("position-area: block-end span-inline-end");
    } finally {
      view.destroy();
      parent.remove();
      vi.unstubAllGlobals();
    }
  });

  it("selects the measured rectangle fallback when the logical anchor area is unsupported", async () => {
    // This also accepts the former physical spelling, modeling partial CSS support.
    const supports = vi.fn((feature: string) => feature !== "position-area: block-end span-inline-end");
    vi.stubGlobal("CSS", { supports });
    const parent = document.createElement("div");
    document.body.append(parent);
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: "[[it",
        selection: { anchor: 4 },
        extensions: [suggestions({
          notes: async () => [{ path: "item.md", title: "item", alias: null }],
          anchors: async () => ({ headings: [], blocks: [] }),
          tags: async () => [],
        })],
      }),
    });

    try {
      expect(startCompletion(view)).toBe(true);
      await new Promise((resolve) => setTimeout(resolve, 100));

      const popover = parent.querySelector(".cm-tooltip-autocomplete");
      expect(popover?.classList.contains("cm-completion-rect-fallback")).toBe(true);
      expect(supports).toHaveBeenCalledWith("position-area: block-end span-inline-end");
    } finally {
      view.destroy();
      parent.remove();
      vi.unstubAllGlobals();
    }
  });

  it("uses the fallback if the shared anchor scope list is unsupported", async () => {
    const supports = vi.fn((feature: string) => !feature.includes("anchor-scope:"));
    vi.stubGlobal("CSS", { supports });
    const parent = document.createElement("div");
    document.body.append(parent);
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: "[[it",
        selection: { anchor: 4 },
        extensions: [suggestions({
          notes: async () => [{ path: "item.md", title: "item", alias: null }],
          anchors: async () => ({ headings: [], blocks: [] }),
          tags: async () => [],
        })],
      }),
    });

    try {
      expect(startCompletion(view)).toBe(true);
      await new Promise((resolve) => setTimeout(resolve, 100));

      const popover = parent.querySelector(".cm-tooltip-autocomplete");
      expect(popover?.classList.contains("cm-completion-rect-fallback")).toBe(true);
      expect(supports).toHaveBeenCalledWith("anchor-scope: --completion-caret, --link-preview-target");
    } finally {
      view.destroy();
      parent.remove();
      vi.unstubAllGlobals();
    }
  });

  it("stays open while its own list scrolls, and closes when the page does", async () => {
    vi.stubGlobal("CSS", { supports: vi.fn(() => true) });
    const parent = document.createElement("div");
    document.body.append(parent);
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: "[[it",
        selection: { anchor: 4 },
        extensions: [suggestions({
          notes: async () => [{ path: "item.md", title: "item", alias: null }],
          anchors: async () => ({ headings: [], blocks: [] }),
          tags: async () => [],
        })],
      }),
    });

    try {
      expect(startCompletion(view)).toBe(true);
      await new Promise((resolve) => setTimeout(resolve, 100));

      parent.querySelector(".cm-tooltip-autocomplete ul")!.dispatchEvent(new Event("scroll"));
      expect(completionStatus(view.state)).toBe("active");
      parent.dispatchEvent(new Event("scroll"));
      expect(completionStatus(view.state)).toBeNull();
    } finally {
      view.destroy();
      parent.remove();
      vi.unstubAllGlobals();
    }
  });
});
