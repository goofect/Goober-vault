// A small inline Markdown renderer for text drawn inside widgets (table cells), built
// with DOM nodes only: no HTML strings, so cell text can never inject markup.

import { renderMath } from "./math";

const INLINE =
  /(`+)([^`]+?)\1|\*\*([^*]+?)\*\*|__([^_]+?)__|\*([^*\s][^*]*?)\*|_([^_\s][^_]*?)_|~~([^~]+?)~~|==([^=]+?)==|!?\[\[([^\]|]+)(?:\|([^\]]*))?\]\]|\[([^\]]*)\]\(([^)\s]+)[^)]*\)|\$([^$\s](?:[^$]*[^$\s])?)\$/g;

/** Appends `text`, formatted, to `parent`. Links get `data-link` with their target. */
export function renderInline(parent: HTMLElement, text: string, depth = 0): void {
  let last = 0;
  const add = (tag: string, cls?: string) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    parent.append(e);
    return e;
  };
  const inner = (e: HTMLElement, s: string) => {
    if (depth < 3) renderInline(e, s, depth + 1);
    else e.textContent = s;
  };
  for (const m of text.matchAll(INLINE)) {
    if (m.index > last) parent.append(text.slice(last, m.index));
    last = m.index + m[0].length;
    if (m[2] !== undefined) add("code").textContent = m[2];
    else if (m[3] !== undefined || m[4] !== undefined) inner(add("strong"), m[3] ?? m[4]);
    else if (m[5] !== undefined || m[6] !== undefined) inner(add("em"), m[5] ?? m[6]);
    else if (m[7] !== undefined) inner(add("s"), m[7]);
    else if (m[8] !== undefined) inner(add("mark", "cm-lp-highlight"), m[8]);
    else if (m[9] !== undefined) {
      const a = add("span", "cm-lp-link");
      a.textContent = (m[10] ?? m[9]).trim();
      a.dataset.link = m[9].trim();
    } else if (m[11] !== undefined) {
      const a = add("span", "cm-lp-link");
      inner(a, m[11]);
      a.dataset.link = m[12];
    } else if (m[13] !== undefined) renderMath(add("span", "cm-lp-math"), m[13], false);
  }
  parent.append(text.slice(last));
}
