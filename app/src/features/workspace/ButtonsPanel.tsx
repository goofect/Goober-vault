// A row of buttons the person put in their layout. Each runs a command, goes to another layout or
// opens a menu (REQ-WRK-32). What they are, say and show comes from the layout file.

import { For, Show } from "solid-js";
import { commandListed, commandsForCurrentWorkspace } from "../../commands";
import type { LayoutButton } from "../../host";
import { arrangeOpen, LAYOUT_EDITOR } from "../arrange/arrangeState";
import { setState, state } from "../../state/vault";
import { IconButton } from "../icons/IconButton";
import { LAYOUT_ICONS } from "./layoutIcons";
import { openLayoutMenu } from "./layoutMenu";

export function ButtonsPanel(props: { items: readonly LayoutButton[] }) {
  return (
    <div data-part="buttons" role="toolbar" aria-label="Layout buttons">
      <For each={props.items} fallback={<p class="empty">No buttons yet. Add them in the {LAYOUT_EDITOR}.</p>}>
        {(item) => <LayoutButtonView item={item} />}
      </For>
    </div>
  );
}

/** One button from a layout file, in a panel or on the status bar. */
export function LayoutButtonView(props: { item: LayoutButton }) {
  const command = () => commandsForCurrentWorkspace().find(({ id }) => id === props.item.command);
  const layout = () => state.layoutRegistry?.layouts.find(({ spec }) => spec.id === props.item.layout)?.spec;
  /** What it does, in words, or nothing when that is not here. */
  const found = () => props.item.menu ? props.item.label ?? "Menu"
    : props.item.layout === undefined ? command()?.title : layout() && (layout()!.name ?? layout()!.id);
  const missing = () => props.item.layout === undefined ? `There is no command "${props.item.command}" here.` : `There is no layout "${props.item.layout}".`;
  const icon = () => LAYOUT_ICONS[props.item.icon ?? ""];
  const press = (button: HTMLElement) => {
    if (props.item.menu) void openLayoutMenu(button, props.item.menu);
    else if (props.item.layout === undefined) command()?.run();
    else setState("activeLayoutId", props.item.layout);
  };
  // While Arrange is open the workspace is out of sight, so a command would act unseen.
  const off = () => found() === undefined || arrangeOpen();
  const pressed = () => props.item.layout === undefined ? undefined : state.activeLayoutId === props.item.layout;
  let pictured!: HTMLButtonElement;
  return (
    <Show
      when={icon()}
      fallback={
        <button
          type="button"
          disabled={off()}
          title={found() ?? missing()}
          aria-pressed={pressed()}
          aria-haspopup={props.item.menu ? "menu" : undefined}
          // The command acts on what is in use, so the button must not take the focus from it.
          onMouseDown={(event) => event.preventDefault()}
          onClick={(event) => press(event.currentTarget)}
        >
          {props.item.label ?? found() ?? props.item.command ?? props.item.layout}
        </button>
      }
    >
      {(shown) => (
        <IconButton
          ref={pictured}
          label={props.item.label ?? found() ?? missing()}
          icon={shown()}
          command={props.item.command}
          pressed={pressed()}
          disabled={off() || (props.item.command !== undefined && !commandListed(props.item.command))}
          aria-haspopup={props.item.menu ? "menu" : undefined}
          onMouseDown={(event) => event.preventDefault()}
          press={() => press(pictured)}
        />
      )}
    </Show>
  );
}
