// A button that is a picture. Its name shows when it is pointed at or reached with the keyboard.

import { type Component, type JSX, Show } from "solid-js";
import { Dynamic } from "solid-js/web";

export function IconButton(props: {
  tip: string;
  icon?: Component<{ "aria-hidden"?: "true" }>;
  /** Drawn in place of an icon. */
  children?: JSX.Element;
  /** Chosen, or open. Left out for a button that only does something. */
  on?: boolean;
  /** The look sets this itself: a small mark, or the color it sets. */
  mark?: string | boolean;
  disabled?: boolean;
  press: () => void;
  onPoint?: (over: boolean) => void;
}) {
  return (
    <button
      type="button"
      class="look-icon"
      aria-label={props.tip}
      aria-pressed={props.on}
      disabled={props.disabled}
      onClick={() => props.press()}
      onPointerEnter={() => props.onPoint?.(true)}
      onPointerLeave={() => props.onPoint?.(false)}
    >
      <Show when={props.icon} fallback={props.children}>{(icon) => <Dynamic component={icon()} aria-hidden="true" />}</Show>
      <Show when={props.mark}>
        {(mark) => <span class="look-mark" data-color={typeof mark() === "string" ? "" : undefined} style={typeof mark() === "string" ? { background: mark() as string } : undefined} />}
      </Show>
      <span class="look-tip" aria-hidden="true">{props.tip}</span>
    </button>
  );
}
