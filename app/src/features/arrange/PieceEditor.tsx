// What a heading says, and what the buttons in a space do (REQ-WRK-32).

import { For, Match, Switch } from "solid-js";
import { commandsForCurrentWorkspace } from "../../commands";
import type { LayoutButton } from "../../host";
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
    </Switch>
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
