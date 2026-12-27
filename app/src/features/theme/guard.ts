// The way back that a person's own CSS cannot reach (REQ-WRK-63). The panel lives in a closed
// shadow root, where the page's selectors do not match, and its shortcut is read before any
// other key handler and from no keymap file.

/** What the shadow root's host keeps whatever the page says: for `!important`, a shadow
 *  root's own `:host` rules win over the document's. */
const LOCK = `
:host { display: contents !important; visibility: visible !important; content-visibility: visible !important; zoom: 1 !important; }
:host::before, :host::after { content: none !important; }
`;

/** Every value is set here: inherited ones and the app's tokens could be changed from outside,
 *  so none is used. The colors are the system's own. */
const LOOK = `
dialog { all: initial; display: none; }
dialog[open] { display: grid; gap: 12px; position: fixed; top: 15vh; left: 0; right: 0; margin: 0 auto; width: max-content; max-width: calc(100vw - 32px); box-sizing: border-box; padding: 16px; color-scheme: light dark; background: Canvas; color: CanvasText; border: 2px solid CanvasText; border-radius: 8px; font: 14px/1.4 system-ui, sans-serif; }
dialog::backdrop { background: rgb(0 0 0 / 0.5); }
h2 { all: initial; color-scheme: inherit; display: block; color: CanvasText; font: 600 16px/1.4 system-ui, sans-serif; }
p { all: initial; color-scheme: inherit; display: block; color: CanvasText; font: 14px/1.4 system-ui, sans-serif; }
div { display: flex; gap: 8px; justify-content: flex-end; }
button { all: initial; color-scheme: inherit; display: inline-block; padding: 6px 12px; border: 1px solid CanvasText; border-radius: 6px; background: ButtonFace; color: ButtonText; font: 14px/1.4 system-ui, sans-serif; cursor: pointer; }
button:focus-visible { outline: 2px solid Highlight; outline-offset: 2px; }
`;

/** Ctrl or Cmd, Alt, Shift and Backspace. */
export const isGuardChord = (event: KeyboardEvent) => event.code === "Backspace"
  && event.altKey && event.shiftKey && (event.ctrlKey || event.metaKey);

const element = <K extends keyof HTMLElementTagNameMap>(tag: K, text = "") => {
  const made = document.createElement(tag);
  made.textContent = text;
  return made;
};

/** Listens for the shortcut while `on` says the person's CSS is on the page. Returns a remover. */
export function installGuard(on: () => boolean, turnOff: () => void): () => void {
  const host = document.createElement("div");
  host.dataset.part = "guard";
  const shadow = host.attachShadow({ mode: "closed" });
  const style = element("style", LOCK + LOOK);
  const dialog = element("dialog");
  const title = element("h2", "Turn off your own CSS?");
  title.id = "title";
  dialog.setAttribute("aria-labelledby", title.id);
  const off = element("button", "Turn off free-form CSS");
  const keep = element("button", "Keep it");
  off.type = keep.type = "button";
  off.addEventListener("click", () => {
    dialog.close();
    turnOff();
  });
  keep.addEventListener("click", () => dialog.close());
  const buttons = element("div");
  buttons.append(keep, off);
  dialog.append(title, element("p", "Your stylesheet file is not changed."), buttons);
  // Keys pressed in the panel are its own, not the app's.
  dialog.addEventListener("keydown", (event) => event.stopPropagation());
  shadow.append(style, dialog);

  const onKey = (event: KeyboardEvent) => {
    if (!isGuardChord(event) || !on()) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    // Outside `body`, so that nothing done to the page's content reaches it.
    if (!host.isConnected) document.documentElement.append(host);
    // A modal dialog of its own, so it lies over the palette or any other dialog already open.
    if (!dialog.open) dialog.showModal();
    // Enter then turns the CSS off, even if something kept the panel from being seen.
    off.focus();
  };
  window.addEventListener("keydown", onKey, true);
  return () => {
    window.removeEventListener("keydown", onKey, true);
    host.remove();
  };
}
