// A line of Markdown as a person reads it, and the words in it to mark (REQ-VUE-27).

/** The line without its link brackets and its leading list, quote or heading marks. */
export function plainLine(line: string): string {
  return line
    // A typed link reads as what it names: the relation is in the note, not the sentence.
    .replace(/(!?\[\[)[\p{Alphabetic}\p{N}_ -]+::\s*(?=[^\]|])/gu, "$1")
    .replace(/!?\[\[([^\]|]*)\|([^\]]*)\]\]/g, "$2")
    .replace(/!?\[\[([^\]]*)\]\]/g, (_, target: string) => target.replace(/^#/, "").replace("#", " › "))
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/^\s*(?:(?:>|#{1,6}|[-*+]|\d+[.)])\s+)*(?:\[[ xX]\]\s+)?/, "")
    .trim();
}

/** How a link's target can read in its line: the note's name, without folder or fragment. */
export function linkWords(target: string): string {
  return target.split("#")[0]!.split("/").pop()!.replace(/\.md$/i, "");
}

/** Lower case without accents, as search matches them, and where each unit came from. */
function fold(text: string): { folded: string; from: number[] } {
  let folded = "";
  const from: number[] = [];
  let at = 0;
  for (const char of text) {
    const plain = char.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
    for (let i = 0; i < plain.length; i++) from.push(at);
    folded += plain;
    at += char.length;
  }
  from.push(at);
  return { folded, from };
}

/** The text from shortly before `find` when more than `room` comes first, so that
 *  cutting the end of the line does not cut off the word. */
export function startNear(text: string, find: string, room = 40): string {
  const { folded, from: origin } = fold(text);
  const found = find ? folded.indexOf(fold(find).folded) : -1;
  const at = found < 0 ? -1 : origin[found]!;
  if (at <= room) return text;
  const from = text.lastIndexOf(" ", at - room / 2);
  return `…${text.slice(from > 0 ? from + 1 : at - room / 2)}`;
}

/** The text in pieces, those that start a word with one of `words` marked. */
export function markWords(text: string, words: readonly string[]): { text: string; hit: boolean }[] {
  const wanted = words.map((word) => fold(word).folded).filter(Boolean)
    .map((word) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  if (!wanted.length) return [{ text, hit: false }];
  // Longest first, so "alpha beta" wins over "alpha".
  wanted.sort((a, b) => b.length - a.length);
  const { folded, from } = fold(text);
  const parts: { text: string; hit: boolean }[] = [];
  let done = 0;
  for (const match of folded.matchAll(new RegExp(`(?<![\\p{L}\\p{N}])(${wanted.join("|")})`, "gu"))) {
    const start = from[match.index]!;
    const end = from[match.index + match[0].length]!;
    parts.push({ text: text.slice(done, start), hit: false }, { text: text.slice(start, end), hit: true });
    done = end;
  }
  parts.push({ text: text.slice(done), hit: false });
  return parts.filter((part) => part.text);
}
