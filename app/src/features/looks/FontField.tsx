// A typeface control: the app's own typefaces and this device's, each name drawn in itself.

import { createMemo, createSignal, For } from "solid-js";
import { ResetIcon } from "../icons";
import { IconButton } from "./IconButton";

/** The typefaces that ship with the app, so they look the same on every device. */
const SHIPPED = ["IBM Plex Mono", "Poppins"];

export function FontField(props: {
  label: string;
  /** The typeface now, set here or not. */
  value: string;
  own: boolean;
  fonts: readonly string[];
  disabled: boolean;
  /** No name puts the app's own back. */
  pick: (family: string | null) => void;
  clearTip?: string;
}) {
  const [typed, setTyped] = createSignal("");
  const all = createMemo(() => [...SHIPPED, ...props.fonts.filter((font) => !SHIPPED.includes(font))]);
  const shown = createMemo(() => all().filter((font) => font.toLowerCase().includes(typed().trim().toLowerCase())));
  const safe = (name: string) => name.trim().replace(/["\\;{}]/g, "");
  return (
    <>
      <div class="look-row">
        <input
          class="look-box look-wide"
          type="search"
          aria-label={`${props.label}, by name`}
          placeholder={props.value}
          spellcheck={false}
          disabled={props.disabled}
          value={typed()}
          onInput={(event) => setTyped(event.currentTarget.value)}
          onKeyDown={(event) => {
            // A name this device does not have can be typed in full, for the devices that do.
            const name = safe(typed());
            if (event.key !== "Enter" || !name) return;
            event.preventDefault();
            props.pick(all().find((font) => font.toLowerCase() === name.toLowerCase()) ?? (shown().length === 1 ? shown()[0] : name));
            setTyped("");
          }}
        />
        <IconButton tip={props.clearTip ?? "Reset"} icon={ResetIcon} disabled={!props.own || props.disabled} press={() => props.pick(null)} />
      </div>
      <div class="look-fonts" role="group" aria-label={props.label}>
        <For each={shown()}>
          {(font) => (
            <button type="button" aria-pressed={font === props.value} disabled={props.disabled} style={{ "font-family": `"${safe(font)}", var(--font-ui)` }} onClick={() => props.pick(safe(font))}>
              {font}
            </button>
          )}
        </For>
      </div>
    </>
  );
}
