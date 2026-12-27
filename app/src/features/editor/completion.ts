// Suggestions while typing: note names and aliases after `[[` (and `![[`), headings after
// `[[Note#`, block IDs after `[[Note#^`, and tags after `#`. The data comes from the
// index through hooks, so this file knows nothing about the host.

import { autocompletion, closeCompletion, type Completion, type CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { ChangeSet, type EditorState, type Extension } from "@codemirror/state";
import { getTooltip, showTooltip, ViewPlugin, type Rect } from "@codemirror/view";

export interface Suggestions {
  notes(query: string, field?: string, currentNote?: string): Promise<{
    path: string;
    title: string;
    alias: string | null;
    label?: string | null;
    /** A declared concept, not a note: the `scheme:id` to write inside the brackets. */
    concept?: string | null;
    /** Enrichment shown beside the suggestion, such as `merged \u2192 Name`. */
    badge?: string | null;
  }[]>;
  /** How to start a new concept here, or null where the link takes no concept. */
  newConcept?(field?: string, currentNote?: string): Promise<
    ((name: string, done: (inner: string) => void) => void) | null
  >;
  /** Headings and blocks of the note a link names, or null if it names none. */
  anchors(note: string): Promise<{
    path?: string;
    headings: { text: string }[];
    blocks: { id: string; blockId?: string; line?: number; portable?: boolean }[];
  } | null>;
  /** Adds or reuses a portable anchor through the host's revision-checked write path. */
  makePortable?(path: string, blockId: string): Promise<{ anchor: string; sourceAfter: string } | null>;
  tags(): Promise<{ name: string; notes: number }[]>;
}

function supportsCompletionAnchors(): boolean {
  if (typeof CSS === "undefined" || typeof CSS.supports !== "function") return false;
  return CSS.supports("anchor-name: --completion-caret")
    && CSS.supports("anchor-scope: --completion-caret, --link-preview-target")
    && CSS.supports("position-anchor: --completion-caret")
    && CSS.supports("position-area: block-end span-inline-end")
    && CSS.supports("position-try-fallbacks: flip-block");
}

/** The editor popup is also a native light-dismiss popover when the WebView supports it.
 *  Without CSS anchor positioning, capture its text position once per open so the tooltip
 *  manager can place and flip it without repeatedly measuring the cursor. */
const completionPopover = ViewPlugin.fromClass(class {
  private activeDom: HTMLElement | null = null;
  private activePosition: number | null = null;
  private popoverDom: HTMLElement | null = null;
  private resizeObserver: ResizeObserver | null = null;

  constructor(private view: import("@codemirror/view").EditorView) {
    const win = view.dom.ownerDocument.defaultView;
    view.scrollDOM.addEventListener("scroll", this.closeOnGeometryChange, { passive: true });
    win?.addEventListener("resize", this.closeOnGeometryChange);
    win?.addEventListener("scroll", this.closeOnGeometryChange, true);
    if (typeof ResizeObserver !== "undefined") {
      this.resizeObserver = new ResizeObserver(this.closeOnGeometryChange);
      this.resizeObserver.observe(view.dom);
    }
  }

  update() {
    const active = this.view.state.facet(showTooltip).flatMap((tooltip) => {
      if (!tooltip) return [];
      const rendered = getTooltip(this.view, tooltip);
      return rendered?.dom.classList.contains("cm-tooltip-autocomplete") ? [{ tooltip, rendered }] : [];
    })[0];

    if (!active) {
      this.releasePopover();
      this.activeDom = null;
      this.activePosition = null;
      return;
    }

    const { tooltip, rendered } = active;
    const dom = rendered.dom;
    if (dom !== this.activeDom) {
      this.releasePopover();
      this.activeDom = dom;
      this.activePosition = null;
      this.openPopover(dom);
    }

    if (!dom.classList.contains("cm-completion-rect-fallback")) return;
    if (tooltip.pos === this.activePosition) return;
    let captured: Rect | null | undefined;
    rendered.getCoords = (position) => {
      if (captured === undefined) {
        const rect = this.view.coordsAtPos(position);
        captured = rect ? { ...rect } : null;
      }
      return captured ?? { left: -10000, right: -10000, top: -10000, bottom: -10000 };
    };
    this.activePosition = tooltip.pos;
  }

  private closeOnGeometryChange = (change?: Event | ResizeObserverEntry[]) => {
    // Scrolling the list itself, by wheel or by the arrow keys, does not move the popup.
    if (change instanceof Event && change.target instanceof Node && this.activeDom?.contains(change.target)) return;
    if (this.activeDom) closeCompletion(this.view);
  };

  private onPopoverToggle = (event: Event) => {
    if ((event as ToggleEvent).newState !== "closed") return;
    const dom = event.currentTarget;
    const stillActive = this.view.state.facet(showTooltip).some((tooltip) =>
      tooltip != null && getTooltip(this.view, tooltip)?.dom === dom,
    );
    if (stillActive) closeCompletion(this.view);
  };

  private openPopover(dom: HTMLElement) {
    const popover = dom as HTMLElement & { showPopover?: () => void };
    if (typeof popover.showPopover !== "function") return;
    dom.setAttribute("popover", "auto");
    dom.addEventListener("toggle", this.onPopoverToggle);
    try {
      popover.showPopover();
      this.popoverDom = dom;
    } catch {
      dom.removeEventListener("toggle", this.onPopoverToggle);
      dom.removeAttribute("popover");
    }
  }

  private releasePopover() {
    const dom = this.popoverDom;
    if (!dom) return;
    dom.removeEventListener("toggle", this.onPopoverToggle);
    const popover = dom as HTMLElement & { hidePopover?: () => void };
    if (dom.isConnected && typeof popover.hidePopover === "function") {
      try { popover.hidePopover(); } catch { /* The tooltip manager may already have removed it. */ }
    }
    this.popoverDom = null;
  }

  destroy() {
    this.releasePopover();
    this.view.scrollDOM.removeEventListener("scroll", this.closeOnGeometryChange);
    const win = this.view.dom.ownerDocument.defaultView;
    win?.removeEventListener("resize", this.closeOnGeometryChange);
    win?.removeEventListener("scroll", this.closeOnGeometryChange, true);
    this.resizeObserver?.disconnect();
  }
});

/** Text the link should hold for a note: its name, or its path when that name is shared. */
function linkName(path: string, title: string, sameTitle: number): string {
  return sameTitle > 1 ? path.replace(/\.md$/i, "") : title;
}

/** How a link at `at` spells its text: a bar ends a table cell, so there it is `\|`. */
function spelling(state: EditorState, at: number): (text: string) => string {
  const tree = ensureSyntaxTree(state, at, 100) ?? syntaxTree(state);
  for (let node: ReturnType<typeof tree.resolveInner> | null = tree.resolveInner(at, -1); node; node = node.parent) {
    if (node.name === "Table") return (text) => text.replace(/\|/g, "\\|");
  }
  return (text) => text;
}

/** The property whose value contains this unfinished link, if the line is a property value. */
function linkField(context: CompletionContext, from: number): string | undefined {
  const line = context.state.doc.lineAt(from);
  const before = line.text.slice(0, from - line.from);
  const spans = [...before.matchAll(/([\[(])(?![\[(])([^:\s]+)\s*::/g)];
  for (let index = spans.length - 1; index >= 0; index--) {
    const span = spans[index]!;
    const opening = span[1]!;
    const closing = opening === "[" ? "]" : ")";
    let depth = 1;
    for (let position = span.index! + span[0].length; position < before.length && depth > 0; position++) {
      if (opening === "[" && before.startsWith("[[", position)) {
        depth += 2;
        position++;
      } else if (opening === "[" && before.startsWith("]]", position)) {
        depth -= 2;
        position++;
      } else if (before[position] === opening) {
        depth++;
      } else if (before[position] === closing) {
        depth--;
      }
    }
    if (depth > 0) return span[2];
  }

  const inline = /(?:^|\s)(?![\[(])([^:\s]+)\s*::\s*[\s\S]*$/.exec(before);
  if (inline) return inline[1];

  const doc = context.state.doc;
  if (doc.line(1).text.trim() !== "---" || /^\s*#/.test(line.text)) return undefined;
  for (let number = 2; number <= line.number; number++) {
    if (["---", "..."].includes(doc.line(number).text.trim())) return undefined;
  }
  if (!/^\s+-\s/.test(line.text) && /^\s+\S[^:]*:\s*/.test(line.text)) return undefined;

  for (let number = line.number; number >= 2; number--) {
    const text = doc.line(number).text;
    const property = /^(?:"([^"]+)"|'([^']+)'|([^:#\s][^:]*?))\s*:\s*/.exec(text);
    if (property) return (property[1] ?? property[2] ?? property[3]).trim();
    if (text.trim() && !/^\s/.test(text)) return undefined;
  }
  return undefined;
}

/** Completes the target and, if the link is not closed yet, closes it. */
function closing(context: CompletionContext, to: number): string {
  return context.state.sliceDoc(to, to + 2) === "]]" ? "" : "]]";
}

function oneChange(before: string, after: string, length: number): ChangeSet {
  let prefix = 0;
  while (prefix < before.length && prefix < after.length && before.charCodeAt(prefix) === after.charCodeAt(prefix)) prefix++;
  let suffix = 0;
  while (suffix < before.length - prefix && suffix < after.length - prefix
    && before.charCodeAt(before.length - suffix - 1) === after.charCodeAt(after.length - suffix - 1)) suffix++;
  return ChangeSet.of([{
    from: prefix,
    to: before.length - suffix,
    insert: after.slice(prefix, after.length - suffix),
  }], length);
}

export function linkSource(s: Suggestions) {
  return async (context: CompletionContext): Promise<CompletionResult | null> => {
    const line = context.state.doc.lineAt(context.pos);
    const before = line.text.slice(0, context.pos - line.from);
    const m = /!?\[\[([^\[\]|\n]*)$/.exec(before);
    if (!m) return null;
    // After `name:: ` the query is what follows, and the relation named narrows it, as a
    // property's name does.
    const typed = /^([\p{Alphabetic}\p{N}_ -]+)::[ \t]*/u.exec(m[1]);
    const inner = typed ? m[1].slice(typed[0].length) : m[1];
    const from = context.pos - inner.length;
    const hash = inner.indexOf("#");
    const spelled = spelling(context.state, context.pos);

    if (hash < 0) {
      const field = typed ? typed[1].trim() : linkField(context, from);
      // A `#` in a note's name reads as a heading, so no link can reach that note.
      const found = (await s.notes(inner, field)).filter((n) => n.concept || !n.path.includes("#"));
      if (context.aborted) return null;
      const counts = new Map<string, number>();
      for (const n of found) if (!n.concept) counts.set(n.title.toLowerCase(), (counts.get(n.title.toLowerCase()) ?? 0) + 1);
      const options: Completion[] = found.map((n) => {
        if (n.concept) {
          // A concept links by its `scheme:id`, shown as the label that matched.
          const shown = n.alias ?? n.title;
          const conceptText = `${n.concept}|${shown}`;
          return {
            label: shown,
            detail: n.label ?? undefined,
            apply: (view, _c, f, t) => {
              const insert = spelled(conceptText) + closing(context, t);
              view.dispatch({ changes: { from: f, to: t, insert }, selection: { anchor: f + insert.length } });
            },
          };
        }
        const name = linkName(n.path, n.title, counts.get(n.title.toLowerCase()) ?? 1);
        const text = n.alias ? `${name}|${n.alias}` : name;
        return {
          label: n.alias && n.label ? n.label : n.alias ?? n.title,
          detail: [
            n.badge,
            n.alias
              ? n.label ? n.path : n.title
              : n.path.includes("/") ? n.path.slice(0, n.path.lastIndexOf("/")) : undefined,
          ].filter(Boolean).join(" \u00b7 ") || undefined,
          apply: (view, _c, f, t) => {
            const insert = spelled(text) + closing(context, t);
            view.dispatch({ changes: { from: f, to: t, insert }, selection: { anchor: f + insert.length } });
          },
        };
      });
      const name = inner.trim();
      const open = name && !m[0].startsWith("!") ? await s.newConcept?.(typed ? typed[1].trim() : linkField(context, from)) : null;
      if (context.aborted) return null;
      if (open) {
        options.push({
          label: `New concept \u201c${name}\u201d`,
          apply: (view, _c, f, t) => {
            const typed = view.state.sliceDoc(f, t);
            open(name, (link) => {
              // The note may have been reloaded while the dialog was open.
              if (view.state.sliceDoc(f, t) !== typed) return;
              const insert = spelled(link) + (view.state.sliceDoc(t, t + 2) === "]]" ? "" : "]]");
              view.dispatch({ changes: { from: f, to: t, insert }, selection: { anchor: f + insert.length } });
              view.focus();
            });
          },
        });
      }
      return { from, options, filter: false };
    }

    const note = inner.slice(0, hash);
    const fragment = inner.slice(hash + 1);
    const anchors = await s.anchors(note);
    if (context.aborted || !anchors) return null;
    const block = fragment.startsWith("^");
    const options: Completion[] = block
      ? anchors.blocks.map((b) => {
          if (b.portable !== false) return { label: `^${b.id}`, apply: `^${b.id}${closing(context, context.pos)}` };
          return {
            label: `Block at line ${b.line ?? "?"}`,
            detail: "Add portable anchor",
            apply: (view, _completion, f, t) => {
              if (!anchors.path || !b.blockId || !s.makePortable) return;
              const before = context.state.doc.toString();
              const target = before.slice(f, t);
              const cursor = context.pos;
              void s.makePortable(anchors.path, b.blockId).then((prepared) => {
                if (!prepared) return;
                const after = view.state.doc.toString();
                let start = f;
                let end = t;
                if (after !== before) {
                  const normalizedAfter = prepared.sourceAfter.replace(/^\uFEFF/, "").replace(/\r\n|\r/g, "\n");
                  if (after !== normalizedAfter) return;
                  const changes = oneChange(before, after, before.length);
                  start = changes.mapPos(f, -1);
                  end = changes.mapPos(t, 1);
                  const mappedCursor = changes.mapPos(cursor, 1);
                  const currentCursor = view.state.selection.main.head;
                  if (currentCursor !== cursor && currentCursor !== mappedCursor) return;
                } else if (view.state.selection.main.head !== cursor) {
                  return;
                }
                if (view.state.sliceDoc(start, end) !== target) return;
                const insert = `^${prepared.anchor}${closing(context, t)}`;
                view.dispatch({ changes: { from: start, to: end, insert }, selection: { anchor: start + insert.length } });
              }).catch(() => {});
            },
          };
        })
      : anchors.headings.map((h) => ({ label: h.text, apply: spelled(h.text) + closing(context, context.pos) }));
    return { from: from + hash + 1, options, validFor: block ? /^\^[\w-]*$/ : /^[^\]#|]*$/ };
  };
}

export function tagSource(s: Suggestions) {
  return async (context: CompletionContext): Promise<CompletionResult | null> => {
    const m = context.matchBefore(/(?:^|[\s([{,;])#[\p{Alphabetic}\p{N}_/-]*$/u);
    if (!m) return null;
    const hashAt = m.text.indexOf("#");
    if (!context.explicit && m.text.length - hashAt < 2) return null; // "#" alone: a heading, maybe
    const tags = await s.tags();
    if (context.aborted) return null;
    return {
      from: m.from + hashAt + 1,
      options: tags.map((t) => ({ label: t.name, detail: `${t.notes}` })),
      validFor: /^[\p{Alphabetic}\p{N}_/-]*$/u,
    };
  };
}

export function suggestions(s: Suggestions): Extension {
  return [
    autocompletion({
      override: [linkSource(s), tagSource(s)],
      icons: false,
      activateOnTypingDelay: 50,
      tooltipClass: () => supportsCompletionAnchors()
        ? "cm-completion-anchor"
        : "cm-completion-anchor cm-completion-rect-fallback",
    }),
    completionPopover,
  ];
}
