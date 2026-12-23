// Which note, space and part of the window has which look (REQ-WRK-30, REQ-WRK-31, REQ-WRK-35). Small enough for startup: the panel that changes
// looks loads on demand.

import { createSignal } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { errorText, host, type LayoutNode, type LookTarget, type NoteLook, type NoteLooks, type VaultEvent } from "../../host";
import { state } from "../../state/vault";

/** The looks there is only one of, so they need no name: every space at once, and parts of the window. */
export type OnlyLook = Exclude<LookTarget, "note" | "space">;
/** What a look can be given to. */
export type Styled =
  | { kind: "note"; path: string }
  | { kind: "space"; layout: string; id: string }
  | { kind: OnlyLook };
export const isOnly = (target: LookTarget): target is OnlyLook => target !== "note" && target !== "space";

const [known, setKnown] = createStore<NoteLooks>({ looks: [], notes: {} });
const [panelFor, setPanelFor] = createSignal<Styled | null>(null);

/** What the panel styles, or null while it is closed. */
export const lookPanelFor = panelFor;
export const styleThis = (styled: Styled) => setPanelFor(styled);
export const openLookPanel = (path: string) => styleThis({ kind: "note", path });
export const closeLookPanel = () => setPanelFor(null);
/** A space of the layout in use. The app's own arrangement has no file to keep its look in. */
export const styleSpace = (id: string | undefined) =>
  styleThis(id && state.activeLayoutId !== null ? { kind: "space", layout: state.activeLayoutId, id } : { kind: "all_spaces" });

export const looks = (): readonly NoteLook[] => known.looks;
export const lookOf = (path: string): string | undefined => known.notes[path];
export const lookNamed = (name: string | undefined, target: LookTarget = "note") =>
  known.looks.find((look) => look.target === target && look.name === name);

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

/** The name of the look something has. A look there is only one of has the empty name. */
export function lookNameOf(styled: Styled): string | undefined {
  if (styled.kind === "note") return lookOf(styled.path);
  return styled.kind === "space" ? spaceLooks(styled.layout)[styled.id] : lookNamed("", styled.kind)?.name;
}

/** How many notes, or spaces of any layout, have a look. */
export const countWith = (name: string, target: LookTarget): number => target === "note"
  ? notesWith(name).length
  : (state.layoutRegistry?.layouts ?? []).reduce((sum, { spec }) => sum + Object.values(spaceLooks(spec.id)).filter((look) => look === name).length, 0);
export const notesWith = (name: string) => Object.keys(known.notes).filter((path) => known.notes[path] === name);

/** A look that sets a color takes the app's own text shades along with it. */
export const hasOwnColors = (name: string | undefined, target: LookTarget = "note"): boolean =>
  lookNamed(name, target)?.values.some(({ property }) => property === "color" || property === "background-color") ?? false;

/** What the look of a part of the window sets, so that what is in the part can follow (workspace.css). */
export function dressOf(target: OnlyLook) {
  const values = lookNamed("", target)?.values ?? [];
  const sets = (...properties: string[]) => (values.some(({ property }) => properties.includes(property)) ? "" : undefined);
  return { "data-own-colors": sets("color", "background-color"), "data-own-size": sets("font-size") };
}
export const surfaceOf = (target: OnlyLook) => lookNamed("", target)?.values.find(({ property }) => property === "background-color")?.value;

/** A typeface chosen for a note is for its headings too, unless they have their own. */
export const hasOwnFont = (name: string | undefined): boolean => {
  const values = lookNamed(name, "note")?.values ?? [];
  const sets = (wanted: string) => values.some(({ property }) => property === wanted);
  return sets("font-family") && !sets("--font-heading");
};

let request = 0;

/** Shows what the host answered. An older read still on its way no longer counts. */
export function adoptLooks(next: NoteLooks): void {
  request += 1;
  setKnown("looks", reconcile(next.looks, { key: null }));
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
