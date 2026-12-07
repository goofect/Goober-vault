import { createSignal, For, onCleanup, onMount, Show } from "solid-js";

export interface MenuItem {
  label: string;
  run: () => void;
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
  setMenu({ x, y, items, returnTo });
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
          window.addEventListener("mousedown", away, true);
          window.addEventListener("blur", () => close(false), { once: true });
          onCleanup(() => window.removeEventListener("mousedown", away, true));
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
            role="menu"
            style={{ left: `${Math.min(m().x, window.innerWidth - 220)}px`, top: `${Math.min(m().y, window.innerHeight - 40 * m().items.length)}px` }}
            onKeyDown={onKeyDown}
          >
            <For each={m().items}>
              {(item) => (
                <button
                  class="context-menu-item"
                  role="menuitem"
                  onClick={() => {
                    close();
                    item.run();
                  }}
                >
                  {item.label}
                </button>
              )}
            </For>
          </div>
        );
      }}
    </Show>
  );
}
