import { onCleanup } from "solid-js";

/** A toolbar menu closes on Escape, on a press outside it, and when a menu beside it opens. */
export function viewMenu(menu: HTMLDetailsElement) {
  const onPress = (event: Event) => {
    if (menu.open && !menu.contains(event.target as Node)) menu.open = false;
  };
  const onKey = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || !menu.open || event.defaultPrevented) return;
    event.preventDefault();
    const within = menu.contains(document.activeElement);
    menu.open = false;
    if (within) menu.querySelector("summary")?.focus();
  };
  // Opened by key, a menu gets no press outside the other one.
  const onToggle = () => {
    if (!menu.open) return;
    for (const other of menu.parentElement?.querySelectorAll<HTMLDetailsElement>(":scope > details[open]") ?? []) {
      if (other !== menu) other.open = false;
    }
  };
  document.addEventListener("pointerdown", onPress, true);
  document.addEventListener("keydown", onKey);
  menu.addEventListener("toggle", onToggle);
  onCleanup(() => {
    document.removeEventListener("pointerdown", onPress, true);
    document.removeEventListener("keydown", onKey);
  });
}
