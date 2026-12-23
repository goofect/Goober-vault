// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { IconButton } from "./IconButton";
import { installTooltips } from "./tooltip";

const Icon = () => <svg />;
let uninstall: () => void;
let dispose: (() => void) | undefined;
let root: HTMLElement;

const tip = () => document.querySelector<HTMLElement>("[role='tooltip']");
const fire = (on: Element, type: string, init: object = {}) =>
  on.dispatchEvent(Object.assign(new Event(type, { bubbles: true, cancelable: true }), init));
const over = (on: Element) => fire(on, "pointerover", { pointerType: "mouse" });
const tabTo = (on: HTMLElement) => {
  window.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab" }));
  on.focus();
};
const press = (key: string) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
  document.body.dispatchEvent(event);
  return event;
};

beforeEach(() => {
  vi.useFakeTimers();
  root = document.body.appendChild(document.createElement("div"));
  uninstall = installTooltips((command) => (command === "new-note" ? "Ctrl+N" : ""));
});
afterEach(() => {
  dispose?.();
  uninstall();
  document.body.replaceChildren();
  vi.useRealTimers();
});

describe("tooltips", () => {
  it("names an icon button on hover after a pause, with the command's key", () => {
    const run = vi.fn();
    dispose = render(() => <IconButton label="New note" icon={Icon} command="new-note" press={run} />, root);
    const button = root.querySelector("button")!;
    expect(button.getAttribute("aria-label")).toBe("New note");
    over(button);
    expect(tip()).toBeNull();
    vi.advanceTimersByTime(500);
    expect(tip()!.textContent).toBe("New noteCtrl+N");
    expect(button.getAttribute("aria-describedby")).toBe("app-tooltip");
    fire(button, "pointerdown");
    expect(tip()).toBeNull();
    expect(button.hasAttribute("aria-describedby")).toBe(false);
    button.click();
    expect(run).toHaveBeenCalledOnce();
  });

  it("shows at once on keyboard focus, and Escape closes only the tooltip", () => {
    dispose = render(() => <IconButton label="Fold" icon={Icon} press={() => {}} />, root);
    tabTo(root.querySelector("button")!);
    vi.advanceTimersByTime(0);
    expect(tip()!.textContent).toBe("Fold");
    // The tooltip says what the name says, so it is not read twice.
    expect(root.querySelector("button")!.hasAttribute("aria-describedby")).toBe(false);
    const behind = vi.fn();
    document.addEventListener("keydown", behind);
    expect(press("Escape").defaultPrevented).toBe(true);
    expect(tip()).toBeNull();
    expect(behind).not.toHaveBeenCalled();
    expect(press("Escape").defaultPrevented).toBe(false);
    document.removeEventListener("keydown", behind);
  });

  it("stays while the pointer is on it, and goes when the pointer leaves", () => {
    dispose = render(() => <><IconButton label="Fold" icon={Icon} press={() => {}} /><p>text</p></>, root);
    over(root.querySelector("button")!);
    vi.advanceTimersByTime(500);
    over(root.querySelector("p")!);
    vi.advanceTimersByTime(60);
    over(tip()!);
    vi.advanceTimersByTime(1000);
    expect(tip()).not.toBeNull();
    over(root.querySelector("p")!);
    vi.advanceTimersByTime(120);
    expect(tip()).toBeNull();
  });

  it("covers a picture-only button that has a title, without the system's tooltip on top", () => {
    root.innerHTML = `<button title="Style this space"><svg></svg></button><button title="More">More words<svg></svg></button>`;
    const [picture, words] = root.querySelectorAll("button");
    over(words);
    vi.advanceTimersByTime(500);
    expect(tip()).toBeNull();
    over(picture);
    vi.advanceTimersByTime(500);
    expect(tip()!.textContent).toBe("Style this space");
    expect(picture.hasAttribute("title")).toBe(false);
    expect(picture.getAttribute("aria-label")).toBe("Style this space");
    press("Escape");
    expect(picture.getAttribute("title")).toBe("Style this space");
    expect(picture.hasAttribute("aria-label")).toBe(false);
  });

  it("does not open for touch, or for focus that a click gave", () => {
    dispose = render(() => <IconButton label="Fold" icon={Icon} press={() => {}} />, root);
    const button = root.querySelector("button")!;
    fire(button, "pointerover", { pointerType: "touch" });
    fire(button, "pointerdown");
    button.focus();
    vi.advanceTimersByTime(1000);
    expect(tip()).toBeNull();
  });

  it("does not repeat a name that is written beside the picture, but still gives the key", () => {
    document.documentElement.setAttribute("data-icon-names", "");
    dispose = render(() => <><IconButton label="Fold" icon={Icon} press={() => {}} /><IconButton label="New note" icon={Icon} command="new-note" press={() => {}} /></>, root);
    const [fold, note] = root.querySelectorAll("button");
    over(fold);
    vi.advanceTimersByTime(500);
    expect(tip()).toBeNull();
    over(note);
    vi.advanceTimersByTime(500);
    expect(tip()!.textContent).toBe("New noteCtrl+N");
    document.documentElement.removeAttribute("data-icon-names");
  });

  it("keeps a button that cannot be used reachable and nameable", () => {
    const run = vi.fn();
    dispose = render(() => <IconButton label="Undo" icon={Icon} disabled press={run} class="extra" />, root);
    const button = root.querySelector("button")!;
    expect(button.className).toBe("icon-button extra");
    expect(button.disabled).toBe(false);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    button.click();
    expect(run).not.toHaveBeenCalled();
    tabTo(button);
    vi.advanceTimersByTime(0);
    expect(tip()!.textContent).toBe("Undo");
  });
});
