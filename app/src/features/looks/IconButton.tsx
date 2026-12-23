// The style panel's picture button: the app's own (features/icons), which gives it its name and
// tooltip, with the panel's colors and the small mark that says a look sets the control.

import { type Component, type JSX, Show } from "solid-js";
import { IconButton as PictureButton } from "../icons/IconButton";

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
    <PictureButton
      class="look-icon"
      label={props.tip}
      icon={props.icon}
      pressed={props.on}
      disabled={props.disabled}
      press={() => props.press()}
      onPointerEnter={() => props.onPoint?.(true)}
      onPointerLeave={() => props.onPoint?.(false)}
    >
      {props.children}
      <Show when={props.mark}>
        {(mark) => <span class="look-mark" data-color={typeof mark() === "string" ? "" : undefined} style={typeof mark() === "string" ? { background: mark() as string } : undefined} />}
      </Show>
    </PictureButton>
  );
}
