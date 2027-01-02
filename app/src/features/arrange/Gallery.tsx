// The pieces to add, each as a small drawing over its name (REQ-WRK-69): a few first, and all of them
// in groups, with a search, behind "More pieces".

import { createMemo, createSignal, For, Show, type Component, type JSX } from "solid-js";
import { Dynamic } from "solid-js/web";
import type { SavedViewSpec } from "../../host";
import {
  AlertIcon, BackIcon, ButtonsIcon, CheckIcon, ChevronDownIcon, FilesIcon, FolderIcon, ForwardIcon, MinusIcon, PlusIcon, GraphicIcon, HeadingIcon, ImageIcon, LinkIcon, ListViewIcon, NoteIcon, OutlineIcon, PropertiesIcon,
  RelationsIcon, RuleIcon, SaveViewIcon, SearchIcon, TableViewIcon, TagIcon, TrashIcon, TypefaceIcon,
} from "../icons";
import { OrnamentPiece } from "../workspace/Pieces";
import { PIECES, tabWord, viewChoices, type Piece, type PieceGroup } from "./contents";

const ICONS: Readonly<Record<string, Component>> = {
  editor: NoteIcon,
  file_tree: FilesIcon,
  record: PropertiesIcon,
  search: SearchIcon,
  tags: TagIcon,
  outline: OutlineIcon,
  links: LinkIcon,
  relations: RelationsIcon,
  trash: TrashIcon,
  diagnostics: AlertIcon,
  buttons: ButtonsIcon,
  heading: HeadingIcon,
  text: TypefaceIcon,
  picture: ImageIcon,
  line: RuleIcon,
  ornament: GraphicIcon,
  list: ListViewIcon,
  table: TableViewIcon,
  canvas: RelationsIcon,
  label: TypefaceIcon,
  property: PropertiesIcon,
  path: FolderIcon,
  surface: NoteIcon,
};
export const pieceIcon = (kind: unknown): Component => ICONS[String(kind)] ?? SaveViewIcon;

/** Bars of these lengths, in hundredths, for a piece that is lines of words. `in` sets one further in. */
function Bars(props: { of: readonly (number | { in: number })[]; icon?: Component }) {
  return (
    <span class="piece-bars">
      <For each={props.of}>
        {(bar) => (
          <span style={{ "margin-inline-start": typeof bar === "number" ? undefined : "14%" }}>
            <Show when={props.icon}>{(icon) => <Dynamic component={icon()} aria-hidden="true" />}</Show>
            <i style={{ width: `${typeof bar === "number" ? bar : bar.in}%` }} />
          </span>
        )}
      </For>
    </span>
  );
}

const Labelled = (props: { of: string; children: JSX.Element }) => <span class="piece-labelled">{props.of}<span class="piece-field">{props.children}</span></span>;

function Preview(props: { kind: string }) {
  const draw: Readonly<Record<string, () => JSX.Element>> = {
    heading: () => <b class="piece-heading">Alpha</b>,
    label: () => <span class="piece-text">38 notes</span>,
    "label:badge": () => <span class="piece-tags"><span>2 problems</span></span>,
    "buttons:filled": () => <span class="piece-buttons" data-form="filled"><span>New note</span></span>,
    "buttons:toggle": () => <span class="piece-buttons" data-form="toggle"><span>Left side</span></span>,
    "buttons:switch": () => <span class="piece-field" data-plain=""><i class="piece-switch" />Compact</span>,
    "buttons:link": () => <span class="piece-link">Alpha</span>,
    "buttons:bar": () => <span class="piece-buttons" data-form="bar"><BackIcon aria-hidden="true" /><ForwardIcon aria-hidden="true" /><SearchIcon aria-hidden="true" /><PlusIcon aria-hidden="true" /></span>,
    "search:field": () => <span class="piece-field"><SearchIcon aria-hidden="true" />alp</span>,
    "property:text": () => <Labelled of="owner">Alpha</Labelled>,
    "property:number": () => <Labelled of="count"><b>12</b><MinusIcon aria-hidden="true" /><PlusIcon aria-hidden="true" /></Labelled>,
    "property:date": () => <Labelled of="due">2027-01-08</Labelled>,
    "property:select": () => <Labelled of="state"><b>open</b><ChevronDownIcon aria-hidden="true" /></Labelled>,
    "property:checkbox": () => <span class="piece-field" data-plain=""><i class="piece-check"><CheckIcon aria-hidden="true" /></i>done</span>,
    path: () => <span class="piece-text">items / <b>Alpha</b></span>,
    surface: () => <span class="piece-surface" />,
    text: () => <span class="piece-text">Alpha goes here,<br />and Bravo after it.</span>,
    buttons: () => <span class="piece-buttons"><span>Alpha</span><span>Bravo</span></span>,
    search: () => <><span class="piece-field"><SearchIcon aria-hidden="true" />alp</span><Bars of={[70, 52]} /></>,
    record: () => <span class="piece-form"><span>alpha</span><i /><span>bravo</span><i /><span>delta</span><i /></span>,
    file_tree: () => <Bars of={[48, { in: 60 }, { in: 42 }, 54]} icon={FolderIcon} />,
    outline: () => <Bars of={[62, { in: 46 }, { in: 54 }, 40]} />,
    tags: () => <span class="piece-tags"><span>alpha</span><span>bravo</span><span>item</span></span>,
    links: () => <Bars of={[64, 46, 56]} icon={LinkIcon} />,
    relations: () => <Bars of={[58, 66, 44]} icon={RelationsIcon} />,
    diagnostics: () => <Bars of={[62, 48]} icon={AlertIcon} />,
    trash: () => <Bars of={[56, 66]} icon={TrashIcon} />,
    editor: () => <><b class="piece-title">Alpha</b><Bars of={[88, 78, 84, 48]} /></>,
    picture: () => <span class="piece-image"><ImageIcon aria-hidden="true" /></span>,
    line: () => <span class="piece-rule" />,
    ornament: () => <span class="piece-shape"><OrnamentPiece ornament="sparkle" /></span>,
    table: () => <span class="piece-table"><For each={Array.from({ length: 9 })}>{() => <i />}</For></span>,
    board: () => <span class="piece-board"><i /><i /><i /></span>,
    tree: () => <Bars of={[54, { in: 46 }, { in: 56 }]} />,
    canvas: () => <svg class="piece-graph" viewBox="0 0 80 50" aria-hidden="true"><path d="M12 36 38 10 68 20 50 42Z" /><circle cx="12" cy="36" r="5" /><circle cx="38" cy="10" r="6" /><circle cx="68" cy="20" r="5" /><circle cx="50" cy="42" r="4" /></svg>,
  };
  return <span class="piece-preview" aria-hidden="true">{(draw[props.kind] ?? (() => <Bars of={[78, 62, 70]} />))()}</span>;
}

const GROUPS: readonly PieceGroup[] = ["Typography", "Buttons", "Fields", "Navigation", "Collections", "Data display", "Layout", "Media", "Your views"];

export function AddTray(props: {
  title: string;
  views: readonly SavedViewSpec[];
  all: boolean;
  showAll: (all: boolean) => void;
  add: (piece: Piece) => void;
  /** A card is taken hold of, to be dropped somewhere. */
  hold: (event: PointerEvent, piece: Piece) => void;
  /** What was drawn for it: the pieces closest to that in shape, and whether it lies over the window. */
  sketch?: { closest: readonly Piece[]; over: boolean; lay: (over: boolean) => void };
  /** Stands at the top, where it does not cover what was drawn lower down. */
  above?: boolean;
  /** Takes out the empty space this fills. */
  remove?: () => void;
}) {
  const [sought, setSought] = createSignal("");
  const pieces = createMemo(() => [...PIECES, ...viewChoices(props.views)]);
  const found = createMemo(() => {
    const words = sought().trim().toLowerCase();
    return pieces().filter((piece) => `${piece.label} ${piece.group} ${tabWord(piece.panel.kind)}`.toLowerCase().includes(words));
  });
  const card = (piece: Piece) => (
    <button
      type="button"
      class="piece-card"
      onPointerDown={(event) => props.hold(event, piece)}
      // A press of the pointer ends in `hold`, so that a drag does not also add the piece.
      onClick={(event) => { if (event.detail === 0) props.add(piece); }}
    >
      <Preview kind={piece.group === "Your views" ? String(piece.panel.kind) : piece.key} />
      <span>{piece.label}</span>
    </button>
  );
  return (
    <div class="arrange-tray" role="dialog" aria-label={props.title} tabIndex={-1} data-all={props.all ? "" : undefined} data-above={props.above && !props.all ? "" : undefined} onPointerDown={(event) => event.stopPropagation()}>
      <header>
        <h2>{props.title}</h2>
        <Show when={props.all}>
          <input type="search" aria-label="Search pieces" placeholder="Search pieces" onInput={(event) => setSought(event.currentTarget.value)} />
        </Show>
        <Show when={props.sketch}>
          {(sketch) => (
            <div class="arrange-lay" role="group" aria-label="Where it goes">
              <button type="button" aria-pressed={!sketch().over} onClick={() => { if (sketch().over) sketch().lay(false); }}>In the window</button>
              <button type="button" aria-pressed={sketch().over} onClick={() => { if (!sketch().over) sketch().lay(true); }}>Over the window</button>
            </div>
          )}
        </Show>
        <Show when={props.remove}>{(remove) => <button type="button" class="link-button" onClick={() => remove()()}>Remove this space</button>}</Show>
        <button type="button" class="link-button" onClick={() => { setSought(""); props.showAll(!props.all); }}>{props.all ? "Fewer pieces" : "More pieces"}</button>
      </header>
      <Show when={props.all} fallback={<div class="piece-row">{<For each={props.sketch?.closest ?? PIECES.filter((piece) => piece.common)}>{card}</For>}</div>}>
        <div class="piece-groups">
          <For each={GROUPS}>
            {(group) => (
              <Show when={found().some((piece) => piece.group === group) || (group === "Your views" && !props.views.length && !sought().trim())}>
                <section>
                  <h3>{group}</h3>
                  <div class="piece-row"><For each={found().filter((piece) => piece.group === group)} fallback={<p>Views you save are listed here.</p>}>{card}</For></div>
                </section>
              </Show>
            )}
          </For>
          <Show when={!found().length}><p>No piece has that name.</p></Show>
        </div>
      </Show>
    </div>
  );
}
