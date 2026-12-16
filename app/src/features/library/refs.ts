// `ref:<work>/<article>` links, written and read the same way as the Rust library
// (`crates/library/src/sanitize.rs` `ref_href`, `citation.rs` `parse_ref`).

export interface RefTarget {
  workId: string;
  articleId: string;
}

function encode(value: string): string {
  let out = "";
  for (const byte of new TextEncoder().encode(value)) {
    const char = String.fromCharCode(byte);
    out += /[A-Za-z0-9\-_.~/]/.test(char) ? char : `%${byte.toString(16).toUpperCase().padStart(2, "0")}`;
  }
  return out;
}

function decode(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    // A link an editor already decoded may hold a bare `%`.
    return value;
  }
}

export function refHref(workId: string, articleId: string): string {
  return `ref:${encode(workId)}/${encode(articleId)}`;
}

export function parseRef(href: string): RefTarget | null {
  const match = /^ref:(.*)$/i.exec(href.trim());
  if (!match) return null;
  const rest = match[1].replace(/^\/+/, "").split("#")[0];
  const slash = rest.indexOf("/");
  if (slash <= 0) return null;
  const workId = decode(rest.slice(0, slash));
  const articleId = decode(rest.slice(slash + 1));
  return workId && articleId ? { workId, articleId } : null;
}
