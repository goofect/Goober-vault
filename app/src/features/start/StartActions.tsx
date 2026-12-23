// What to do where there is nothing yet: a few commands with their keys (REQ-WRK-39). They come
// from the registry, so a changed keymap shows here and a read-only folder offers no writing.

import { For, Show } from "solid-js";
import { Dynamic } from "solid-js/web";
import { commandsForCurrentWorkspace, keyLabelsForCommand } from "../../commands";
import { commandIcons } from "../commands/commandIcons";
import { keyLabel } from "../file-tree/ContextMenu";
import "./start.css";

export function StartActions(props: { commands: readonly string[] }) {
  const offered = () => {
    const registry = commandsForCurrentWorkspace();
    return props.commands.flatMap((id) => registry.filter((command) => command.id === id));
  };
  return (
    <ul class="start-actions" data-part="start">
      <For each={offered()}>
        {(command) => (
          <li>
            <button type="button" class="start-action" onClick={() => command.run()}>
              <span class="start-action-icon" aria-hidden="true">
                <Show when={commandIcons[command.id]}>{(icon) => <Dynamic component={icon()} />}</Show>
              </span>
              <span class="start-action-title">{command.title}</span>
              <Show when={keyLabelsForCommand(command.id)[0]}>{(keys) => <kbd>{keyLabel(keys())}</kbd>}</Show>
            </button>
          </li>
        )}
      </For>
    </ul>
  );
}
