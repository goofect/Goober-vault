// One row that opens to show more under it, so that a panel starts short (REQ-WRK-26).

import { createSignal, createUniqueId, Show, type Component, type JSX } from "solid-js";
import { Dynamic } from "solid-js/web";
import { ChevronRightIcon } from "../icons";

export function Fold(props: {
  label: string;
  icon?: Component<{ "aria-hidden"?: "true" }>;
  /** Whether it is open, where something else decides that. */
  open?: boolean;
  toggle?: () => void;
  /** Open from the start. */
  first?: boolean;
  /** Before the row: a handle to drag it by. */
  before?: JSX.Element;
  onKeyDown?: (event: KeyboardEvent) => void;
  children: JSX.Element;
}) {
  const [own, setOwn] = createSignal(props.first ?? false);
  const open = () => props.open ?? own();
  const id = createUniqueId();
  return (
    <div class="arrange-fold" data-open={open() ? "" : undefined}>
      <div class="arrange-fold-row">
        {props.before}
        <button
          type="button"
          aria-expanded={open()}
          aria-controls={open() ? id : undefined}
          onClick={() => props.toggle ? props.toggle() : setOwn(!own())}
          onKeyDown={(event) => props.onKeyDown?.(event)}
        >
          <Show when={props.icon}>{(icon) => <Dynamic component={icon()} aria-hidden="true" />}</Show>
          <span>{props.label}</span>
          <ChevronRightIcon class="icon arrange-fold-mark" aria-hidden="true" />
        </button>
      </div>
      <Show when={open()}>
        <div class="arrange-fold-body" id={id}><div>{props.children}</div></div>
      </Show>
    </div>
  );
}
