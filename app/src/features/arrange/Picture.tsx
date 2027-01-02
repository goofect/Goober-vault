// A still picture of a space as the window shows it, for the Layout editor to move, lift and resize
// while the real one waits underneath (REQ-WRK-26). It is a copy of the page's own elements, so it
// looks the same in any theme. Nothing in it can be reached.

import { createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { live, MOVING } from "../motion/live";

/** The window's own element, which comes before the editor's pictures of it in the page. */
const windowOf = () => {
  const shell = document.querySelector<HTMLElement>("[data-part='shell']");
  return shell?.closest(".arrange") ? null : shell;
};

/** A picture waits until nothing has changed for this long, and one that shows much less than the last
 *  for this much longer. In milliseconds. */
const QUIET = 120;
const LATE = 1200;

/** A picture of each space asked for, by its number in the editor. They are taken again whenever the
 *  window changes, and the last one is kept while the window has none, such as before a save. */
export function createPictures(wanted: () => readonly { id: number; spaceId: string; kinds: readonly string[] }[]) {
  const [pictures, setPictures] = createSignal<ReadonlyMap<number, HTMLElement>>(new Map());
  let soon: ReturnType<typeof setTimeout> | undefined;
  let late: ReturnType<typeof setTimeout> | undefined;
  /** What moves in the pictures, by what it is a copy of. It goes on in the next picture of the same. */
  const moving = new Map<Element, { at: HTMLElement; stop: () => void }>();
  const move = (from: Element) => {
    const had = moving.get(from);
    if (had) return had.at;
    const at = document.createElement("span");
    at.style.display = "contents";
    const draw = live.get(from);
    if (draw) moving.set(from, { at, stop: draw(at) });
    return at;
  };
  const stopAll = (gone: (at: HTMLElement) => boolean) => moving.forEach(({ at, stop }, from) => {
    if (!gone(at)) return;
    stop();
    moving.delete(from);
  });
  /** What a space shows is read anew when it is put elsewhere. Until then the picture it has is truer. */
  const take = (whatever = false) => {
    const shell = windowOf();
    if (!shell) return;
    const before = pictures();
    let waits = false;
    const taken = wanted().flatMap(({ id, spaceId, kinds }) => {
      const picture = pictureOf(shell, spaceId, kinds, move);
      const had = before.get(id)?.textContent?.length ?? 0;
      if (picture && !whatever && picture.textContent!.length < had / 2) waits = true;
      else if (picture) return [[id, picture] as const];
      return [];
    });
    clearTimeout(late);
    if (waits) late = setTimeout(() => take(true), LATE);
    if (!taken.length) return;
    const now = setPictures(new Map([...before, ...taken]));
    stopAll((at) => ![...now.values()].some((picture) => picture.contains(at)));
  };
  const many = createMemo(() => wanted().length);
  createEffect(on(many, () => take()));
  onMount(() => {
    const shell = windowOf();
    if (!shell) return;
    const observer = new MutationObserver((changes) => {
      // A piece that moves does so in its picture too.
      if (changes.every(({ target }) => (target instanceof Element ? target : target.parentElement)?.closest(`[${MOVING}]`))) return;
      clearTimeout(soon);
      soon = setTimeout(() => take(), QUIET);
    });
    observer.observe(shell, { childList: true, subtree: true, characterData: true });
    onCleanup(() => { observer.disconnect(); clearTimeout(soon); clearTimeout(late); stopAll(() => true); });
  });
  /** Plays what moves in this picture once more. */
  const again = (id: number) => moving.forEach((each, from) => {
    if (!pictures().get(id)?.contains(each.at)) return;
    each.stop();
    each.stop = live.get(from)!(each.at);
  });
  return { pictures, again };
}

export function Picture(props: { of: HTMLElement | undefined }) {
  let frame!: HTMLDivElement;
  createEffect(() => {
    frame.replaceChildren(...(props.of ? [props.of] : []));
    if (props.of) scrollPicture(props.of);
  });
  return <div ref={frame} class="arrange-picture" aria-hidden="true" inert />;
}

/** The space or floating piece with this ID in the window, copied. Null while the window has none. */
function pictureOf(shell: HTMLElement, id: string, kinds: readonly string[], move: (from: Element) => HTMLElement): HTMLElement | null {
  const from = [...shell.querySelectorAll<HTMLElement>("[data-space-id]")].find((each) => each.dataset.spaceId === id);
  // Right after a change the window still has what was in this place before.
  const kind = from?.querySelector<HTMLElement>("[data-panel-kind]")?.dataset.panelKind;
  if (!from || (kind !== undefined && !kinds.includes(kind))) return null;
  const copy = still(from, move);
  copy.style.cssText += ";position:absolute;inset:0;width:100%;height:100%;transform:none";
  // Styles reach a space through what it lies in, so the copy lies in empty copies of that.
  let outer = copy;
  for (let parent = from.parentElement; parent; parent = parent === shell ? null : parent.parentElement) {
    const around = parent.cloneNode(false) as HTMLElement;
    around.removeAttribute("id");
    around.removeAttribute("aria-label");
    around.removeAttribute("role");
    around.style.cssText = "display:contents";
    around.append(outer);
    outer = around;
  }
  return outer;
}

/** Scrolled to where the page is. Only what is on the page has somewhere to scroll. */
const scrolled = new WeakMap<Element, readonly [number, number]>();
export function scrollPicture(picture: HTMLElement) {
  for (const each of picture.querySelectorAll("*")) {
    const at = scrolled.get(each);
    if (at) each.scrollTo?.({ left: at[0], top: at[1], behavior: "instant" });
  }
}

function still(original: HTMLElement, move: (from: Element) => HTMLElement): HTMLElement {
  const copy = original.cloneNode(true) as HTMLElement;
  const originals = [original, ...original.querySelectorAll("*")];
  const moved: [Element, Element][] = [];
  [copy, ...copy.querySelectorAll("*")].forEach((each, index) => {
    const from = originals[index]!;
    each.removeAttribute("id");
    if (from.hasAttribute(MOVING)) moved.push([each, from]);
    // What scrolls is painted by itself, and comes out blank for a moment each time it changes size.
    if (/auto|scroll/.test(getComputedStyle(from).overflow)) (each as HTMLElement).style.overflow = "hidden";
    if (from.scrollTop || from.scrollLeft) scrolled.set(each, [from.scrollLeft, from.scrollTop]);
    if (from instanceof HTMLCanvasElement && from.width && from.height) (each as HTMLCanvasElement).getContext("2d")?.drawImage(from, 0, 0);
    // A copied frame or film would load and play again.
    if (from instanceof HTMLIFrameElement || from instanceof HTMLMediaElement) each.removeAttribute("src");
  });
  for (const [each, from] of moved) each.replaceWith(move(from));
  return copy;
}
