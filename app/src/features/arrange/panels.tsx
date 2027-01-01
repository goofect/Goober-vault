// The small panels of Arrange: what goes in a space, what to do with a line, and the layout's own menu.

import { For, Index, onMount, Show, type Component, type JSX } from "solid-js";
import { Dynamic } from "solid-js/web";
import type { LayoutLine, SavedViewSpec } from "../../host";
import { composing } from "../../ime";
import {
  AlertIcon, BringToFrontIcon, ButtonsIcon, FloatIcon, FrameIcon, GraphicIcon, HeadingIcon, HiddenIcon, ImageIcon, KeepHeightIcon,
  KeepWidthIcon, FilesIcon, LinkIcon, LockIcon, NoteIcon, OutlineIcon, PropertiesIcon, PutBackIcon, RelationsIcon, RuleIcon, SearchIcon, ShownIcon,
  SideBySideIcon, StackedIcon, StyleIcon, SwapIcon, TagIcon, TrashIcon, TypefaceIcon, UnlockIcon,
} from "../icons";
import { IconButton } from "../icons/IconButton";
import { ColorField } from "../looks/ColorField";
import { NumberField } from "../looks/NumberField";
import { looks } from "../looks/looks";
import "../looks/looks.css";
import type { Direction, Item, Rect, Space } from "./arrangeTree";
import { PieceEditor } from "./PieceEditor";
import { choiceOf, labelOf, PANEL_CHOICES, titleOf, viewChoices, type Choice } from "./contents";

const RECT_FIELDS = [["left", "Left"], ["top", "Top"], ["width", "Width"], ["height", "Height"]] as const;

function Panel(props: { label: string; byKey: boolean; style: JSX.CSSProperties; class?: string; children: JSX.Element }) {
  let panel!: HTMLDivElement;
  onMount(() => {
    // The keyboard starts on what the panel is about, not on the row of actions above it.
    const inside = [...panel.querySelectorAll<HTMLElement>("input, textarea, select, button")];
    const first = props.byKey ? inside.find((each) => !each.closest("[data-actions]")) ?? inside[0] : null;
    (first ?? panel).focus({ preventScroll: true });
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
  views: readonly SavedViewSpec[];
  /** Adds a choice, or takes out the panel that holds it. */
  toggle: (choice: Choice, held: number | null) => void;
  /** Writes what a panel holds: the text of a heading, its buttons, or where notes keep their properties. */
  rewrite: (uid: number, panel: Record<string, unknown>) => void;
}

const CHOICE_ICONS: Readonly<Record<string, Component>> = {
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
};

/** Pieces that are drawn: they have no tab, and nothing to follow. */
const DRAWN = ["heading", "text", "picture", "line", "ornament"];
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
    <div class="arrange-settings">
      <label class="arrange-field">
        <span>Tab name</span>
        <input
          type="text"
          placeholder={labelOf({ ...props.item, panel: { ...panel(), name: undefined } })}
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
    </div>
  );
}

/** What a space or a floating piece holds. More than one of them makes tabs. */
function Contents(props: Holding) {
  const heldBy = (key: string) => props.items.find((item) => choiceOf(item.panel) === key)?.uid ?? null;
  const viewKeys = () => new Set(viewChoices(props.views).map((choice) => choice.key));
  /** Panels set up by hand, or for a view that is gone. They can be taken out, not added. */
  const others = () => props.items.filter((item) => {
    const key = choiceOf(item.panel);
    return key === null || (key.startsWith("view:") && !viewKeys().has(key));
  });
  /** A choice that only the person's own name can tell from the others. */
  const named = (choice: Choice) => (
    <button type="button" aria-pressed={heldBy(choice.key) !== null} onClick={() => props.toggle(choice, heldBy(choice.key))}>{choice.label}</button>
  );
  return (
    <>
      <Index each={props.items.filter(({ panel }) => ["heading", "text", "picture", "line", "ornament", "buttons", "editor", "file_tree"].includes(String(panel.kind)))}>
        {(item) => <PieceEditor item={item()} change={(panel) => props.rewrite(item().uid, panel)} />}
      </Index>
      <div class="arrange-choices" role="group" aria-label="What goes here. More than one makes tabs">
        <For each={PANEL_CHOICES}>
          {(choice) => (
            <IconButton label={choice.label} icon={CHOICE_ICONS[choice.key]} pressed={heldBy(choice.key) !== null} press={() => props.toggle(choice, heldBy(choice.key))} />
          )}
        </For>
      </div>
      <Show when={others().length > 0}>
        <div class="arrange-named" role="group" aria-label="Set up by hand">
          <For each={others()}>
            {(item) => (
              <button type="button" aria-pressed="true" onClick={() => props.toggle({ key: "", label: "", panel: item.panel }, item.uid)}>{labelOf(item)}</button>
            )}
          </For>
        </div>
      </Show>
      <fieldset>
        <legend>Your saved views</legend>
        <div class="arrange-named">
          <For each={viewChoices(props.views)} fallback={<p>Views you save will be listed here.</p>}>{named}</For>
        </div>
      </fieldset>
      <Index each={props.items.filter(({ panel }) => !DRAWN.includes(String(panel.kind)))}>
        {(item) => <PanelSettings item={item()} change={(panel) => props.rewrite(item().uid, panel)} />}
      </Index>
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
    <label class="arrange-css-names">
      <span>CSS names</span>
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

export function SpacePanel(props: {
  space: Space;
  views: readonly SavedViewSpec[];
  alone: boolean;
  byKey: boolean;
  style: JSX.CSSProperties;
  toggle: Holding["toggle"];
  rewrite: Holding["rewrite"];
  divide: (dir: Direction, count: number) => void;
  /** The directions in which another space could stretch instead. */
  keepable: readonly ("width" | "height")[];
  keep: (axis: "width" | "height") => void;
  swap: () => void;
  /** Opens the look of this space in the window. Absent where a look has no file to be kept in. */
  look?: () => void;
  /** The names it has for the person's own CSS. Absent where there is no file to keep them in. */
  names?: Naming;
  /** Lifts what the space holds over the window. Absent while it holds nothing. */
  float?: () => void;
  remove: () => void;
}) {
  return (
    <Panel label={props.space.items.length ? titleOf(props.space) : "What goes here?"} byKey={props.byKey} style={props.style}>
      <h2>{props.space.items.length || props.space.unknown ? titleOf(props.space) : "What goes here?"}</h2>
      <div class="arrange-actions" data-actions="" role="group" aria-label="This space">
        <Show when={props.look}>{(look) => <IconButton label="Text, color and border" icon={StyleIcon} press={() => look()()} />}</Show>
        <Show when={props.float}>{(float) => <IconButton label="Float over the window" icon={FloatIcon} press={() => float()()} />}</Show>
        <Show when={!props.alone}>
          <IconButton label="Swap with another space" icon={SwapIcon} press={() => props.swap()} />
        </Show>
        <Show when={!props.space.unknown}>
          <For each={props.keepable}>
            {(axis) => (
              <IconButton
                label={`Keep this ${axis} when the window changes size`}
                icon={axis === "width" ? KeepWidthIcon : KeepHeightIcon}
                pressed={props.space.keep?.[axis] !== undefined}
                press={() => props.keep(axis)}
              />
            )}
          </For>
        </Show>
        <Show when={!props.alone}>
          <IconButton label="Remove this space" icon={TrashIcon} class="arrange-danger" press={() => props.remove()} />
        </Show>
      </div>
      <Show when={!props.space.unknown} fallback={<p>This version of the app can't show or change this part. You can move it or take it out.</p>}>
        <For each={[["row", "side by side", SideBySideIcon], ["column", "stacked", StackedIcon]] as const}>
          {([dir, label, icon]) => (
            <div class="arrange-parts" data-actions="" role="group" aria-label={`Divide, ${label}`}>
              <span data-tip={`Divide, ${label}`}><Dynamic component={icon} aria-hidden="true" /></span>
              <For each={[2, 3, 4]}>
                {(count) => (
                  <button type="button" aria-label={`Divide into ${count}, ${label}`} onClick={() => props.divide(dir, count)}>{count}</button>
                )}
              </For>
            </div>
          )}
        </For>
        <Contents items={props.space.items} views={props.views} toggle={props.toggle} rewrite={props.rewrite} />
        <Show when={props.names}>{(names) => <Names {...names()} />}</Show>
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
  look?: () => void;
  names?: Naming;
  /** Puts what it holds into the space under it. Absent where there is none that can take it. */
  putBack?: () => void;
  raise?: () => void;
  remove: () => void;
}) {
  return (
    <Panel label={props.title} byKey={props.byKey} style={props.style}>
      <h2>{props.title}</h2>
      <div class="arrange-actions" data-actions="" role="group" aria-label="This piece">
        <Show when={props.look}>{(look) => <IconButton label="Text, color and border" icon={StyleIcon} press={() => look()()} />}</Show>
        <Show when={props.putBack}>{(putBack) => <IconButton label="Put into the space under it" icon={PutBackIcon} press={() => putBack()()} />}</Show>
        <Show when={props.raise}>{(raise) => <IconButton label="Bring to the front" icon={BringToFrontIcon} press={() => raise()()} />}</Show>
        <IconButton label="Frame and background" icon={FrameIcon} pressed={!props.bare} press={() => props.frame(!props.bare)} />
        <IconButton label="Remove this piece" icon={TrashIcon} class="arrange-danger" press={() => props.remove()} />
      </div>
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
      <Contents items={props.items} views={props.views} toggle={props.toggle} rewrite={props.rewrite} />
      <Show when={props.names}>{(names) => <Names {...names()} />}</Show>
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

export function LinePanel(props: { byKey: boolean; style: JSX.CSSProperties; close: () => void; evenOut: () => void; rubOut: () => void;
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
      <div class="arrange-line-actions">
        <button type="button" onClick={() => props.evenOut()}>Even out both sides</button>
        <button type="button" class="arrange-danger" onClick={() => props.rubOut()}>Rub out</button>
      </div>
    </Panel>
  );
}

export function LayoutMenu(props: {
  name: string;
  byKey: boolean;
  style: JSX.CSSProperties;
  readOnly: boolean;
  close: () => void;
  rename: (name: string) => void;
  duplicate: () => void;
  /** Opens the layout's file in the JSON editor. */
  editJson: () => void;
  /** Opens the theme editor: what the layout's parts look like. */
  editTheme: () => void;
  remove: () => void;
}) {
  return (
    <Panel label="This layout" byKey={props.byKey} style={props.style}>
      <label class="arrange-field">
        <span>Name</span>
        <input
          type="text"
          value={props.name}
          disabled={props.readOnly}
          onChange={(event) => props.rename(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key !== "Enter" || composing(event)) return;
            event.preventDefault();
            event.currentTarget.blur();
            props.close();
          }}
        />
      </label>
      <div class="arrange-line-actions">
        <button type="button" disabled={props.readOnly} onClick={() => props.duplicate()}>Duplicate this layout</button>
        <button type="button" onClick={() => props.editTheme()}>Edit theme</button>
        <button type="button" onClick={() => props.editJson()}>Edit as JSON</button>
        <button type="button" disabled={props.readOnly} class="arrange-danger" onClick={() => props.remove()}>Delete this layout</button>
      </div>
    </Panel>
  );
}
