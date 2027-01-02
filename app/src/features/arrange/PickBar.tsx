// The few things to do with what is picked, named, beside it (REQ-WRK-26). The rest is behind "More".

import { For, onMount, Show, type Component, type JSX } from "solid-js";
import { Dynamic } from "solid-js/web";

export interface Action {
  label: string;
  /** What it does in full, where the word on it says less. */
  tip?: string;
  icon: Component<{ "aria-hidden"?: "true" }>;
  press: () => void;
  pressed?: boolean;
  danger?: boolean;
}

export function PickBar(props: { label: string; actions: readonly (Action | false | undefined)[]; byKey: boolean; style: JSX.CSSProperties }) {
  let bar!: HTMLDivElement;
  onMount(() => { if (props.byKey) bar.querySelector("button")?.focus({ preventScroll: true }); });
  const shown = () => props.actions.filter((each): each is Action => Boolean(each));
  // By place, so that a button that changes its words keeps the focus.
  return (
    <div ref={bar} class="arrange-pick" role="toolbar" aria-label={props.label} style={props.style} onPointerDown={(event) => event.stopPropagation()}>
      <For each={shown().map((_, index) => index)}>
        {(index) => (
          <Show when={shown()[index]}>
            {(action) => (
              <button
                type="button"
                aria-label={action().tip}
                aria-pressed={action().pressed}
                data-danger={action().danger ? "" : undefined}
                onClick={() => action().press()}
              >
                <Dynamic component={action().icon} aria-hidden="true" />
                <span>{action().label}</span>
              </button>
            )}
          </Show>
        )}
      </For>
    </div>
  );
}
