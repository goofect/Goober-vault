// A still picture of a space as the window shows it, for the Layout editor to move, lift and resize
// while the real one waits underneath (REQ-WRK-26). It is a copy of the page's own elements, so it
// looks the same in any theme. Nothing in it can be reached.

import { createEffect, createSignal, on, onCleanup, onMount } from "solid-js";

/** The window's own element, which comes before the editor's pictures of it in the page. */
const windowOf = () => {
  const shell = document.querySelector<HTMLElement>("[data-part='shell']");
  return shell?.closest(".arrange") ? null : shell;
};

/** A space that opens anew is empty at first, so a picture waits until nothing has changed for a while. */
const QUIET = 160;

/** A picture of each space asked for, by its number in the editor. They are taken again whenever the
 *  window changes, and the last one is kept while the window has none, such as before a save. */
export function createPictures(wanted: () => readonly { id: number; spaceId: string }[]) {
  const [pictures, setPictures] = createSignal<ReadonlyMap<number, HTMLElement>>(new Map());
  const take = () => {
    const shell = windowOf();
    const taken = shell ? wanted().flatMap(({ id, spaceId }) => {
      const picture = pictureOf(shell, spaceId);
      return picture ? [[id, picture] as const] : [];
    }) : [];
    if (taken.length) setPictures((before) => new Map([...before, ...taken]));
  };
  createEffect(on(() => wanted().length, take));
  onMount(() => {
    const shell = windowOf();
    if (!shell) return;
    let soon: ReturnType<typeof setTimeout> | undefined;
    const observer = new MutationObserver(() => {
      clearTimeout(soon);
      soon = setTimeout(take, QUIET);
    });
    observer.observe(shell, { childList: true, subtree: true, characterData: true });
    onCleanup(() => { observer.disconnect(); clearTimeout(soon); });
  });
  return pictures;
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
function pictureOf(shell: HTMLElement, id: string): HTMLElement | null {
  const live = [...shell.querySelectorAll<HTMLElement>("[data-space-id]")].find((each) => each.dataset.spaceId === id);
  if (!live) return null;
  const copy = still(live);
  copy.style.cssText += ";position:absolute;inset:0;width:100%;height:100%;transform:none";
  // Styles reach a space through what it lies in, so the copy lies in empty copies of that.
  let outer = copy;
  for (let parent = live.parentElement; parent; parent = parent === shell ? null : parent.parentElement) {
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

function still(live: HTMLElement): HTMLElement {
  const copy = live.cloneNode(true) as HTMLElement;
  const originals = [live, ...live.querySelectorAll("*")];
  [copy, ...copy.querySelectorAll("*")].forEach((each, index) => {
    const from = originals[index]!;
    each.removeAttribute("id");
    if (from.scrollTop || from.scrollLeft) scrolled.set(each, [from.scrollLeft, from.scrollTop]);
    if (from instanceof HTMLCanvasElement && from.width && from.height) (each as HTMLCanvasElement).getContext("2d")?.drawImage(from, 0, 0);
    // A copied frame or film would load and play again.
    if (from instanceof HTMLIFrameElement || from instanceof HTMLMediaElement) each.removeAttribute("src");
  });
  return copy;
}
