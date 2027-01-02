// What is behind "More" in the Layout editor: what a space holds, how a line is drawn, and what can be
// done with the whole layout. Each starts as a few rows that open one at a time.

import { createSignal, For, Index, onMount, Show, type JSX } from "solid-js";
import type { LayoutLine } from "../../host";
import { composing } from "../../ime";
import {
  FloatIcon, GridIcon, FrameIcon, HiddenIcon, KeepHeightIcon, KeepWidthIcon, LockIcon, PlusIcon, PutBackIcon, ShownIcon, SideBySideIcon, StackedIcon, TrashIcon,
  UnlockIcon,
} from "../icons";
import { IconButton } from "../icons/IconButton";
import { ColorField } from "../looks/ColorField";
import { NumberField } from "../looks/NumberField";
import { looks } from "../looks/looks";
import "../looks/looks.css";
import type { Direction, Item, Rect, Space } from "./arrangeTree";
import { PieceEditor } from "./PieceEditor";
import { labelOf, tabWord, titleOf } from "./contents";
import { Fold } from "./Fold";
import { pieceIcon } from "./Gallery";

const RECT_FIELDS = [["left", "Left"], ["top", "Top"], ["width", "Width"], ["height", "Height"]] as const;

function Panel(props: { label: string; byKey: boolean; style: JSX.CSSProperties; class?: string; children: JSX.Element }) {
  let panel!: HTMLDivElement;
  onMount(() => {
    const inside = [...panel.querySelectorAll<HTMLElement>("input, textarea, select, button")];
    (props.byKey && inside[0] || panel).focus({ preventScroll: true });
  });
  return (
    <div
      ref={panel}
      class="arrange-panel"
      role="dialog"
      aria-label={props.label}
      tabIndex={-1}
      style={props.style}
      onPointerDown={(event) => event.stopPropagation()}
    >
      {props.children}
    </div>
  );
}

interface Holding {
  items: readonly Item[];
  /** Writes what a piece holds: the text of a heading, its buttons, or where notes keep their properties. */
  rewrite: (uid: number, panel: Record<string, unknown>) => void;
  takeOut: (uid: number) => void;
  /** Opens the gallery, to add another piece here. */
  add: () => void;
}

/** Pieces that are drawn: they have no tab, and nothing to follow. */
const DRAWN = ["heading", "text", "picture", "line", "ornament", "buttons", "label", "property", "path", "surface"];
const CAN_FOLLOW = ["editor", "record", "list", "table", "board", "tree"];

/** What a panel's tab says, and whether it shows the note in focus. A panel pinned to one note
 * cannot follow another. */
function PanelSettings(props: { item: Item; change: (panel: Record<string, unknown>) => void }) {
  const panel = () => props.item.panel;
  const kind = () => String(panel().kind ?? "");
  // What the layout reader takes a panel to do when the file does not say.
  const follows = () => typeof panel().follow_focus === "boolean"
    ? panel().follow_focus === true
    : kind() === "record" || kind() === "tree" || (panel().source as { focus?: unknown } | undefined)?.focus === true;
  const rename = (name: string) => {
    const { name: _old, ...rest } = panel();
    props.change(name.trim() ? { ...rest, name: name.trim() } : rest);
  };
  return (
    <Fold label="Tab">
      <label class="arrange-field">
        <span>Tab name</span>
        <input
          type="text"
          placeholder={tabWord(kind())}
          value={typeof panel().name === "string" ? String(panel().name) : ""}
          onChange={(event) => rename(event.currentTarget.value)}
        />
      </label>
      <Show when={CAN_FOLLOW.includes(kind()) && panel().target === undefined}>
        <label class="arrange-check">
          <input type="checkbox" checked={follows()} onChange={(event) => props.change({ ...panel(), follow_focus: event.currentTarget.checked })} />
          <span>Follow the open note</span>
        </label>
      </Show>
    </Fold>
  );
}

/** What a space or a floating piece holds, one row each. More than one of them makes tabs. */
function Contents(props: Holding) {
  const [opened, setOpened] = createSignal(props.items.length === 1 ? props.items[0]!.uid : null);
  return (
    <>
      <Index each={props.items}>
        {(item) => {
          const open = () => opened() === item().uid;
          return (
            <Fold label={labelOf(item())} icon={pieceIcon(item().panel.kind)} open={open()} toggle={() => setOpened(open() ? null : item().uid)}>
              <PieceEditor item={item()} change={(panel) => props.rewrite(item().uid, panel)} />
              <Show when={!DRAWN.includes(String(item().panel.kind))}>
                <PanelSettings item={item()} change={(panel) => props.rewrite(item().uid, panel)} />
              </Show>
              <Show when={props.items.length > 1}>
                <button type="button" class="arrange-row arrange-danger" onClick={() => props.takeOut(item().uid)}><TrashIcon class="icon" aria-hidden="true" />Take out {labelOf(item())}</button>
              </Show>
            </Fold>
          );
        }}
      </Index>
      <button type="button" class="arrange-row" onClick={() => props.add()}><PlusIcon class="icon" aria-hidden="true" />Add a piece here</button>
    </>
  );
}

/** A name is what `data-hook` can carry (REQ-WRK-64). */
const NAME = /^[a-z][a-z0-9-]{0,31}$/;

export interface Naming {
  held: readonly string[];
  set: (names: string[]) => void;
  refuse: (why: string) => void;
}

function Names(props: Naming) {
  return (
    <label class="arrange-field">
      <span>Names for your CSS</span>
      <input
        type="text"
        aria-label="Names for your CSS"
        data-tip="Your CSS selects each as [data-hook~=&quot;name&quot;]"
        placeholder="alpha bravo"
        spellcheck={false}
        autocapitalize="off"
        value={props.held.join(" ")}
        onChange={(event) => {
          const names = [...new Set(event.currentTarget.value.split(/[\s,]+/).filter(Boolean))];
          // The box goes back to what the file has, until the file has something else.
          event.currentTarget.value = props.held.join(" ");
          if (names.length > 8 || !names.every((name) => NAME.test(name))) {
            props.refuse("Up to 8 names, each a lowercase letter, then lowercase letters, digits and hyphens.");
          } else props.set(names);
        }}
      />
    </label>
  );
}

export function SpacePanel(props: Holding & {
  space: Space;
  byKey: boolean;
  style: JSX.CSSProperties;
  divide: (dir: Direction, count: number) => void;
  grid: () => void;
  /** The directions in which another space could stretch instead. */
  keepable: readonly ("width" | "height")[];
  keep: (axis: "width" | "height") => void;
  /** The names it has for the person's own CSS. Absent where there is no file to keep them in. */
  names?: Naming;
  /** Lifts what the space holds over the window. Absent while it holds nothing. */
  float?: () => void;
}) {
  return (
    <Panel label={titleOf(props.space)} byKey={props.byKey} style={props.style}>
      <Show when={!props.space.unknown} fallback={<><h2>{titleOf(props.space)}</h2><p>This version of the app can't show or change this part. You can move it or take it out.</p></>}>
        <Contents items={props.space.items} rewrite={props.rewrite} takeOut={props.takeOut} add={props.add} />
        <Show when={props.float}>
          {(float) => <button type="button" class="arrange-row" onClick={() => float()()}><FloatIcon class="icon" aria-hidden="true" />Float over the window</button>}
        </Show>
        <Fold label="Size and split">
          <For each={props.keepable}>
            {(axis) => (
              <label class="arrange-check">
                <input type="checkbox" checked={props.space.keep?.[axis] !== undefined} onChange={() => props.keep(axis)} />
                <span>{axis === "width" ? <KeepWidthIcon class="icon" aria-hidden="true" /> : <KeepHeightIcon class="icon" aria-hidden="true" />} Keep this {axis} when the window changes size</span>
              </label>
            )}
          </For>
          <For each={[["row", "side by side", SideBySideIcon], ["column", "stacked", StackedIcon]] as const}>
            {([dir, label, Icon]) => (
              <div class="arrange-parts" role="group" aria-label={`Divide, ${label}`}>
                <span data-tip={`Divide, ${label}`}><Icon class="icon" aria-hidden="true" /></span>
                <For each={[2, 3, 4]}>
                  {(count) => (
                    <button type="button" aria-label={`Divide into ${count}, ${label}`} onClick={() => props.divide(dir, count)}>{count}</button>
                  )}
                </For>
              </div>
            )}
          </For>
          <button type="button" class="arrange-row" onClick={() => props.grid()}><GridIcon class="icon" aria-hidden="true" />Divide into a grid</button>
        </Fold>
        <Show when={props.names}>{(names) => <Fold label="CSS names"><Names {...names()} /></Fold>}</Show>
      </Show>
    </Panel>
  );
}

export function FloatPanel(props: Holding & {
  title: string;
  bare: boolean;
  /** Where it lies and how big it is, in pixels of the window. */
  rect: Rect;
  locked: boolean;
  setRect: (of: keyof Rect, value: number) => void;
  byKey: boolean;
  style: JSX.CSSProperties;
  frame: (bare: boolean) => void;
  names?: Naming;
  /** Puts what it holds into the space under it. Absent where there is none that can take it. */
  putBack?: () => void;
  /** Lining up, order, lock and hide. */
  children: JSX.Element;
}) {
  return (
    <Panel label={props.title} byKey={props.byKey} style={props.style}>
      <Contents items={props.items} rewrite={props.rewrite} takeOut={props.takeOut} add={props.add} />
      <Show when={props.putBack}>
        {(putBack) => <button type="button" class="arrange-row" onClick={() => putBack()()}><PutBackIcon class="icon" aria-hidden="true" />Put into the space under it</button>}
      </Show>
      <Fold label="Place and size">
        <div class="arrange-rect" role="group" aria-label="Position and size, in pixels">
          <For each={RECT_FIELDS}>{([of, label]) => (
            <label>
              <span>{label}</span>
              <input
                type="number"
                inputMode="numeric"
                value={Math.round(props.rect[of])}
                disabled={props.locked}
                onChange={(event) => {
                  const value = event.currentTarget.valueAsNumber;
                  if (Number.isFinite(value)) props.setRect(of, Math.round(value));
                  // What was typed may be more than fits: the box says where it ended up.
                  event.currentTarget.value = String(Math.round(props.rect[of]));
                }}
              />
            </label>
          )}</For>
        </div>
        <label class="arrange-check">
          <input type="checkbox" checked={!props.bare} onChange={() => props.frame(!props.bare)} />
          <span><FrameIcon class="icon" aria-hidden="true" /> Frame and background</span>
        </label>
        {props.children}
      </Fold>
      <Show when={props.names}>{(names) => <Fold label="CSS names"><Names {...names()} /></Fold>}</Show>
    </Panel>
  );
}

/** The floating pieces from the top one down, with what can be done to each while it lies out of reach. */
export function PieceList(props: {
  pieces: readonly number[];
  name: (id: number) => string;
  picked: (id: number) => boolean;
  locked: (id: number) => boolean;
  hidden: (id: number) => boolean;
  pick: (id: number, adding: boolean) => void;
  lock: (id: number) => void;
  hide: (id: number) => void;
  canEdit: boolean;
  byKey: boolean;
  style: JSX.CSSProperties;
}) {
  return (
    <Panel label="List of pieces" byKey={props.byKey} style={props.style}>
      <h2>Pieces</h2>
      <ul class="arrange-list">
        <For each={props.pieces}>{(id) => (
          <li data-hidden={props.hidden(id) ? "" : undefined}>
            <button type="button" aria-pressed={props.picked(id)} onClick={(event) => props.pick(id, event.shiftKey || event.metaKey || event.ctrlKey)}>{props.name(id)}</button>
            <IconButton label={`${props.hidden(id) ? "Show" : "Hide"} ${props.name(id)}`} icon={props.hidden(id) ? HiddenIcon : ShownIcon} disabled={!props.canEdit} press={() => props.hide(id)} />
            <IconButton label={`${props.locked(id) ? "Unlock" : "Lock"} ${props.name(id)}`} icon={props.locked(id) ? LockIcon : UnlockIcon} pressed={props.locked(id)} disabled={!props.canEdit} press={() => props.lock(id)} />
          </li>
        )}</For>
      </ul>
    </Panel>
  );
}

/** What else can be done with several pieces at once. */
export function ToolsPanel(props: { byKey: boolean; style: JSX.CSSProperties; children: JSX.Element }) {
  return <Panel label="Picked pieces" byKey={props.byKey} style={props.style}>{props.children}</Panel>;
}

export function LinePanel(props: { byKey: boolean; style: JSX.CSSProperties;
  line: LayoutLine;
  /** Shows a change while it is dragged. */
  preview: (change: Partial<LayoutLine>) => void;
  change: (change: Partial<LayoutLine>) => void;
}) {
  const used = () => [...new Set(looks().flatMap((look) => look.values).filter(({ property }) => property.endsWith("color")).map(({ value }) => value))].slice(0, 16);
  return (
    <Panel label="This line" byKey={props.byKey} style={props.style}>
      <h2>This line</h2>
      <NumberField
        label="Thickness" unit="px" min={0} max={20} step={1} value={props.line.width ?? 1} own={props.line.width !== undefined} disabled={false}
        preview={(width) => props.preview({ width })}
        commit={(width) => props.change({ width: Math.min(40, width) })}
        clear={() => props.change({ width: undefined })}
      />
      <div class="look-row">
        <label for="arrange-line-style">Style</label>
        <select
          id="arrange-line-style"
          onChange={(event) => props.change({ style: event.currentTarget.value === "solid" ? undefined : event.currentTarget.value as LayoutLine["style"] })}
        >
          <For each={["solid", "dashed", "dotted", "double"] as const}>
            {(style) => <option value={style} selected={(props.line.style ?? "solid") === style}>{style[0].toUpperCase() + style.slice(1)}</option>}
          </For>
        </select>
      </div>
      <ColorField
        label="Color" value={props.line.color ?? getComputedStyle(document.documentElement).getPropertyValue("--border-subtle").trim()}
        own={props.line.color !== undefined} used={used()} disabled={false}
        preview={(color) => props.preview({ color })}
        commit={(color) => props.change({ color })}
        clear={() => props.change({ color: undefined })}
      />
    </Panel>
  );
}

/** What can be done with the layout in use, under the list of layouts. */
export function LayoutOptions(props: {
  /** Its name, or null for the built-in one, which has no file. */
  name: string | null;
  readOnly: boolean;
  rename: (name: string) => void;
  duplicate: () => void;
  /** Takes every space, side and floating piece off the window. Undo brings them back. */
  startEmpty: () => void;
  /** Opens the layout's file in the JSON editor. */
  editJson: () => void;
  /** Opens the theme editor: what the layout's parts look like. */
  editTheme: () => void;
  remove: () => void;
}) {
  return (
    <Fold label={props.name === null ? "Change the built-in layout" : `Change ${props.name}`}>
      <Show when={props.name !== null}>
        <label class="arrange-field">
          <span>Name</span>
          <input
            type="text"
            value={props.name ?? ""}
            disabled={props.readOnly}
            onChange={(event) => props.rename(event.currentTarget.value)}
            onKeyDown={(event) => {
              if (event.key !== "Enter" || composing(event)) return;
              event.preventDefault();
              event.currentTarget.blur();
            }}
          />
        </label>
      </Show>
      <div class="arrange-layout-actions">
        <Show when={props.name !== null}><button type="button" disabled={props.readOnly} onClick={() => props.duplicate()}>Duplicate this layout</button></Show>
        <button type="button" disabled={props.readOnly} onClick={() => props.startEmpty()}>Start from an empty window</button>
        <button type="button" onClick={() => props.editTheme()}>Edit theme</button>
        <Show when={props.name !== null}>
          <button type="button" onClick={() => props.editJson()}>Edit as JSON</button>
          <button type="button" disabled={props.readOnly} class="arrange-danger" onClick={() => props.remove()}>Delete this layout</button>
        </Show>
      </div>
    </Fold>
  );
}
