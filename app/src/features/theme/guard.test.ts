// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installGuard, isGuardChord } from "./guard";

let shadow: ShadowRoot;
let remove: () => void;
const on = vi.fn(() => true);
const turnOff = vi.fn();
const chord = (patch: KeyboardEventInit = {}) => new KeyboardEvent("keydown", {
  code: "Backspace", ctrlKey: true, altKey: true, shiftKey: true, bubbles: true, cancelable: true, ...patch,
});
const button = (name: string) => [...shadow.querySelectorAll("button")].find((each) => each.textContent === name)!;
const dialog = () => shadow.querySelector("dialog")!;

beforeEach(() => {
  on.mockReturnValue(true);
  turnOff.mockClear();
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  HTMLDialogElement.prototype.close = function () { this.open = false; };
  const attach = HTMLElement.prototype.attachShadow;
  vi.spyOn(HTMLElement.prototype, "attachShadow").mockImplementation(function (this: HTMLElement, init) {
    shadow = attach.call(this, init);
    return shadow;
  });
  remove = installGuard(on, turnOff);
});

afterEach(() => {
  remove();
  vi.restoreAllMocks();
});

describe("the way back from your own CSS", () => {
  it("opens from the shortcut, outside body, in a root the page's selectors cannot reach", () => {
    window.dispatchEvent(chord());
    const host = document.querySelector<HTMLElement>('[data-part="guard"]')!;
    expect(host.parentElement).toBe(document.documentElement);
    expect(host.shadowRoot).toBeNull();
    expect(document.querySelector("button")).toBeNull();
    expect(dialog().open).toBe(true);
    expect(shadow.activeElement).toBe(button("Turn off free-form CSS"));
    button("Turn off free-form CSS").click();
    expect(turnOff).toHaveBeenCalledOnce();
    expect(dialog().open).toBe(false);
  });

  it("changes nothing when the CSS is kept", () => {
    window.dispatchEvent(chord());
    button("Keep it").click();
    expect(turnOff).not.toHaveBeenCalled();
    expect(dialog().open).toBe(false);
  });

  it("is read before the page's own key handlers, which it keeps the key from", () => {
    const other = vi.fn();
    window.addEventListener("keydown", other, true);
    const event = chord();
    window.dispatchEvent(event);
    window.removeEventListener("keydown", other, true);
    // Handlers added before the guard still run; those added after it do not.
    expect(other).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(true);
  });

  it("does nothing while none of your CSS is on the page", () => {
    on.mockReturnValue(false);
    const event = chord();
    window.dispatchEvent(event);
    expect(document.querySelector('[data-part="guard"]')).toBeNull();
    expect(event.defaultPrevented).toBe(false);
  });

  it("takes Cmd for Ctrl, and needs every key", () => {
    expect(isGuardChord(chord({ ctrlKey: false, metaKey: true }))).toBe(true);
    for (const patch of [{ ctrlKey: false }, { altKey: false }, { shiftKey: false }, { code: "Delete" }]) {
      expect(isGuardChord(chord(patch))).toBe(false);
    }
  });

  it("locks its host and its own pseudo-elements against the page", () => {
    window.dispatchEvent(chord());
    const style = shadow.querySelector("style")!.textContent!;
    expect(style).toContain(":host { display: contents !important; visibility: visible !important;");
    expect(style).toContain(":host::before, :host::after { content: none !important; }");
  });
});
