// A small inline Markdown renderer for text drawn inside widgets (table cells), built
// with DOM nodes only: no HTML strings, so cell text can never inject markup.

import { renderMath } from "./math";
import { tagStarts } from "./syntaxFacts";
import { splitRelation } from "./typedLink";

const INLINE =
  /(`+)([^`]+?)\1|\*\*([^*]+?)\*\*|__([^_]+?)__|\*([^*\s][^*]*?)\*|_([^_\s][^_]*?)_|~~([^~]+?)~~|==([^=]+?)==|!?\[\[([^\]|]+)(?:\|([^\]]*))?\]\]|\[([^\]]*)\]\((?:<([^<>\n]+)>|([^)\s<][^)\s]*))[^)]*\)|\$([^$\s](?:[^$]*[^$\s])?)\$|#[\p{Alphabetic}\p{N}_/-]+/gu;

/** Appends `text`, formatted, to `parent`. Links get `data-link` with their target. */
export function renderInline(parent: HTMLElement, text: string): void {
  // Which `#…` are tags is the editor parser's call, so a cell follows the note's rules.
  render(parent, text, text.includes("#") ? tagStarts(text) : new Set(), 0, 0);
}

/** `start` is where `text` begins in the whole cell. */
function render(parent: HTMLElement, text: string, tags: ReadonlySet<number>, start: number, depth: number): void {
  let last = 0;
  const add = (tag: string, cls?: string) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    parent.append(e);
    return e;
  };
  const inner = (e: HTMLElement, s: string, from: number) => {
    if (depth < 3) render(e, s, tags, start + from, depth + 1);
    else e.textContent = s;
  };
  for (const m of text.matchAll(INLINE)) {
    if (m.index > last) parent.append(text.slice(last, m.index));
    last = m.index + m[0].length;
    if (m[2] !== undefined) add("code").textContent = m[2];
    else if (m[3] !== undefined || m[4] !== undefined) inner(add("strong"), m[3] ?? m[4], m.index + 2);
    else if (m[5] !== undefined || m[6] !== undefined) inner(add("em"), m[5] ?? m[6], m.index + 1);
    else if (m[7] !== undefined) inner(add("s"), m[7], m.index + 2);
    else if (m[8] !== undefined) inner(add("mark", "cm-lp-highlight"), m[8], m.index + 2);
    else if (m[9] !== undefined) {
      const a = add("span", "cm-lp-link");
      const { relation, target } = splitRelation(m[9]);
      a.textContent = (m[10] ?? target).trim();
      a.dataset.link = target.trim();
      if (relation) a.dataset.relation = a.title = relation;
    } else if (m[11] !== undefined) {
      const a = add("span", "cm-lp-link");
      inner(a, m[11], m.index + 1);
      a.dataset.link = m[12] ?? m[13];
    } else if (m[14] !== undefined) renderMath(add("span", "cm-lp-math"), m[14], false);
    else if (tags.has(start + m.index)) add("span", "cm-lp-tag").textContent = m[0];
    else parent.append(m[0]);
  }
  parent.append(text.slice(last));
}
