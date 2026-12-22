// Note HTML (cards, embeds, mirrors, HTML blocks) carries real links. A click on one must
// never move the app's window: this cancels it once, for the whole page, and hands web and
// mail addresses to the system. Links to notes are followed by the widgets that draw them.
// The shell refuses other navigation too (src-tauri/src/navigation.rs). The library's
// reader is a frame with its own handler; its events do not reach this page.

const OUTSIDE = new Set(["http:", "https:", "mailto:"]);

/** The address a link opens outside the app, or null. A relative address is never one. */
export function externalUrl(href: string): string | null {
  try {
    const url = new URL(href.trim());
    return OUTSIDE.has(url.protocol) ? url.href : null;
  } catch {
    return null;
  }
}

/** Installs the handler; returns its removal. It listens while the event is captured, so
 *  nothing drawn inside the page can stop the event first. */
export function guardLinks(target: Window, open: (url: string) => void): () => void {
  const handle = (event: MouseEvent) => {
    const link = (event.target as Element | null)?.closest?.("a[href], area[href]");
    if (!link) return;
    const href = link.getAttribute("href")!;
    // A jump within the page (a footnote) stays where it is.
    if (event.type === "click" && href.startsWith("#")) return;
    event.preventDefault();
    const opens = event.button === (event.type === "click" ? 0 : 1) && event.detail < 2;
    const url = opens ? externalUrl(href) : null;
    if (url) open(url);
  };
  // A press on a link focuses it, and a canvas card that takes focus swaps its text for an
  // editor before the click lands. A web or mail link keeps the focus where it is.
  const hold = (event: MouseEvent) => {
    const href = (event.target as Element | null)?.closest?.("a[href], area[href]")?.getAttribute("href");
    if (href && externalUrl(href)) event.preventDefault();
  };
  target.addEventListener("mousedown", hold, true);
  target.addEventListener("click", handle, true);
  target.addEventListener("auxclick", handle, true);
  return () => {
    target.removeEventListener("mousedown", hold, true);
    target.removeEventListener("click", handle, true);
    target.removeEventListener("auxclick", handle, true);
  };
}
