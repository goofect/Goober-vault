import type { Setter } from "solid-js";

type Box = HTMLInputElement | HTMLSelectElement;

/** Keeps the person's place while values are saved and read back: which text a box has already
 *  given to a write, and the focus of a row that is built again because its value changed. */
export function createKeepPlace(setListDraftValues: Setter<Record<string, string>>) {
  const sent = new WeakMap<Element, string>();
  const drafts = new WeakMap<Element, string>();
  let held: { key: string; label: string | null; isNew: boolean; typed?: string; type?: string } | undefined;

  const unsent = (box: Box) => box.value !== "" && sent.get(box) !== box.value;

  /** Text typed into a list's box and not yet given to a write. */
  const unsentItem = (box: Element) => drafts.has(box) && unsent(box as Box);

  /** Writes what a box holds, once: Enter writes it and leaves the focus there, so leaving the box comes second. */
  function commitOnce(box: Box, write: () => Promise<boolean>) {
    const raw = box.value;
    if (sent.get(box) === raw) return;
    sent.set(box, raw);
    void write().then((saved) => { if (!saved) sent.delete(box); });
  }

  /** The row for `key` goes. Holds its focus for a row built in its place in the same update. `sameItem`
   *  says whether the list still has the same item in a place, so that text typed over it can stay. */
  function letGo(row: HTMLElement, key: string, sameItem: (index: number) => boolean) {
    const active = document.activeElement;
    let kept: string | undefined;
    if (active && row.contains(active)) {
      const isNew = active.hasAttribute("data-empty-slot");
      held = { key, label: active.getAttribute("aria-label"), isNew };
      const draft = drafts.get(active);
      const box = active as Box;
      if (draft !== undefined) {
        if (unsentItem(box) && (isNew || sameItem(Number(draft.slice(key.length + 1))))) kept = draft;
      } else if (isNew && active.matches("input:not([role=combobox])") && unsent(box)) {
        Object.assign(held, { typed: box.value, type: box.type });
      }
      queueMicrotask(() => { held = undefined; });
    }
    setListDraftValues((values) => Object.fromEntries(Object.entries(values)
      .filter(([draft]) => !draft.startsWith(`${key}:`) || draft === kept)));
  }

  function takeUp(row: HTMLElement, key: string) {
    if (held?.key !== key) return;
    const { label, isNew, typed, type } = held;
    const controls = [...row.querySelectorAll<HTMLElement>("input, select, button")];
    const control = (isNew && controls.find((each) => each.hasAttribute("data-empty-slot")))
      || controls.find((each) => each.getAttribute("aria-label") === label)
      || controls.find((each) => each.matches(".property-inspector-add-item")) || controls[0];
    control?.focus();
    // More was typed into an empty box after its first text was sent: that is written too.
    if (typed !== undefined && control instanceof HTMLInputElement && control.type === type) {
      control.value = typed;
      control.dispatchEvent(new Event("change", { bubbles: true }));
    }
  }

  return { commitOnce, unsentItem, typing: (box: Element, draft: string) => void drafts.set(box, draft), letGo, takeUp };
}

export type KeepPlace = ReturnType<typeof createKeepPlace>;
