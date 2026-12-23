// F6 and Shift+F6 move between the parts of the window: each space, each dock and the status bar.
// A part gives focus back to what had it there last.

const PARTS = "[data-part='space'], [data-part='dock'], [data-part='statusbar']";
/** Without a declared part, the panes that are always there. */
const FALLBACK = "[data-part='sidebar'], [data-part='editor']";
/** What a part puts in focus the first time, most wanted first. Each line is looked for on its own,
 *  so an earlier line wins wherever it is in the part. */
const WANTED = [".cm-content", "[role='tree'], [role='listbox'], [role='grid']", "input:not([type='hidden']), select, textarea",
  "[tabindex='0']", "a[href], button, summary"];

const lastIn = new WeakMap<Element, HTMLElement>();

function visible(element: Element): boolean {
  if (element.closest("[hidden], [inert]")) return false;
  const style = getComputedStyle(element);
  return style.display !== "none" && style.visibility !== "hidden";
}

function parts(): HTMLElement[] {
  const found = (selector: string) => [...document.querySelectorAll<HTMLElement>(selector)].filter(visible);
  const declared = found(PARTS);
  const all = declared.some((part) => part.dataset.part !== "statusbar") ? declared : found(`${FALLBACK}, ${PARTS}`);
  // A dock holds spaces or a strip: stop at the innermost part, so none is visited twice.
  return all.filter((part) => !all.some((other) => other !== part && part.contains(other)));
}

function enter(part: HTMLElement): boolean {
  const remembered = lastIn.get(part);
  const candidates = [
    ...(remembered && part.contains(remembered) ? [remembered] : []),
    ...WANTED.flatMap((selector) => [...part.querySelectorAll<HTMLElement>(selector)]),
  ];
  for (const candidate of candidates) {
    if (!visible(candidate) || candidate.matches(":disabled")) continue;
    candidate.focus();
    if (document.activeElement === candidate) return true;
  }
  return false;
}

export function focusNextPart(step: 1 | -1): void {
  const list = parts();
  const active = document.activeElement;
  const at = list.findIndex((part) => part.contains(active));
  if (at >= 0 && active instanceof HTMLElement) lastIn.set(list[at], active);
  // From nowhere, forward starts at the first part and back at the last.
  const start = at >= 0 ? at : step === 1 ? -1 : 0;
  for (let i = 1; i <= list.length; i++) {
    if (enter(list[(((start + step * i) % list.length) + list.length) % list.length])) return;
  }
}
