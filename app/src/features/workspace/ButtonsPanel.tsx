// A row of buttons the person put in their layout. Each runs a command or goes to another layout
// (REQ-WRK-32). What they are and say comes from the layout file.

import { For } from "solid-js";
import { commandsForCurrentWorkspace } from "../../commands";
import type { LayoutButton } from "../../host";
import { setState, state } from "../../state/vault";

export function ButtonsPanel(props: { items: readonly LayoutButton[] }) {
  return (
    <div class="layout-buttons" role="toolbar" aria-label="Layout buttons">
      <For each={props.items} fallback={<p class="empty">No buttons yet. Add them in Arrange.</p>}>
        {(item) => {
          const command = () => commandsForCurrentWorkspace().find(({ id }) => id === item.command);
          const layout = () => state.layoutRegistry?.layouts.find(({ spec }) => spec.id === item.layout)?.spec;
          const found = () => item.layout === undefined ? command()?.title : layout() && (layout()!.name ?? layout()!.id);
          return (
            <button
              type="button"
              disabled={found() === undefined}
              title={found() ?? (item.layout === undefined ? `There is no command "${item.command}" here.` : `There is no layout "${item.layout}".`)}
              aria-pressed={item.layout === undefined ? undefined : state.activeLayoutId === item.layout}
              // The command acts on what is in use, so the button must not take the focus from it.
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => {
                if (item.layout === undefined) command()?.run();
                else setState("activeLayoutId", item.layout);
              }}
            >
              {item.label ?? found() ?? item.command ?? item.layout}
            </button>
          );
        }}
      </For>
    </div>
  );
}
