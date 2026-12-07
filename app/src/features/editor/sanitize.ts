// HTML from a note is drawn only after the Rust sanitiser (host `html_sanitize`) has
// cleaned it: styling, classes and formatting stay; scripts, handlers, `javascript:` URLs,
// frames, forms and `<style>` go. Answers are cached by source, and requests made in the
// same tick go to the host as one call.

export type Sanitize = (fragments: string[]) => Promise<string[]>;

const LIMIT = 2000;
const clean = new Map<string, string>();
const waiting = new Map<string, ((html: string | null) => void)[]>();
let batch: { sanitize: Sanitize; sources: string[] } | null = null;

/** The cleaned HTML for `source`, if the host has already answered. */
export function cleaned(source: string): string | undefined {
  return clean.get(source);
}

/** Calls `done` with the cleaned HTML for `source` (at once when cached), or with null
 *  when the host could not answer. */
export function requestClean(sanitize: Sanitize, source: string, done: (html: string | null) => void): void {
  const hit = clean.get(source);
  if (hit !== undefined) return done(hit);
  const list = waiting.get(source);
  if (list) return void list.push(done);
  waiting.set(source, [done]);
  if (!batch) {
    batch = { sanitize, sources: [] };
    queueMicrotask(flush);
  }
  batch.sources.push(source);
}

function flush() {
  const current = batch;
  batch = null;
  if (!current) return;
  const { sanitize, sources } = current;
  const settle = (answers: (string | null)[]) => {
    if (clean.size > LIMIT) clean.clear();
    sources.forEach((source, i) => {
      const html = answers[i] ?? null;
      if (html !== null) clean.set(source, html);
      const list = waiting.get(source) ?? [];
      waiting.delete(source);
      for (const done of list) done(html);
    });
  };
  sanitize(sources).then(settle, () => settle([]));
}

const OPEN_TAG = /^<([a-zA-Z][a-zA-Z0-9-]*)([^>]*)>/;
const ATTRIBUTE = /([^\s=/]+)(?:\s*=\s*("[^"]*"|'[^']*'|[^\s"'>]+))?/g;
const ENTITY: Record<string, string> = { amp: "&", quot: '"', lt: "<", gt: ">", apos: "'", nbsp: " ", "#39": "'" };

/** The attributes of the opening tag a sanitiser answer starts with, decoded, or an empty
 *  object when the tag was removed. */
export function openingAttributes(html: string, name: string): Record<string, string> {
  const m = OPEN_TAG.exec(html);
  const out: Record<string, string> = {};
  if (!m || m[1].toLowerCase() !== name) return out;
  for (const a of m[2].matchAll(ATTRIBUTE)) {
    const raw = a[2] ?? "";
    const value = /^["']/.test(raw) ? raw.slice(1, -1) : raw;
    out[a[1].toLowerCase()] = value.replace(/&(amp|quot|lt|gt|apos|nbsp|#39);/g, (_, e: string) => ENTITY[e]);
  }
  return out;
}

/** Empties the cache; for tests. */
export function resetSanitizeCache(): void {
  clean.clear();
  waiting.clear();
  batch = null;
}
