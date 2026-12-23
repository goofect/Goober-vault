// A button that shows a picture in place of its name. The name is still there: screen readers get
// it as the label, and the app's tooltip shows it on hover and on keyboard focus (tooltip.ts).

import { type Component, type JSX, Show, splitProps } from "solid-js";
import { Dynamic } from "solid-js/web";
import "./iconButton.css";

type ButtonProps = Omit<
  JSX.ButtonHTMLAttributes<HTMLButtonElement>,
  "children" | "disabled" | "onClick" | "aria-label" | "aria-pressed" | "aria-disabled"
>;

export function IconButton(props: ButtonProps & {
  /** The button's name: what it does, in sentence case. */
  label: string;
  icon?: Component<{ "aria-hidden"?: "true" }>;
  press: () => void;
  /** The command it runs, so the tooltip can show the key for it. */
  command?: string;
  /** Chosen, or open. Left out for a button that only does something. */
  pressed?: boolean;
  disabled?: boolean;
  /** Drawn after the icon: a mark, or a drawing in place of an icon. */
  children?: JSX.Element;
}) {
  const [own, rest] = splitProps(props, ["label", "icon", "press", "command", "pressed", "disabled", "children", "class"]);
  return (
    <button
      type="button"
      {...rest}
      class={own.class ? `icon-button ${own.class}` : "icon-button"}
      aria-label={own.label}
      aria-pressed={own.pressed}
      // Not `disabled`: the button stays reachable, so its name can still be read.
      aria-disabled={own.disabled || undefined}
      data-tip={own.label}
      data-command={own.command}
      onClick={() => { if (!own.disabled) own.press(); }}
    >
      <Show when={own.icon}>{(icon) => <Dynamic component={icon()} aria-hidden="true" />}</Show>
      {own.children}
    </button>
  );
}
