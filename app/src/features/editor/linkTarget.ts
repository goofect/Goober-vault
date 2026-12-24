/** A Markdown or wiki link that covers an editor position. */
export interface LinkSpan {
  target: string;
  from: number;
  to: number;
  targetFrom: number;
}

/** In a table cell the alias bar is written `\|`; the backslash is not part of the name. */
const WIKILINK = /!?\[\[([^\[\]|]+?)(?:\\?\|[^\[\]]*)?\]\]/g;
/** The destination is `<…>`, which may hold spaces, or runs to the first space. */
const MD_LINK = /!?\[[^\]]*\]\(\s*(?:<([^<>\n]+)>|([^)\s<>]+))(?:\s+"[^"]*")?\s*\)/g;

/** The link target covering `offset`, with offsets relative to `line`. */
export function linkSpanAt(line: string, offset: number): LinkSpan | null {
  for (const re of [WIKILINK, MD_LINK]) {
    for (const match of line.matchAll(re)) {
      const from = match.index;
      const to = from + match[0].length;
      if (offset >= from && offset <= to) {
        const targetSearchFrom = re === WIKILINK
          ? match[0].indexOf("[[") + 2
          : match[0].indexOf("](") + 2;
        const target = match[1] ?? match[2]!;
        return {
          target: target.trim(),
          from,
          to,
          targetFrom: from + match[0].indexOf(target, targetSearchFrom),
        };
      }
    }
  }
  return null;
}

/** The target under the editor position, if it is part of a link. */
export function linkAt(line: string, offset: number): string | null {
  return linkSpanAt(line, offset)?.target ?? null;
}
