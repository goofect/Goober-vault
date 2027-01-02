// `ref:<work>/<article>` links, read the same way as the core
// (`crates/core/src/markdown/citations.rs` `parse_ref_link`).

import type { RefTarget } from "../../host";

function decode(value: string): string {
  try {
    // A link an editor already decoded may hold a bare `%`.
    return decodeURIComponent(value.replace(/%(?![0-9a-f]{2})/gi, "%25"));
  } catch {
    return value;
  }
}

export function parseRef(href: string): RefTarget | null {
  const match = /^ref:(.*)$/i.exec(href.trim());
  if (!match) return null;
  const rest = match[1].replace(/^\/+/, "").split("#")[0];
  const slash = rest.indexOf("/");
  if (slash <= 0) return null;
  const work_id = decode(rest.slice(0, slash));
  const article_id = decode(rest.slice(slash + 1));
  return work_id && article_id ? { work_id, article_id } : null;
}
