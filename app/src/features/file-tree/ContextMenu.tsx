import { type Component, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { Dynamic } from "solid-js/web";
import { CheckIcon } from "../icons";
import { dressOf } from "../theme/apply";

export interface MenuItem {
  label: string;
  run: () => void;
  icon?: Component;
  /** Shortcut shown at the right, as written ("F2", "⌘N"). */
  keys?: string;
  /** Destroys or removes something: drawn in the danger colour, after a separator. */
  danger?: boolean;
  /** An item that is on or off. It shows a check mark when on, in place of its icon. */
  checked?: boolean;
  /** Shown but not usable now. It can still be reached, so its name can be read. */
  disabled?: boolean;
  /** Starts a new group: a line is drawn above it. */
  separated?: boolean;
}

const MAC = /Mac|iPhone|iPad/.test(navigator.platform);
const ARROWS: Record<string, string> = { left: "←", right: "→", up: "↑", down: "↓" };
/** "Mod+Shift+N" as this platform writes it. */
export function keyLabel(keys: string): string {
  // The registry writes an arrow key by the browser's name for it, such as "Arrowleft".
  const written = keys.replace(/Arrow(left|right|up|down)/i, (_, way: string) => ARROWS[way.toLowerCase()]);
  if (!MAC) return written.replace("Mod", "Ctrl");
  return written
    .replace("Mod+", "⌘").replace("Shift+", "⇧").replace("Alt+", "⌥").replace("Backspace", "⌫")
    .replace(/\+/g, "");
}

interface Open {
  x: number;
  y: number;
  items: MenuItem[];
  /** Where focus goes back to when the menu closes. */
  returnTo: HTMLElement | null;
  /** The menu ends at `x` instead of starting there. */
  ends: boolean;
}

const [menu, setMenu] = createSignal<Open | null>(null);
/** What the press that just closed a menu was on, until that press is over. */
let dismissedOn: Node | null = null;

/** Whether the press now under way closed a menu by landing on `element`. */
export const justDismissedOn = (element: HTMLElement) => dismissedOn !== null && element.contains(dismissedOn);

export function openMenu(x: number, y: number, items: MenuItem[], returnTo: HTMLElement | null = null, ends = false) {
  if (items.length) setMenu({ x, y, items, returnTo, ends });
}

/** Opens a menu on right click, Shift+F10 or the Menu key, for any element. `items` is asked each
 *  time, so it can follow what is selected. Returns how to take the listeners off again. */
export function attachContextMenu(element: HTMLElement, items: () => MenuItem[]): () => void {
  const focused = () => (element.contains(document.activeElement) ? document.activeElement as HTMLElement : element);
  const onContextMenu = (event: MouseEvent) => {
    const list = items();
    if (!list.length) return;
    event.preventDefault();
    event.stopPropagation();
    openMenu(event.clientX, event.clientY, list, focused());
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey)) return;
    const list = items();
    if (!list.length) return;
    // Claimed here, so the webview does not send a second "contextmenu" for the same key.
    event.preventDefault();
    event.stopPropagation();
    const at = focused();
    const box = at.getBoundingClientRect();
    openMenu(box.left, box.bottom, list, at);
  };
  element.addEventListener("contextmenu", onContextMenu);
  element.addEventListener("keydown", onKeyDown);
  return () => {
    element.removeEventListener("contextmenu", onContextMenu);
    element.removeEventListener("keydown", onKeyDown);
  };
}

function close(restore = true) {
  const m = menu();
  setMenu(null);
  if (restore) m?.returnTo?.focus();
}

/** One context menu for the app: a list of named actions where it was asked for. */
export function ContextMenu() {
  return (
    <Show when={menu()}>
      {(m) => {
        let el!: HTMLDivElement;
        onMount(() => {
          // Kept on screen by its real size, which checks and separators change.
          const left = m().ends ? m().x - el.offsetWidth : m().x;
          el.style.left = `${Math.max(4, Math.min(left, window.innerWidth - el.offsetWidth - 4))}px`;
          el.style.top = `${Math.max(4, Math.min(m().y, window.innerHeight - el.offsetHeight - 4))}px`;
          el.querySelector<HTMLElement>("button")?.focus();
          const away = (e: MouseEvent) => {
            if (el.contains(e.target as Node)) return;
            dismissedOn = e.target as Node;
            window.addEventListener("click", () => { dismissedOn = null; }, { once: true });
            close(false);
          };
          const leave = () => close(false);
          window.addEventListener("mousedown", away, true);
          window.addEventListener("blur", leave);
          onCleanup(() => {
            window.removeEventListener("mousedown", away, true);
            window.removeEventListener("blur", leave);
          });
        });
        function onKeyDown(e: KeyboardEvent) {
          const buttons = [...el.querySelectorAll<HTMLElement>("button")];
          const i = buttons.indexOf(document.activeElement as HTMLElement);
          if (e.key === "Escape") close();
          else if (e.key === "ArrowDown") buttons[(i + 1) % buttons.length]?.focus();
          else if (e.key === "ArrowUp") buttons[(i - 1 + buttons.length) % buttons.length]?.focus();
          else if (e.key === "Tab") close();
          else if (e.key === "Home") buttons[0]?.focus();
          else if (e.key === "End") buttons.at(-1)?.focus();
          else if (e.key.length === 1 && e.key !== " " && !e.ctrlKey && !e.metaKey && !e.altKey) {
            // A letter goes to the next item that starts with it.
            const after = [...buttons.slice(i + 1), ...buttons.slice(0, i + 1)];
            after.find((button) => button.querySelector("[data-part=menu-label]")?.textContent?.trim().toLowerCase().startsWith(e.key.toLowerCase()))?.focus();
          }
          else return;
          e.preventDefault();
        }
        return (
          <div
            ref={el}
            data-part="menu"
            data-layer="overlay"
            {...dressOf("menu")}
            role="menu"
            style={{ left: `${m().x}px`, top: `${m().y}px` }}
            onKeyDown={onKeyDown}
          >
            <For each={m().items}>
              {(item, i) => (
                <>
                  <Show when={i() > 0 && (item.separated || (item.danger && !m().items[i() - 1].danger))}>
                    <hr data-part="menu-separator" role="separator" />
                  </Show>
                  <button
                    data-part="menu-item"
                    role={item.checked === undefined ? "menuitem" : "menuitemcheckbox"}
                    aria-checked={item.checked}
                    aria-disabled={item.disabled || undefined}
                    data-danger={item.danger ? "" : undefined}
                    onClick={() => {
                      if (item.disabled) return;
                      close();
                      item.run();
                    }}
                  >
                    <Show when={item.checked} fallback={<Show when={item.icon}>{(icon) => <Dynamic component={icon()} aria-hidden="true" />}</Show>}>
                      <CheckIcon aria-hidden="true" />
                    </Show>
                    <span data-part="menu-label">{item.label}</span>
                    <Show when={item.keys}>{(k) => <kbd data-part="menu-keys">{keyLabel(k())}</kbd>}</Show>
                  </button>
                </>
              )}
            </For>
          </div>
        );
      }}
    </Show>
  );
}
