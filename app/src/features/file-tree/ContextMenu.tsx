import { type Component, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { Dynamic } from "solid-js/web";
import { dressOf, surfaceOf } from "../looks/looks";

export interface MenuItem {
  label: string;
  run: () => void;
  icon?: Component;
  /** Shortcut shown at the right, as written ("F2", "⌘N"). */
  keys?: string;
  /** Destroys or removes something: drawn in the danger colour, after a separator. */
  danger?: boolean;
}

const MAC = /Mac|iPhone|iPad/.test(navigator.platform);
/** "Mod+Shift+N" as this platform writes it. */
export function keyLabel(keys: string): string {
  if (!MAC) return keys.replace("Mod", "Ctrl");
  return keys
    .replace("Mod+", "⌘").replace("Shift+", "⇧").replace("Alt+", "⌥").replace("Backspace", "⌫")
    .replace(/\+/g, "");
}

interface Open {
  x: number;
  y: number;
  items: MenuItem[];
  /** Where focus goes back to when the menu closes. */
  returnTo: HTMLElement | null;
}

const [menu, setMenu] = createSignal<Open | null>(null);

export function openMenu(x: number, y: number, items: MenuItem[], returnTo: HTMLElement | null = null) {
  if (items.length) setMenu({ x, y, items, returnTo });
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
          el.querySelector<HTMLElement>("button")?.focus();
          const away = (e: MouseEvent) => {
            if (!el.contains(e.target as Node)) close(false);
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
          else return;
          e.preventDefault();
        }
        return (
          <div
            ref={el}
            class="context-menu"
            data-part="menu"
            {...dressOf("menus")}
            role="menu"
            style={{ "--space-surface": surfaceOf("menus"), left: `${Math.max(4, Math.min(m().x, window.innerWidth - 240))}px`, top: `${Math.max(4, Math.min(m().y, window.innerHeight - 30 * m().items.length - 24))}px` }}
            onKeyDown={onKeyDown}
          >
            <For each={m().items}>
              {(item, i) => (
                <>
                  <Show when={item.danger && i() > 0 && !m().items[i() - 1].danger}>
                    <hr class="context-menu-separator" role="separator" />
                  </Show>
                  <button
                    class="context-menu-item"
                    role="menuitem"
                    data-danger={item.danger ? "" : undefined}
                    onClick={() => {
                      close();
                      item.run();
                    }}
                  >
                    <Show when={item.icon}>{(icon) => <Dynamic component={icon()} aria-hidden="true" />}</Show>
                    <span class="context-menu-label">{item.label}</span>
                    <Show when={item.keys}>{(k) => <kbd class="context-menu-keys">{keyLabel(k())}</kbd>}</Show>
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
