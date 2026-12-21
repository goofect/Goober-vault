import { ViewPlugin, type EditorView } from "@codemirror/view";
import { previewHooks, revealingSelection, touches, type EmbedContent } from "./livePreview";
import { VIEW_BLOCK_SCOPE_ID } from "../theme/scope";
import { linkSpanAt } from "./linkTarget";

const HOVER_DELAY_MS = 300;
const MAX_HTML_CHARS = 32_768;
const MAX_EXCERPT_CHARS = 280;
/** Rows a view block shows in a hover preview (D99). */
export const HOVER_VIEW_ROWS = 20;
const VIEW_PRE = /<pre\b[^>]*>\s*<code class="language-view"[^>]*>[\s\S]*?<\/code>\s*<\/pre>/gi;

/** The `view` blocks of a preview's HTML, by source line and body. The HTML is parsed in
 *  an inert template, so nothing from the note is inserted into the document. */
export function previewViewBlocks(content: EmbedContent): { line: number; body: string }[] {
  if (!content.html || !content.html.includes("language-view")) return [];
  const template = document.createElement("template");
  template.innerHTML = content.html.slice(0, MAX_HTML_CHARS);
  return [...template.content.querySelectorAll<HTMLElement>("pre > code.language-view")].flatMap((code) => {
    const line = parseInt(code.parentElement?.getAttribute("data-sourcepos") ?? "", 10);
    return Number.isFinite(line) ? [{ line, body: code.textContent ?? "" }] : [];
  });
}

function supportsAnchoredPreview(): boolean {
  if (typeof CSS === "undefined" || typeof CSS.supports !== "function") return false;
  return CSS.supports("anchor-name: --link-preview-target")
    && CSS.supports("anchor-scope: --completion-caret, --link-preview-target")
    && CSS.supports("position-anchor: --link-preview-target")
    && CSS.supports("position-area: block-end span-inline-end")
    && CSS.supports("position-try-fallbacks: flip-block");
}

export function previewableLinkTarget(target: string): boolean {
  const value = target.trim();
  return value.length > 0
    && !value.startsWith("#")
    && !value.startsWith("//")
    && !/^[a-z][a-z\d+.-]*:/i.test(value);
}

/** Extract a short text excerpt without inserting note markup into the document. */
export function linkPreviewExcerpt(content: EmbedContent): string {
  if (!content.html) return "No text preview available.";
  const stripped = content.html.slice(0, MAX_HTML_CHARS)
    .replace(VIEW_PRE, " ")
    .replace(/<!--[\s\S]*?-->/g, " ")
    .replace(/<(script|style|template|noscript)\b[^>]*>[\s\S]*?<\/\1\s*>/gi, " ")
    .replace(/<br\b[^>]*>|<hr\b[^>]*>|<\/(?:p|div|li|blockquote|h[1-6]|pre)\s*>/gi, " ")
    .replace(/<[^>]*>/g, " ");
  const decoder = document.createElement("textarea");
  decoder.innerHTML = stripped;
  const text = decoder.value.replace(/\s+/gu, " ").trim();
  return text ? text.slice(0, MAX_EXCERPT_CHARS) : "No text preview available.";
}

class LinkHoverPreview {
  private readonly popup: HTMLDivElement;
  private readonly anchored: boolean;
  private readonly nativePopover: boolean;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private generation = 0;
  private anchor: HTMLElement | null = null;
  private target: string | null = null;
  private popoverOpen = false;
  private destroyed = false;
  private disposeViews: (() => void)[] = [];
  private readonly window: Window | null;

  constructor(private readonly view: EditorView) {
    const document = view.dom.ownerDocument;
    this.window = document.defaultView;
    this.anchored = supportsAnchoredPreview();
    this.popup = document.createElement("div");
    this.popup.className = "cm-link-hover-preview";
    this.popup.setAttribute("role", "tooltip");
    this.popup.setAttribute("aria-label", "Link preview");
    this.popup.hidden = true;
    this.nativePopover = typeof this.popup.showPopover === "function";
    if (this.nativePopover) this.popup.setAttribute("popover", "manual");
    view.dom.append(this.popup);
    view.dom.addEventListener("mousemove", this.onMouseMove);
    view.dom.addEventListener("mouseleave", this.onMouseLeave);
    document.addEventListener("scroll", this.dismiss, { capture: true, passive: true });
    this.window?.addEventListener("scroll", this.dismiss, true);
    this.window?.addEventListener("resize", this.dismiss);
  }

  update(update: { docChanged: boolean }) {
    if (update.docChanged) this.dismiss();
  }

  destroy() {
    this.destroyed = true;
    this.dismiss();
    const document = this.view.dom.ownerDocument;
    this.view.dom.removeEventListener("mousemove", this.onMouseMove);
    this.view.dom.removeEventListener("mouseleave", this.onMouseLeave);
    document.removeEventListener("scroll", this.dismiss, true);
    this.window?.removeEventListener("scroll", this.dismiss, true);
    this.window?.removeEventListener("resize", this.dismiss);
    this.popup.remove();
  }

  private onMouseMove = (event: MouseEvent) => {
    const source = event.target instanceof Element ? event.target : null;
    const link = source?.closest<HTMLElement>(".cm-lp-link") ?? null;
    if (!link || !this.view.dom.contains(link)) {
      this.dismiss();
      return;
    }

    const position = this.view.posAtCoords({ x: event.clientX, y: event.clientY });
    if (position === null) {
      this.dismiss();
      return;
    }
    const line = this.view.state.doc.lineAt(position);
    const span = linkSpanAt(line.text, position - line.from);
    if (!span || !previewableLinkTarget(span.target)) {
      this.dismiss();
      return;
    }
    const from = line.from + span.from;
    const to = line.from + span.to;
    if (touches(revealingSelection(this.view.state), from, to)) {
      this.dismiss();
      return;
    }
    if (link === this.anchor && span.target === this.target) return;

    this.dismiss();
    this.anchor = link;
    this.target = span.target;
    if (this.anchored) link.classList.add("cm-lp-link-preview-anchor");
    const generation = this.generation;
    this.timer = setTimeout(() => void this.open(generation, link, span.target), HOVER_DELAY_MS);
  };

  private onMouseLeave = () => this.dismiss();

  private dismiss = () => {
    this.generation++;
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = undefined;
    this.anchor?.classList.remove("cm-lp-link-preview-anchor");
    this.anchor = null;
    this.target = null;
    if (this.popoverOpen) {
      try {
        this.popup.hidePopover();
      } catch {
        // The WebView may have closed the popover while dispatching a light-dismiss event.
      }
      this.popoverOpen = false;
    }
    this.popup.hidden = true;
    this.disposeViews.splice(0).forEach((dispose) => dispose());
    this.popup.replaceChildren();
  };

  private async open(generation: number, anchor: HTMLElement, target: string) {
    const embed = this.view.state.facet(previewHooks).embed;
    if (!embed) return;

    let content: EmbedContent | null;
    try {
      content = await embed(target);
    } catch {
      return;
    }
    if (
      !content || content.ambiguous || content.fragmentMissing || generation !== this.generation
      || this.destroyed || !this.view.dom.isConnected || !anchor.isConnected
    ) return;

    const title = this.view.dom.ownerDocument.createElement("strong");
    title.textContent = content.path;
    const excerpt = this.view.dom.ownerDocument.createElement("p");
    excerpt.textContent = linkPreviewExcerpt(content);
    this.popup.replaceChildren(title, excerpt);
    const badge = this.view.state.facet(previewHooks).badge;
    if (badge) {
      void badge(content.path).then((text) => {
        if (!text || generation !== this.generation || this.destroyed) return;
        const line = this.view.dom.ownerDocument.createElement("small");
        line.className = "cm-link-hover-badge";
        line.textContent = text;
        title.after(line);
      }, () => {});
    }
    const draw = this.view.state.facet(previewHooks).staticViewBlock;
    if (draw) {
      for (const block of previewViewBlocks(content)) {
        const box = this.view.dom.ownerDocument.createElement("div");
        box.className = "cm-lp-view-block cm-lp-view-block-static";
        box.dataset.scopeId = VIEW_BLOCK_SCOPE_ID;
        this.popup.append(box);
        this.disposeViews.push(draw(content.path, block.line, block.body, box, HOVER_VIEW_ROWS));
      }
    }
    this.popup.hidden = false;
    if (this.nativePopover) {
      try {
        this.popup.showPopover();
        this.popoverOpen = true;
      } catch {
        this.popup.hidden = true;
        return;
      }
    }

    if (this.anchored) {
      this.popup.classList.remove("cm-link-preview-rect-fallback");
      this.popup.classList.add("cm-link-preview-anchor");
      return;
    }

    // One rectangle read per open. Scrolling or resizing closes the preview so this
    // fallback never runs a measurement loop or follows a stale target.
    const rect = anchor.getBoundingClientRect();
    const win = this.window;
    if (!win) return;
    const margin = 8;
    const width = Math.min(352, Math.max(0, win.innerWidth - margin * 2));
    const left = Math.max(margin, Math.min(rect.left, win.innerWidth - width - margin));
    const below = rect.bottom + margin;
    const top = below + 192 <= win.innerHeight - margin
      ? below
      : Math.max(margin, rect.top - 192 - margin);
    this.popup.classList.remove("cm-link-preview-anchor");
    this.popup.classList.add("cm-link-preview-rect-fallback");
    this.popup.style.left = `${left}px`;
    this.popup.style.top = `${top}px`;
  }
}

export const linkHoverPreview = ViewPlugin.fromClass(LinkHoverPreview);
