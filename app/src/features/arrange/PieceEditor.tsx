// What a heading says, what the buttons in a space do (REQ-WRK-32), what a drawn piece shows
// (REQ-WRK-44), and where notes keep their properties (REQ-WRK-41).

import { For, Match, Switch } from "solid-js";
import type { LayoutLine, NotePropertiesPlace } from "../../host";
import { SIDEBAR_BUTTONS } from "../sidebar/sidebarState";
import type { Item } from "./arrangeTree";
import { ORNAMENTS } from "./contents";
import { ButtonList } from "./Entries";
import { ColorField } from "../looks/ColorField";
import { NumberField } from "../looks/NumberField";
import { FOLDER_MENU, NOTE_MENU } from "../workspace/fallbackLayout";
import { OrnamentPiece } from "../workspace/Pieces";

type Panel = Record<string, unknown>;

export function PieceEditor(props: { item: Item; change: (panel: Panel) => void }) {
  return (
    <Switch>
      <Match when={props.item.panel.kind === "heading"}>
        <label class="arrange-field">
          <span>Heading text</span>
          <input
            type="text"
            value={typeof props.item.panel.text === "string" ? props.item.panel.text : ""}
            onChange={(event) => props.change({ ...props.item.panel, text: event.currentTarget.value })}
          />
        </label>
      </Match>
      <Match when={props.item.panel.kind === "text"}>
        <label class="arrange-field">
          <span>Text</span>
          <textarea
            rows={3}
            value={typeof props.item.panel.text === "string" ? props.item.panel.text : ""}
            onChange={(event) => props.change({ ...props.item.panel, text: event.currentTarget.value })}
          />
        </label>
      </Match>
      <Match when={props.item.panel.kind === "picture"}>
        <label class="arrange-field">
          <span>Name of an image in this folder</span>
          <input
            type="text"
            value={typeof props.item.panel.image === "string" ? props.item.panel.image : ""}
            onChange={(event) => props.change({ ...props.item.panel, image: event.currentTarget.value.trim() })}
          />
        </label>
        <label class="arrange-check">
          <input
            type="checkbox"
            checked={props.item.panel.fit === "cover"}
            onChange={(event) => props.change(without(props.item.panel, "fit", event.currentTarget.checked ? "cover" : undefined))}
          />
          <span>Fill the space, cutting off what does not fit</span>
        </label>
      </Match>
      <Match when={props.item.panel.kind === "line"}>
        <LineOptions panel={props.item.panel} change={props.change} />
      </Match>
      <Match when={props.item.panel.kind === "ornament"}>
        <OrnamentOptions panel={props.item.panel} change={props.change} />
      </Match>
      <Match when={props.item.panel.kind === "file_tree"}>
        <ButtonList item={props.item} change={props.change} legend="Buttons beside the folder's name" unset={SIDEBAR_BUTTONS} />
        <ButtonList item={props.item} change={props.change} member="menu" legend="Menu on the folder's name" unset={FOLDER_MENU} />
      </Match>
      <Match when={props.item.panel.kind === "buttons"}>
        <ButtonList item={props.item} change={props.change} />
      </Match>
      <Match when={props.item.panel.kind === "editor"}>
        <PropertiesPlace item={props.item} change={props.change} />
        <ButtonList item={props.item} change={props.change} member="menu" legend="Menu over the note" unset={NOTE_MENU} />
      </Match>
    </Switch>
  );
}

/** The panel with one member set, or taken out. */
const without = (panel: Panel, member: string, value: unknown): Panel => {
  const { [member]: _before, ...rest } = panel;
  return value === undefined ? rest : { ...rest, [member]: value };
};

const ownColor = () => getComputedStyle(document.documentElement).getPropertyValue("--border-subtle").trim();

function LineOptions(props: { panel: Panel; change: (panel: Panel) => void }) {
  const line = () => (props.panel.line ?? {}) as LayoutLine;
  const set = (change: Partial<LayoutLine>) => {
    const next = Object.fromEntries(Object.entries({ ...line(), ...change }).filter(([, value]) => value !== undefined));
    props.change(without(props.panel, "line", Object.keys(next).length ? next : undefined));
  };
  return (
    <>
      <NumberField
        label="Thickness" unit="px" min={1} max={20} step={1} value={line().width ?? 1} own={line().width !== undefined} disabled={false}
        preview={() => undefined}
        commit={(width) => set({ width: Math.min(40, width) })}
        clear={() => set({ width: undefined })}
      />
      <label class="arrange-field">
        <span>Style</span>
        <select onChange={(event) => set({ style: event.currentTarget.value === "solid" ? undefined : event.currentTarget.value as LayoutLine["style"] })}>
          <For each={["solid", "dashed", "dotted", "double"] as const}>
            {(style) => <option value={style} selected={(line().style ?? "solid") === style}>{style[0].toUpperCase() + style.slice(1)}</option>}
          </For>
        </select>
      </label>
      <ColorField
        label="Color" value={line().color ?? ownColor()} own={line().color !== undefined} used={[]} disabled={false}
        preview={() => undefined}
        commit={(color) => set({ color })}
        clear={() => set({ color: undefined })}
      />
    </>
  );
}

/** Each shape as it is drawn, so the choice is made by looking. */
function OrnamentOptions(props: { panel: Panel; change: (panel: Panel) => void }) {
  return (
    <>
      <fieldset class="arrange-ornaments">
        <legend>Shape</legend>
        <For each={ORNAMENTS}>
          {({ ornament, label }) => (
            <button type="button" aria-label={label} title={label} aria-pressed={props.panel.ornament === ornament} onClick={() => props.change({ ...props.panel, ornament })}>
              <OrnamentPiece ornament={ornament} />
            </button>
          )}
        </For>
      </fieldset>
      <ColorField
        label="Color"
        value={typeof props.panel.color === "string" ? props.panel.color : getComputedStyle(document.documentElement).getPropertyValue("--ornament").trim()}
        own={typeof props.panel.color === "string"} used={[]} disabled={false}
        preview={() => undefined}
        commit={(color) => props.change({ ...props.panel, color })}
        clear={() => props.change(without(props.panel, "color", undefined))}
      />
    </>
  );
}

/** Each choice as a small page: its lines of text, and where the properties are on it. */
const PLACES: ReadonlyArray<{ place: NotePropertiesPlace; label: string; text: string; boxes?: string }> = [
  { place: "card", label: "Behind an icon", text: "M7 8h3M7 12h3M7 16h10", boxes: "M13 6h5v7h-5z" },
  { place: "above", label: "Above the text", text: "M7 13h10M7 17h7", boxes: "M7 6h10v3H7z" },
  { place: "below", label: "Under the text", text: "M7 7h10M7 11h7", boxes: "M7 15h10v3H7z" },
  { place: "strip", label: "Along the bottom", text: "M7 7h10M7 11h7", boxes: "M3 16h18v5H3z" },
  { place: "hidden", label: "Not shown", text: "M7 8h10M7 12h10M7 16h7" },
];

function PropertiesPlace(props: { item: Item; change: (panel: Panel) => void }) {
  // A place this version does not know shows as the usual one, as it does in the note.
  const current = () => PLACES.find(({ place }) => place === props.item.panel.properties) ?? PLACES[0];
  const choose = (place: NotePropertiesPlace) => {
    const { properties: _properties, ...panel } = props.item.panel;
    props.change(place === "card" ? panel : { ...panel, properties: place });
  };
  return (
    <fieldset class="arrange-places">
      <legend>Properties of a note: {current().label.toLowerCase()}</legend>
      <For each={PLACES}>
        {({ place, label, text, boxes }) => (
          <button type="button" aria-label={label} title={label} aria-pressed={current().place === place} onClick={() => choose(place)}>
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M3 3h18v18H3z" />
              <path d={text} />
              {boxes && <path d={boxes} class="arrange-place" />}
            </svg>
          </button>
        )}
      </For>
    </fieldset>
  );
}
