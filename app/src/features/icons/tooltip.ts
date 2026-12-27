// One tooltip for the whole app. An element asks for it with `data-tip`, and a button that shows
// only a picture gets it from its `title` or `aria-label` without asking. `data-command` adds the
// command's key. It follows WCAG 1.4.13: Escape dismisses it, the pointer can move onto it, and it
// stays until the pointer or focus leaves.

import "./tooltip.css";

const SHOW_AFTER = 500;
/** After one tooltip closes, the next one opens at once: a row of icons is read by sweeping it. */
const WARM_FOR = 400;
const HIDE_AFTER = 120;
const GAP = 6;
const EDGE = 4;

/** A control with a picture and no words. */
const pictureOnly = (element: Element) =>
  element.matches("button, summary, [role='button'], [role='tab']")
  && element.querySelector(":scope > svg, :scope > img") !== null
  && element.textContent?.trim() === "";

function tipTarget(node: EventTarget | null): HTMLElement | null {
  for (let at = node instanceof Element ? node : null; at; at = at.parentElement) {
    if (!(at instanceof HTMLElement)) continue;
    if (at.dataset.tip) return at;
    if (pictureOnly(at) && (at.getAttribute("aria-label") || at.getAttribute("title"))) return at;
  }
  return null;
}

/** `keysFor` gives the keys of a command as this platform writes them, or "" for none. */
export function installTooltips(keysFor: (command: string) => string = () => ""): () => void {
  const box = document.createElement("div");
  box.className = "app-tooltip";
  box.id = "app-tooltip";
  box.setAttribute("data-part", "tooltip");
  box.setAttribute("data-layer", "overlay");
  box.setAttribute("role", "tooltip");
  box.setAttribute("popover", "manual");

  let target: HTMLElement | null = null;
  let showTimer: number | undefined;
  let hideTimer: number | undefined;
  let hiddenAt = -Infinity;
  let byPointer = false;
  /** What was taken off the target while the tooltip stood in for it, to put back. */
  let restore: (() => void) | null = null;
  const removed = new MutationObserver(() => { if (target && !target.isConnected) hide(); });

  function hide() {
    clearTimeout(showTimer);
    clearTimeout(hideTimer);
    if (box.isConnected) {
      box.remove();
      hiddenAt = performance.now();
    }
    removed.disconnect();
    restore?.();
    restore = null;
    target = null;
  }

  function show() {
    const element = target;
    if (!element?.isConnected) return hide();
    const title = element.getAttribute("title");
    const label = element.getAttribute("aria-label");
    const text = element.dataset.tip || title || label;
    if (!text) return hide();
    const command = element.dataset.command;
    const keys = command ? keysFor(command) : "";
    // With icon names shown the name is already beside the picture, so only a key is worth adding.
    const written = text === label && document.documentElement.hasAttribute("data-icon-names") && pictureOnly(element);
    if (written && !keys) return hide();

    box.replaceChildren(text);
    if (keys) {
      const kbd = document.createElement("kbd");
      kbd.textContent = keys;
      box.append(kbd);
    }
    // Everything outside a modal dialog is inert, so the tooltip goes inside to take the pointer.
    (element.closest("dialog[open]") ?? document.body).append(box);
    box.showPopover?.();
    place(element);

    // The system's own tooltip would open over this one. Keep the name it may have been giving.
    const describedBy = element.getAttribute("aria-describedby");
    if (title !== null) element.removeAttribute("title");
    if (title !== null && label === null) element.setAttribute("aria-label", title);
    // Say the tooltip too only when it adds something to the name.
    const adds = keys !== "" || text !== (label ?? title);
    if (adds) element.setAttribute("aria-describedby", describedBy ? `${describedBy} ${box.id}` : box.id);
    restore = () => {
      if (title !== null && !element.hasAttribute("title")) element.setAttribute("title", title);
      if (title !== null && label === null) element.removeAttribute("aria-label");
      if (!adds) return;
      if (describedBy === null) element.removeAttribute("aria-describedby");
      else element.setAttribute("aria-describedby", describedBy);
    };
    removed.observe(document.body, { childList: true, subtree: true });
  }

  /** Below the control, or above where there is no room, and never off the window. */
  function place(element: HTMLElement) {
    const at = element.getBoundingClientRect();
    const size = box.getBoundingClientRect();
    const below = at.bottom + GAP;
    const top = below + size.height > window.innerHeight - EDGE ? at.top - GAP - size.height : below;
    const left = Math.min(at.left + (at.width - size.width) / 2, window.innerWidth - size.width - EDGE);
    box.style.top = `${Math.round(Math.max(EDGE, top))}px`;
    box.style.left = `${Math.round(Math.max(EDGE, left))}px`;
  }

  function open(element: HTMLElement, wait: number) {
    clearTimeout(hideTimer);
    if (element === target) return;
    const warm = box.isConnected || performance.now() - hiddenAt < WARM_FOR;
    hide();
    target = element;
    showTimer = window.setTimeout(show, warm ? 0 : wait);
  }

  function leave() {
    clearTimeout(hideTimer);
    hideTimer = window.setTimeout(hide, HIDE_AFTER);
  }

  const onOver = (event: Event) => {
    if ((event as PointerEvent).pointerType === "touch") return;
    if (box.contains(event.target as Node)) return clearTimeout(hideTimer);
    const next = tipTarget(event.target);
    if (next) open(next, SHOW_AFTER);
    else if (target) leave();
  };
  const onOut = (event: Event) => {
    // Out of the window: no other element will report the pointer.
    if ((event as PointerEvent).relatedTarget === null && target) leave();
  };
  const onFocus = (event: Event) => {
    // A click also focuses; only the keyboard asks for the name this way.
    const next = byPointer ? null : tipTarget(event.target);
    if (next) open(next, 0);
  };
  const onBlur = (event: Event) => { if (target && event.target === target) hide(); };
  const onKey = (event: KeyboardEvent) => {
    byPointer = false;
    if (event.key === "Escape" && box.isConnected) {
      // Only the tooltip closes: a dialog or menu behind it stays.
      event.preventDefault();
      event.stopPropagation();
      hide();
    } else if (event.key === "Enter" || event.key === " ") hide();
  };
  const onPress = (event: Event) => {
    byPointer = true;
    if (!box.contains(event.target as Node)) hide();
  };
  const onScroll = (event: Event) => {
    if (target && (event.target as Node).contains(target)) hide();
  };

  const listeners: [EventTarget, string, EventListener][] = [
    [document, "pointerover", onOver],
    [document, "pointerout", onOut],
    [document, "focusin", onFocus],
    [document, "focusout", onBlur],
    [window, "keydown", onKey as EventListener],
    [document, "pointerdown", onPress],
    [document, "scroll", onScroll],
    [window, "blur", (event) => { if (event.target === window) hide(); }],
  ];
  for (const [on, type, run] of listeners) on.addEventListener(type, run, true);
  return () => {
    hide();
    for (const [on, type, run] of listeners) on.removeEventListener(type, run, true);
  };
}
