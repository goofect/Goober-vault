// What a heading says, what the buttons in a space do (REQ-WRK-32), and where notes keep their properties (REQ-WRK-36).

import { For, Match, Switch } from "solid-js";
import { commandsForCurrentWorkspace } from "../../commands";
import type { LayoutButton, NotePropertiesPlace } from "../../host";
import { state } from "../../state/vault";
import type { Item } from "./arrangeTree";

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
      <Match when={props.item.panel.kind === "buttons"}>
        <ButtonList item={props.item} change={props.change} />
      </Match>
      <Match when={props.item.panel.kind === "editor"}>
        <PropertiesPlace item={props.item} change={props.change} />
      </Match>
    </Switch>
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

function ButtonList(props: { item: Item; change: (panel: Panel) => void }) {
  const items = () => (Array.isArray(props.item.panel.items) ? props.item.panel.items : []) as Array<LayoutButton & Panel>;
  const write = (next: readonly Panel[]) => props.change({ ...props.item.panel, items: next });
  const put = (index: number, by: (button: Panel) => Panel) => write(items().map((each, at) => at === index ? by(each) : each));
  const commands = () => [...commandsForCurrentWorkspace()].sort((left, right) => left.title.localeCompare(right.title));
  const layouts = () => (state.layoutRegistry?.layouts ?? []).map(({ spec }) => ({ id: spec.id, title: spec.name ?? spec.id }));
  const actionOf = (button: Panel) => typeof button?.layout === "string" ? `layout:${button.layout}` : `command:${String(button?.command)}`;
  const choices = () => new Set([...commands().map(({ id }) => `command:${id}`), ...layouts().map(({ id }) => `layout:${id}`)]);
  const act = (index: number, action: string) => put(index, ({ command: _command, layout: _layout, ...rest }) => {
    const at = action.indexOf(":");
    return { ...rest, [action.slice(0, at)]: action.slice(at + 1) };
  });
  return (
    <fieldset class="arrange-buttons">
      <legend>Buttons</legend>
      {/* By place, so that typing in one row does not make the row anew. */}
      <For each={items().map((_, index) => index)}>
        {(index) => {
          const button = () => items()[index] ?? {};
          return (
            <div role="group" aria-label={`Button ${index + 1}`}>
              <select aria-label="What it does" value={actionOf(button())} onChange={(event) => act(index, event.currentTarget.value)}>
                {!choices().has(actionOf(button())) && <option value={actionOf(button())}>Not available here</option>}
                <optgroup label="Run a command">
                  <For each={commands()}>{({ id, title }) => <option value={`command:${id}`} selected={actionOf(button()) === `command:${id}`}>{title}</option>}</For>
                </optgroup>
                <optgroup label="Go to a layout">
                  <For each={layouts()}>{({ id, title }) => <option value={`layout:${id}`} selected={actionOf(button()) === `layout:${id}`}>{title}</option>}</For>
                </optgroup>
              </select>
              <input
                type="text"
                aria-label="Label"
                placeholder="Label, if not its own name"
                value={typeof button().label === "string" ? button().label : ""}
                onChange={(event) => {
                  const label = event.currentTarget.value.trim();
                  put(index, ({ label: _label, ...rest }) => label ? { label, ...rest } : rest);
                }}
              />
              <button type="button" aria-label={`Take out button ${index + 1}`} onClick={() => write(items().filter((_, at) => at !== index))}>Take out</button>
            </div>
          );
        }}
      </For>
      <button type="button" onClick={() => write([...items(), { command: "new-note" }])}>Add a button</button>
    </fieldset>
  );
}
