// Which note has which look (REQ-WRK-30). Small enough for startup: the panel that changes
// looks loads on demand.

import { createSignal } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { errorText, host, type NoteLook, type NoteLooks, type VaultEvent } from "../../host";

const [known, setKnown] = createStore<NoteLooks>({ looks: [], notes: {} });
const [panelNote, setPanelNote] = createSignal<string | null>(null);

/** The note whose look the panel shows, or null while it is closed. */
export const lookPanelNote = panelNote;
export const openLookPanel = (path: string) => setPanelNote(path);
export const closeLookPanel = () => setPanelNote(null);

export const looks = (): readonly NoteLook[] => known.looks;
export const lookOf = (path: string): string | undefined => known.notes[path];
export const lookNamed = (name: string | undefined) => known.looks.find((look) => look.name === name);
export const notesWith = (name: string) => Object.keys(known.notes).filter((path) => known.notes[path] === name);

/** A look that sets a color takes the app's own text shades along with it. */
export const hasOwnColors = (name: string | undefined): boolean =>
  lookNamed(name)?.values.some(({ property }) => property === "color" || property === "background-color") ?? false;

let request = 0;

/** Shows what the host answered. An older read still on its way no longer counts. */
export function adoptLooks(next: NoteLooks): void {
  request += 1;
  setKnown("looks", reconcile(next.looks, { key: "name" }));
  setKnown("notes", reconcile(next.notes));
}

/** Reads the looks again. A read that fails keeps what is known, unless another vault opened. */
export async function refreshLooks(reset = false): Promise<void> {
  if (reset) {
    adoptLooks({ looks: [], notes: {} });
    closeLookPanel();
  }
  const mine = ++request;
  try {
    const next = await host.noteLooks();
    if (mine === request) adoptLooks(next);
  } catch (error) {
    if (mine === request) console.error("Could not read the looks:", errorText(error));
  }
}

let timer: ReturnType<typeof setTimeout> | undefined;

export function handleLooksEvent(event: VaultEvent): void {
  if (event.type === "file_renamed") {
    const { from, to } = event;
    if (panelNote() === from) setPanelNote(to);
    const look = known.notes[from];
    // At once, so the note does not lose its look until the next read.
    if (look !== undefined) setKnown("notes", { [from]: undefined, [to]: look } as unknown as NoteLooks["notes"]);
  }
  if (!["file_renamed", "themes_changed", "catalog_sync_updated", "index_updated"].includes(event.type)) return;
  clearTimeout(timer);
  timer = setTimeout(() => void refreshLooks(), 200);
}
