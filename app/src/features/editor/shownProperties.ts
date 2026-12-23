// Which notes have their properties on screen in a panel. A note shows its own line of
// properties only when none does, so the same values are never on screen twice.

import { createEffect, createSignal, onCleanup } from "solid-js";
import type { NotePropertiesPlace } from "../../host";
import { filledSpace } from "../workspace/filledSpace";

/** Where a note draws its properties. Hidden ones still open in the card when asked for. */
export type ShownPlace = Exclude<NotePropertiesPlace, "hidden">;

const [shown, setShown] = createSignal<ReadonlyMap<symbol, string>>(new Map());

/** Reports the note a panel shows the properties of, for as long as the panel lives. */
export function showPropertiesOf(path: () => string | undefined): void {
  const panel = Symbol();
  const report = (current: string | undefined) => setShown((panels) => {
    const next = new Map(panels);
    if (current === undefined) next.delete(panel);
    else next.set(panel, current);
    return next;
  });
  createEffect(() => report(path()));
  onCleanup(() => report(undefined));
}

/** Whether a panel beside the note shows its properties. A space that fills the window hides the panels. */
export function propertiesShownBeside(path: string): boolean {
  return filledSpace() === null && [...shown().values()].includes(path);
}
