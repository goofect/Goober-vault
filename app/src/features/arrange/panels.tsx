// The small panels of Arrange: what goes in a space, what to do with a line, and the layout's own menu.

import { For, Index, onMount, Show, type JSX } from "solid-js";
import type { LayoutLine, SavedViewSpec } from "../../host";
import { composing } from "../../ime";
import { HiddenIcon, LockIcon, ShownIcon, UnlockIcon } from "../icons";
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
    const first = props.byKey ? panel.querySelector<HTMLElement>("input, button") : null;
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
  close: () => void;
  /** Adds a choice, or takes out the panel that holds it. */
  toggle: (choice: Choice, held: number | null) => void;
  /** Writes what a panel holds: the text of a heading, its buttons, or where notes keep their properties. */
  rewrite: (uid: number, panel: Record<string, unknown>) => void;
}

/** What a space or a floating piece holds. */
function Contents(props: Holding) {
  const heldBy = (key: string) => props.items.find((item) => choiceOf(item.panel) === key)?.uid ?? null;
  const viewKeys = () => new Set(viewChoices(props.views).map((choice) => choice.key));
  /** Panels set up by hand, or for a view that is gone. They can be taken out, not added. */
  const others = () => props.items.filter((item) => {
    const key = choiceOf(item.panel);
    return key === null || (key.startsWith("view:") && !viewKeys().has(key));
  });
  const check = (choice: Choice) => (
    <label class="arrange-check">
      <input
        type="checkbox"
        checked={heldBy(choice.key) !== null}
        onChange={() => props.toggle(choice, heldBy(choice.key))}
        onKeyDown={(event) => {
          if (event.key !== "Enter" || composing(event)) return;
          event.preventDefault();
          props.close();
        }}
      />
      <span>{choice.label}</span>
    </label>
  );
  return (
    <>
      <Index each={props.items.filter(({ panel }) => ["heading", "text", "picture", "line", "ornament", "buttons", "editor"].includes(String(panel.kind)))}>
        {(item) => <PieceEditor item={item()} change={(panel) => props.rewrite(item().uid, panel)} />}
      </Index>
      <fieldset>
        <legend>Tick more than one to get tabs</legend>
        <For each={PANEL_CHOICES}>{check}</For>
        <For each={others()}>
          {(item) => (
            <label class="arrange-check">
              <input type="checkbox" checked onChange={() => props.toggle({ key: "", label: "", panel: item.panel }, item.uid)} />
              <span>{labelOf(item)}</span>
            </label>
          )}
        </For>
      </fieldset>
      <fieldset>
        <legend>Your saved views</legend>
        <For each={viewChoices(props.views)} fallback={<p>Views you save will be listed here.</p>}>{check}</For>
      </fieldset>
    </>
  );
}

export function SpacePanel(props: {
  space: Space;
  views: readonly SavedViewSpec[];
  alone: boolean;
  byKey: boolean;
  style: JSX.CSSProperties;
  close: () => void;
  toggle: Holding["toggle"];
  rewrite: Holding["rewrite"];
  divide: (dir: Direction, count: number) => void;
  /** The directions in which another space could stretch instead. */
  keepable: readonly ("width" | "height")[];
  keep: (axis: "width" | "height") => void;
  swap: () => void;
  /** Opens the look of this space in the window. Absent where a look has no file to be kept in. */
  look?: () => void;
  /** Lifts what the space holds over the window. Absent while it holds nothing. */
  float?: () => void;
  remove: () => void;
}) {
  return (
    <Panel label={props.space.items.length ? titleOf(props.space) : "What goes here?"} byKey={props.byKey} style={props.style}>
      <h2>{props.space.items.length || props.space.unknown ? titleOf(props.space) : "What goes here?"}</h2>
      <Show when={!props.space.unknown} fallback={<p>This version of the app can't show or change this part. You can move it or take it out.</p>}>
        <Contents items={props.space.items} views={props.views} close={props.close} toggle={props.toggle} rewrite={props.rewrite} />
        <For each={[["row", "Side by side"], ["column", "Stacked"]] as const}>
          {([dir, label]) => (
            <div class="arrange-parts" role="group" aria-label={`Divide, ${label.toLowerCase()}`}>
              <span>{label}</span>
              <For each={[2, 3, 4]}>
                {(count) => (
                  <button type="button" aria-label={`Divide into ${count}, ${label.toLowerCase()}`} onClick={() => props.divide(dir, count)}>{count}</button>
                )}
              </For>
            </div>
          )}
        </For>
      </Show>
      <Show when={!props.space.unknown && props.keepable.length > 0}>
        <fieldset>
          <legend>When the window changes size</legend>
          <For each={props.keepable}>
            {(axis) => (
              <label class="arrange-check">
                <input type="checkbox" checked={props.space.keep?.[axis] !== undefined} onChange={() => props.keep(axis)} />
                <span>Keep this {axis}</span>
              </label>
            )}
          </For>
        </fieldset>
      </Show>
      <div class="arrange-actions">
        <Show when={props.look}>{(look) => <button type="button" onClick={() => look()()}>Text, color and border</button>}</Show>
        <Show when={props.float}>{(float) => <button type="button" onClick={() => float()()}>Float over the window</button>}</Show>
        <Show when={!props.alone}>
          <button type="button" onClick={() => props.swap()}>Swap with another space</button>
          <button type="button" class="arrange-danger" onClick={() => props.remove()}>Remove this space</button>
        </Show>
      </div>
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
  /** Puts what it holds into the space under it. Absent where there is none that can take it. */
  putBack?: () => void;
  raise?: () => void;
  remove: () => void;
}) {
  return (
    <Panel label={props.title} byKey={props.byKey} style={props.style}>
      <h2>{props.title}</h2>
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
      <Contents items={props.items} views={props.views} close={props.close} toggle={props.toggle} rewrite={props.rewrite} />
      <label class="arrange-check">
        <input type="checkbox" checked={!props.bare} onChange={(event) => props.frame(!event.currentTarget.checked)} />
        <span>Frame and background</span>
      </label>
      <div class="arrange-actions">
        <Show when={props.look}>{(look) => <button type="button" onClick={() => look()()}>Text, color and border</button>}</Show>
        <Show when={props.putBack}>{(putBack) => <button type="button" onClick={() => putBack()()}>Put into the space under it</button>}</Show>
        <Show when={props.raise}>{(raise) => <button type="button" onClick={() => raise()()}>Bring to the front</button>}</Show>
        <button type="button" class="arrange-danger" onClick={() => props.remove()}>Remove this piece</button>
      </div>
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
      <div class="arrange-actions">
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
      <div class="arrange-actions">
        <button type="button" disabled={props.readOnly} onClick={() => props.duplicate()}>Duplicate this layout</button>
        <button type="button" disabled={props.readOnly} class="arrange-danger" onClick={() => props.remove()}>Delete this layout</button>
      </div>
    </Panel>
  );
}
