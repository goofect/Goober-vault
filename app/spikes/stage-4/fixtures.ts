// Neutral, deterministic fixtures for the Stage 4 spike. No imports, so Node can load this
// file directly (type stripping) when the runner writes the fixture for the Rust bench.

const WORDS = [
  "alpha", "entry", "item", "topic", "group", "status", "owner", "value", "record", "field",
  "section", "detail", "list", "note", "block", "range", "order", "level", "point", "index",
];

/** A small deterministic PRNG (mulberry32), so every engine parses the same text. */
function random(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function sentence(next: () => number, words: number): string {
  const out: string[] = [];
  for (let i = 0; i < words; i++) out.push(WORDS[Math.floor(next() * WORDS.length)]!);
  out[0] = out[0]![0]!.toUpperCase() + out[0]!.slice(1);
  return `${out.join(" ")}.`;
}

/** A note of about `targetWords` words mixing the block kinds the editor decorates:
 *  headings, paragraphs with links and emphasis, lists with block IDs, tasks, quotes,
 *  fenced code, tables and embeds. */
export function largeNote(targetWords = 10_000, seed = 7): string {
  const next = random(seed);
  const parts: string[] = ["---", "status: open", "owner: Alpha", "---", ""];
  let words = 0;
  let section = 0;
  let block = 0;
  while (words < targetWords) {
    section++;
    parts.push(`## Section ${section}`, "");
    words += 2;
    for (let p = 0; p < 4 && words < targetWords; p++) {
      const n = 30 + Math.floor(next() * 40);
      parts.push(`${sentence(next, n)} See [[entry]] and **item ${section}.${p}**. ${sentence(next, 8)}`, "");
      words += n + 13;
    }
    for (let i = 0; i < 5; i++) {
      block++;
      parts.push(`- ${sentence(next, 8)} ^b${block}`);
      words += 8;
    }
    parts.push("", `- [ ] ${sentence(next, 6)}`, `- [x] ${sentence(next, 6)}`, "");
    words += 12;
    if (section % 3 === 0) {
      parts.push("> " + sentence(next, 20), "", "```", "value = 1", "item = value + 1", "```", "");
      words += 26;
    }
    if (section % 4 === 0) {
      parts.push("| field | value |", "| --- | --- |", "| alpha | 1 |", "| entry | 2 |", "", "![[entry#^b1]]", "");
      words += 10;
    }
  }
  return parts.join("\n");
}

/** Single blocks of each kind a slice can hold, for the split check. */
export const SLICES: Record<string, string> = {
  paragraph: "Alpha entry item topic, with [[entry]] and **status** text. ^p1",
  listItem: "- Alpha entry item topic group status owner value. ^b1",
  task: "- [ ] Alpha entry item topic group. ^t1",
  heading: "## Alpha section",
  quote: "> Alpha entry item topic group status owner value record field.",
  code: "```\nvalue = 1\nitem = value + 1\n```",
  table: "| field | value |\n| --- | --- |\n| alpha | 1 |\n| entry | 2 |",
};

/** Text that splits a one-block slice into two blocks (what the check must reject). */
export const SPLIT_SLICE = "Alpha entry item topic.\n\nA second paragraph.";
