/** A Markdown or wiki link that covers an editor position. */
export interface LinkSpan {
  target: string;
  from: number;
  to: number;
  targetFrom: number;
}

const WIKILINK = /!?\[\[([^\[\]|]+)(?:\|[^\[\]]*)?\]\]/g;
const MD_LINK = /!?\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)/g;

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
        return {
          target: match[1]!.trim(),
          from,
          to,
          targetFrom: from + match[0].indexOf(match[1]!, targetSearchFrom),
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
