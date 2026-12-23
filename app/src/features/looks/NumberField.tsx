// A size control: a strip for the usual range, and a box for any exact number.

import { createUniqueId, Show } from "solid-js";

export function NumberField(props: {
  label: string;
  unit: string;
  min: number;
  max: number;
  step: number;
  value: number;
  own: boolean;
  disabled: boolean;
  preview: (value: number) => void;
  commit: (value: number) => void;
  clear: () => void;
}) {
  const id = createUniqueId();
  const typed = (event: { currentTarget: HTMLInputElement }) => {
    const value = event.currentTarget.valueAsNumber;
    // Any size may be typed; the strip only covers the usual ones.
    if (Number.isFinite(value) && value >= 0) props.commit(value);
    else event.currentTarget.value = String(props.value);
  };
  return (
    <div class="look-row look-number">
      <label for={id}>{props.label}</label>
      <input
        type="range"
        aria-label={props.label}
        min={props.min}
        max={props.max}
        step={props.step}
        value={props.value}
        disabled={props.disabled}
        onInput={(event) => props.preview(event.currentTarget.valueAsNumber)}
        onChange={(event) => props.commit(event.currentTarget.valueAsNumber)}
      />
      <input id={id} type="number" min={0} step="any" value={props.value} disabled={props.disabled} onChange={typed} />
      <span class="look-unit">{props.unit}</span>
      <Show when={props.own && !props.disabled}>
        <button type="button" class="link-button" aria-label={`Clear ${props.label.toLowerCase()}`} onClick={() => props.clear()}>Clear</button>
      </Show>
    </div>
  );
}
