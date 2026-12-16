// The small part of the Encyclopedia Library (W8) that loads at startup: whether the
// library drawer is open, which tab it shows, and the article the reader should open.
// Everything else loads with the drawer (`LibraryDrawer.tsx`).

import { createSignal } from "solid-js";

export type LibraryTab = "reference" | "search" | "reader" | "library";

const [open, setOpen] = createSignal(false);
const [tab, setTab] = createSignal<LibraryTab>("reference");
const [readerHref, setReaderHref] = createSignal<string | null>(null, { equals: false });

export const libraryOpen = open;
export const libraryTab = tab;
export const libraryReaderHref = readerHref;
export { setTab as setLibraryTab };

/** Opens the drawer at a tab; asking for the tab that is already showing closes it. */
export function toggleLibrary(next: LibraryTab) {
  if (open() && tab() === next) {
    setOpen(false);
    return;
  }
  setTab(next);
  setOpen(true);
}

export function openLibrary(next: LibraryTab) {
  setTab(next);
  setOpen(true);
}

export function closeLibrary() {
  setOpen(false);
}

/** Whether a link names an article in the library (`ref:<work>/<article>`). */
export function isReferenceLink(target: string): boolean {
  return /^ref:/i.test(target.trim());
}

/** Opens a `ref:` link in the reader. */
export function openReference(href: string) {
  setReaderHref(href.trim());
  openLibrary("reader");
}
