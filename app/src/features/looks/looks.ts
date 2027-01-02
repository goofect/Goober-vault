// Which note and space has which look, and the CSS of the looks (REQ-WRK-30, REQ-WRK-31, REQ-WRK-59).
// Small enough for startup: the panel that changes looks loads on demand.

import { createSignal } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { errorText, host, type LayoutNode, type LookTarget, type LookValue, type NoteLook, type NoteLooks, type VaultEvent } from "../../host";
import { notifyAppearanceChanged, showsDark } from "../../state/appearance";
import { setState, state } from "../../state/vault";
import { noteThemes, showNoteThemes } from "../theme/apply";

/** What a look can be given to. */
export type Styled =
  | { kind: "note"; path: string }
  | { kind: "space"; layout: string; id: string };

const [known, setKnown] = createStore<Omit<NoteLooks, "css" | "themes">>({ looks: [], notes: {} });
const [panelFor, setPanelFor] = createSignal<Styled | null>(null);

/** What the panel styles, or null while it is closed. */
export const lookPanelFor = panelFor;
export const styleThis = (styled: Styled) => setPanelFor(styled);
export const openLookPanel = (path: string) => styleThis({ kind: "note", path });
export const closeLookPanel = () => setPanelFor(null);
/** A space of the layout in use. The app's own arrangement has no file to keep its look in. */
export const styleSpace = (id: string | undefined) => {
  if (id && state.activeLayoutId !== null) styleThis({ kind: "space", layout: state.activeLayoutId, id });
  else setState("notice", "One space can be styled once the folder has a layout. \"Edit theme\" styles every space.");
};

export const looks = (): readonly NoteLook[] => known.looks;
export const lookOf = (path: string): string | undefined => known.notes[path];
export const lookNamed = (name: string | undefined, target: LookTarget = "note") =>
  known.looks.find((look) => look.target === target && look.name === name);

/** The theme a note has of its own, or none when its look names none or one that does not load. */
export function themeOf(path: string): string | undefined {
  const id = lookNamed(lookOf(path))?.values.find(({ property }) => property === "theme")?.value;
  return id !== undefined && noteThemes().has(id) ? id : undefined;
}

/** The look of every space or dock of a layout that has one, by its ID. */
export function spaceLooks(layoutId: string): Record<string, string> {
  const spec = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId)?.spec;
  const found: Record<string, string> = {};
  const visit = (node: LayoutNode) => {
    if (node.node_type === "split") node.children.forEach((child) => visit(child.node));
    else if (node.node_type === "tabs" && node.look) found[node.id] = node.look;
  };
  if (spec) {
    visit(spec.root);
    for (const dock of spec.docks) if (dock.look && dock.root.node_type === "tabs") found[dock.root.id] = dock.look;
    spec.floating?.forEach((piece) => visit(piece.root));
  }
  return found;
}

/** The name of the look something has. */
export const lookNameOf = (styled: Styled): string | undefined =>
  styled.kind === "note" ? lookOf(styled.path) : spaceLooks(styled.layout)[styled.id];

/** How many notes, or spaces of any layout, have a look. */
export const countWith = (name: string, target: LookTarget): number => target === "note"
  ? notesWith(name).length
  : (state.layoutRegistry?.layouts ?? []).reduce((sum, { spec }) => sum + Object.values(spaceLooks(spec.id)).filter((look) => look === name).length, 0);
export const notesWith = (name: string) => Object.keys(known.notes).filter((path) => known.notes[path] === name);

/** What a look shows now: its values, with those for dark over them while dark shows. */
export function shownValues(look: NoteLook | undefined): LookValue[] {
  if (!look) return [];
  if (!showsDark() || !look.dark?.length) return look.values;
  const replaced = new Set(look.dark.map(({ property }) => property));
  return [...look.values.filter(({ property }) => !replaced.has(property)), ...look.dark];
}

/** A look that sets a color takes the app's own text shades along with it. */
export const hasOwnColors = (name: string | undefined, target: LookTarget = "note"): boolean =>
  shownValues(lookNamed(name, target)).some(({ property }) => property === "color" || property === "background-color");

/** A note with a paper color of its own, which what floats over the note takes too. */
export const hasOwnPaper = (name: string | undefined): boolean =>
  shownValues(lookNamed(name, "note")).some(({ property }) => property === "background-color");

/** A typeface chosen for a note is for its headings too, unless they have their own. */
export const hasOwnFont = (name: string | undefined): boolean => {
  const values = lookNamed(name, "note")?.values ?? [];
  const sets = (wanted: string) => values.some(({ property }) => property === wanted);
  return sets("font-family") && !sets("--font-heading");
};

let request = 0;
let sheet: CSSStyleSheet | null = null;
let drawn = "";

/** Puts the CSS of the looks in the last layer, over the theme and the vault's own CSS. */
function draw(css: string): void {
  if (css === drawn) return;
  drawn = css;
  const others = document.adoptedStyleSheets.filter((other) => other !== sheet);
  sheet = css ? new CSSStyleSheet() : null;
  sheet?.replaceSync(`@layer looks {\n${css}\n}`);
  document.adoptedStyleSheets = sheet ? [...others, sheet] : others;
  notifyAppearanceChanged();
}

/** False when the looks as drawn make a line of a note change height with the cursor. */
export async function looksKeepLines(): Promise<boolean> {
  const checked = sheet;
  if (!checked) return true;
  // The check draws a real note. Taking it from the workspace keeps the editor in that one
  // chunk, which is loading anyway.
  const { lineHeightsMove } = await import("../workspace/Workspace");
  return checked !== sheet || !lineHeightsMove(drawn, checked);
}

/** Shows what the host answered. An older read still on its way no longer counts. */
export function adoptLooks(next: NoteLooks): void {
  request += 1;
  draw(next.css);
  showNoteThemes(next.themes);
  setKnown("looks", reconcile(next.looks, { key: null }));
  setKnown("notes", reconcile(next.notes));
}

/** Reads the looks again. A read that fails keeps what is known, unless another vault opened. */
export async function refreshLooks(reset = false): Promise<void> {
  if (reset) {
    adoptLooks({ looks: [], notes: {}, css: "", themes: [] });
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
    const shown = panelFor();
    if (shown?.kind === "note" && shown.path === from) openLookPanel(to);
    const look = known.notes[from];
    // At once, so the note does not lose its look until the next read.
    if (look !== undefined) setKnown("notes", { [from]: undefined, [to]: look } as unknown as NoteLooks["notes"]);
  }
  if (!["file_renamed", "themes_changed", "catalog_sync_updated", "index_updated"].includes(event.type)) return;
  clearTimeout(timer);
  timer = setTimeout(() => void refreshLooks(), 200);
}
