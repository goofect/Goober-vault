// A row of buttons the person put in their layout. Each runs a command or goes to another layout
// (REQ-WRK-32). What they are and say comes from the layout file.

import { For } from "solid-js";
import { commandsForCurrentWorkspace } from "../../commands";
import type { LayoutButton } from "../../host";
import { arrangeOpen } from "../arrange/arrangeState";
import { setState, state } from "../../state/vault";

export function ButtonsPanel(props: { items: readonly LayoutButton[] }) {
  return (
    <div data-part="buttons" role="toolbar" aria-label="Layout buttons">
      <For each={props.items} fallback={<p class="empty">No buttons yet. Add them in Arrange.</p>}>
        {(item) => <LayoutButtonView item={item} />}
      </For>
    </div>
  );
}

/** One button from a layout file, in a panel or on the status bar. */
export function LayoutButtonView(props: { item: LayoutButton }) {
  const command = () => commandsForCurrentWorkspace().find(({ id }) => id === props.item.command);
  const layout = () => state.layoutRegistry?.layouts.find(({ spec }) => spec.id === props.item.layout)?.spec;
  const found = () => props.item.layout === undefined ? command()?.title : layout() && (layout()!.name ?? layout()!.id);
  return (
    <button
      type="button"
      // While Arrange is open the workspace is out of sight, so a command would act unseen.
      disabled={found() === undefined || arrangeOpen()}
      title={found() ?? (props.item.layout === undefined ? `There is no command "${props.item.command}" here.` : `There is no layout "${props.item.layout}".`)}
      aria-pressed={props.item.layout === undefined ? undefined : state.activeLayoutId === props.item.layout}
      // The command acts on what is in use, so the button must not take the focus from it.
      onMouseDown={(event) => event.preventDefault()}
      onClick={() => {
        if (props.item.layout === undefined) command()?.run();
        else setState("activeLayoutId", props.item.layout);
      }}
    >
      {props.item.label ?? found() ?? props.item.command ?? props.item.layout}
    </button>
  );
}
