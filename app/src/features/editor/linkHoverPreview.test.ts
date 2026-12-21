// @vitest-environment jsdom
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it, vi } from "vitest";
import { livePreview, previewHooks } from "./livePreview";
import { linkHoverPreview, linkPreviewExcerpt, previewableLinkTarget } from "./linkHoverPreview";
import { obsidianMarkdown } from "./markdownSyntax";

function viewOf(doc: string, embed: (target: string) => Promise<{
  path: string;
  html: string | null;
  line: number | null;
} | null>) {
  const parent = document.createElement("div");
  document.body.append(parent);
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc,
      extensions: [
        markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
        previewHooks.of({ embed }),
        livePreview(),
        linkHoverPreview,
      ],
    }),
  });
  return { view, parent };
}

function rect(left: number, top: number, width: number, height: number): DOMRect {
  return {
    x: left,
    y: top,
    left,
    top,
    right: left + width,
    bottom: top + height,
    width,
    height,
    toJSON: () => ({}),
  };
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("internal link hover previews", () => {
  it("uses one measured rectangle when the logical anchor area is unsupported and closes on scroll", async () => {
    vi.useFakeTimers();
    // This also accepts the former physical spelling, modeling partial CSS support.
    const supports = vi.fn((feature: string) => feature !== "position-area: block-end span-inline-end");
    vi.stubGlobal("CSS", { supports });
    const embed = vi.fn(async (target: string) => ({
      path: `${target}.md`,
      html: "<h1>Alpha</h1><p>Bravo <b>text</b></p><script>ignored()</script>",
      line: null,
    }));
    const source = "See [[item|Alpha]]";
    const { view, parent } = viewOf(source, embed);
    try {
      const link = view.dom.querySelector<HTMLElement>(".cm-lp-link")!;
      const measure = vi.fn(() => rect(100, 100, 80, 20));
      link.getBoundingClientRect = measure;
      Object.defineProperty(view, "posAtCoords", {
        configurable: true,
        value: () => source.indexOf("item") + 1,
      });

      link.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: 110, clientY: 110 }));
      await vi.advanceTimersByTimeAsync(300);

      const popup = view.dom.querySelector<HTMLElement>(".cm-link-hover-preview")!;
      expect(embed).toHaveBeenCalledWith("item");
      expect(popup.hidden).toBe(false);
      expect(popup.querySelector("strong")?.textContent).toBe("item.md");
      expect(popup.querySelector("p")?.textContent).toBe("Alpha Bravo text");
      expect(popup.querySelector("script")).toBeNull();
      expect(popup.classList.contains("cm-link-preview-rect-fallback")).toBe(true);
      expect(measure).toHaveBeenCalledOnce();
      expect(supports).toHaveBeenCalledWith("position-area: block-end span-inline-end");
      expect(popup.style.left).toBe("100px");
      expect(popup.style.top).toBe("128px");
      expect(view.state.doc.toString()).toBe(source);

      window.dispatchEvent(new Event("resize"));
      expect(popup.hidden).toBe(true);

      link.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: 110, clientY: 110 }));
      await vi.advanceTimersByTimeAsync(300);
      expect(popup.hidden).toBe(false);

      document.dispatchEvent(new Event("scroll", { bubbles: true }));
      expect(popup.hidden).toBe(true);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("adds the enrichment line under the title when the note has one, and keeps the plain preview otherwise", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("CSS", { supports: vi.fn(() => true) });
    const embed = vi.fn(async (target: string) => ({ path: `${target}.md`, html: "<p>Alpha</p>", line: null }));
    const badge = vi.fn(async (path: string) => (path === "item.md" ? "merged \u2192 Entry" : null));
    const source = "See [[item]] and [[plain]]";
    const parent = document.createElement("div");
    document.body.append(parent);
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: source,
        extensions: [
          markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
          previewHooks.of({ embed, badge }),
          livePreview(),
          linkHoverPreview,
        ],
      }),
    });
    try {
      const links = [...view.dom.querySelectorAll<HTMLElement>(".cm-lp-link")];
      const hover = async (link: HTMLElement, word: string) => {
        Object.defineProperty(view, "posAtCoords", { configurable: true, value: () => source.indexOf(word) + 1 });
        link.dispatchEvent(new MouseEvent("mousemove", { bubbles: true }));
        await vi.advanceTimersByTimeAsync(300);
      };
      const popup = view.dom.querySelector<HTMLElement>(".cm-link-hover-preview")!;
      await hover(links[0], "item");
      expect(badge).toHaveBeenCalledWith("item.md");
      expect(popup.querySelector(".cm-link-hover-badge")?.textContent).toBe("merged \u2192 Entry");
      expect(popup.querySelector("strong + small + p")).not.toBeNull();

      await hover(links[1], "plain");
      expect(popup.querySelector("strong")?.textContent).toBe("plain.md");
      expect(popup.querySelector(".cm-link-hover-badge")).toBeNull();
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("does not ask the vault to preview external URLs", async () => {
    vi.useFakeTimers();
    const embed = vi.fn(async () => ({ path: "item.md", html: "<p>Alpha</p>", line: null }));
    const source = "[item](https://example.test)";
    const { view, parent } = viewOf(source, embed);
    try {
      const link = view.dom.querySelector<HTMLElement>(".cm-lp-link")!;
      Object.defineProperty(view, "posAtCoords", {
        configurable: true,
        value: () => source.indexOf("item") + 1,
      });
      link.dispatchEvent(new MouseEvent("mousemove", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(300);

      expect(embed).not.toHaveBeenCalled();
      expect(view.dom.querySelector<HTMLElement>(".cm-link-hover-preview")?.hidden).toBe(true);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("uses CSS anchors without reading the target rectangle when supported", async () => {
    vi.useFakeTimers();
    const supports = vi.fn(() => true);
    vi.stubGlobal("CSS", { supports });
    const embed = vi.fn(async (target: string) => ({ path: `${target}.md`, html: "<p>Alpha</p>", line: null }));
    const source = "See [[item]]";
    const { view, parent } = viewOf(source, embed);
    try {
      const link = view.dom.querySelector<HTMLElement>(".cm-lp-link")!;
      const measure = vi.fn(() => rect(100, 100, 80, 20));
      link.getBoundingClientRect = measure;
      Object.defineProperty(view, "posAtCoords", {
        configurable: true,
        value: () => source.indexOf("item") + 1,
      });

      link.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: 110, clientY: 110 }));
      await vi.advanceTimersByTimeAsync(300);

      const popup = view.dom.querySelector<HTMLElement>(".cm-link-hover-preview")!;
      expect(embed).toHaveBeenCalledWith("item");
      expect(link.classList.contains("cm-lp-link-preview-anchor")).toBe(true);
      expect(popup.classList.contains("cm-link-preview-anchor")).toBe(true);
      expect(measure).not.toHaveBeenCalled();
      expect(supports).toHaveBeenCalledWith("position-area: block-end span-inline-end");
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("limits preview targets to local links and bounds excerpt text", () => {
    expect(previewableLinkTarget("item#section")).toBe(true);
    expect(previewableLinkTarget("https://example.test")).toBe(false);
    expect(previewableLinkTarget("//example.test/item")).toBe(false);
    expect(previewableLinkTarget("#section")).toBe(false);
    expect(linkPreviewExcerpt({ path: "item.md", line: null, html: "<p>Alpha</p><script>bad()</script>" })).toBe("Alpha");
    expect(linkPreviewExcerpt({ path: "item.md", line: null, html: `<p>${"A".repeat(400)}</p>` })).toHaveLength(280);
  });
});
