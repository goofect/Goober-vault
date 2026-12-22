// @vitest-environment jsdom
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { livePreview, previewHooks, showSection } from "./features/editor/livePreview";
import { obsidianMarkdown } from "./features/editor/markdownSyntax";
import { externalUrl, guardLinks } from "./linkGuard";

const open = vi.fn<(url: string) => void>();
let remove: () => void;
let body: HTMLDivElement;

beforeEach(() => {
  open.mockClear();
  remove = guardLinks(window, open);
  body = document.createElement("div");
  document.body.append(body);
});
afterEach(() => {
  remove();
  document.body.replaceChildren();
});

/** Dispatches a mouse event on the element; true when its default was prevented. */
function press(element: Element, type: "click" | "auxclick" = "click", init: MouseEventInit = {}): boolean {
  const button = type === "auxclick" ? 1 : 0;
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, button, detail: 1, ...init });
  element.dispatchEvent(event);
  return event.defaultPrevented;
}

/** Puts note HTML on the page the way cards, embeds and mirrors do; returns its first link. */
function link(html: string): Element {
  showSection(body, html, null);
  return body.querySelector("a, area")!;
}

describe("links in rendered note HTML (REQ-EDT-19)", () => {
  it.each(["http://example.com/a", "https://example.com/a?b=1#c", "mailto:alpha@example.com"])(
    "opens %s outside the app and cancels the click",
    (href) => {
      expect(press(link(`<a href="${href}">x</a>`))).toBe(true);
      expect(open.mock.calls).toEqual([[href]]);
    },
  );

  it.each([
    "Alpha",
    "Alpha%20Bravo.md",
    "/index.html",
    "?q=1",
    "//example.com/a",
    "",
    "javascript:alert(1)",
    "file:///etc/passwd",
    "ftp://example.com/a",
    "data:text/html,x",
    "tel:1",
    "ref:work/article",
    "vault-image://localhost/1",
  ])("cancels a click on %j and opens nothing", (href) => {
    expect(press(link(`<a href="${href}">x</a>`))).toBe(true);
    expect(open).not.toHaveBeenCalled();
  });

  it("finds the link around the clicked element, and image map areas", () => {
    showSection(body, `<a href="https://example.com/"><em>x</em></a>`, null);
    expect(press(body.querySelector("em")!)).toBe(true);
    expect(press(link(`<map><area href="https://example.com/b"></map>`))).toBe(true);
    expect(open.mock.calls).toEqual([["https://example.com/"], ["https://example.com/b"]]);
  });

  it("opens on a middle click, and never on a right click", () => {
    const anchor = link(`<a href="https://example.com/">x</a>`);
    expect(press(anchor, "auxclick")).toBe(true);
    expect(open).toHaveBeenCalledTimes(1);
    expect(press(anchor, "auxclick", { button: 2 })).toBe(true);
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("opens once for a double click", () => {
    const anchor = link(`<a href="https://example.com/">x</a>`);
    press(anchor);
    expect(press(anchor, "click", { detail: 2 })).toBe(true);
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("leaves a jump within the page to the web view", () => {
    expect(press(link(`<a href="#fn-1">1</a>`))).toBe(false);
    expect(open).not.toHaveBeenCalled();
  });

  it("acts even when a container stops the event", () => {
    const anchor = link(`<a href="https://example.com/">x</a>`);
    body.addEventListener("click", (event) => event.stopPropagation(), true);
    expect(press(anchor)).toBe(true);
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("keeps a press on a web link from moving focus, so nothing swaps it out before the click", () => {
    showSection(body, `<a href="https://example.com/">x</a><a href="Alpha">y</a>`, null);
    const [web, note] = body.querySelectorAll("a");
    const down = (element: Element) => !element.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
    expect(down(web!)).toBe(true);
    // A press on a note link still does what its widget wants (a canvas card starts editing).
    expect(down(note!)).toBe(false);
  });

  it("leaves other clicks alone", () => {
    showSection(body, `<p>x</p><a name="y">y</a>`, null);
    expect(press(body.querySelector("p")!)).toBe(false);
    expect(press(body.querySelector("a")!)).toBe(false);
    expect(open).not.toHaveBeenCalled();
  });

  it("names only web and mail addresses as external", () => {
    expect(externalUrl("  HTTPS://Example.com ")).toBe("https://example.com/");
    expect(externalUrl("java\nscript:alert(1)")).toBeNull();
    expect(externalUrl("Alpha")).toBeNull();
  });
});

describe("an embed's links", () => {
  async function embed(html: string) {
    const followLink = vi.fn();
    const doc = "![[Alpha]]\n\nx\n";
    const view = new EditorView({
      parent: body,
      state: EditorState.create({
        doc,
        selection: { anchor: doc.length },
        extensions: [
          markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
          previewHooks.of({ followLink, embed: async () => ({ path: "Alpha.md", html, line: null }) }),
          livePreview(),
        ],
      }),
    });
    ensureSyntaxTree(view.state, doc.length, 5000);
    view.dispatch({});
    await vi.waitFor(() => expect(body.querySelector(".cm-lp-embed-body a")).not.toBeNull());
    return { followLink, anchor: body.querySelector(".cm-lp-embed-body a")! };
  }

  it("opens a web link outside without also asking the app to follow it", async () => {
    const { followLink, anchor } = await embed(`<a href="https://example.com/">x</a>`);
    expect(press(anchor, "mousedown" as "click")).toBe(true);
    expect(press(anchor)).toBe(true);
    expect(followLink).not.toHaveBeenCalled();
    expect(open.mock.calls).toEqual([["https://example.com/"]]);
  });

  it("still follows a link to a note", async () => {
    const { followLink, anchor } = await embed(`<a href="Bravo%20one" data-wikilink="true">x</a>`);
    press(anchor, "mousedown" as "click");
    expect(press(anchor)).toBe(true);
    expect(followLink.mock.calls).toEqual([["Bravo one"]]);
    expect(open).not.toHaveBeenCalled();
  });
});
