// A size control: a strip for the usual range, a box for any exact number, and a way back.

import { ResetIcon } from "../icons";
import { IconButton } from "./IconButton";

export function NumberField(props: {
  label: string;
  unit: string;
  min: number;
  max: number;
  step: number;
  value: number;
  /** This look sets the size itself. */
  own: boolean;
  disabled: boolean;
  preview: (value: number) => void;
  commit: (value: number) => void;
  clear: () => void;
  clearTip?: string;
}) {
  const typed = (event: { currentTarget: HTMLInputElement }) => {
    const value = event.currentTarget.valueAsNumber;
    // Any size may be typed; the strip only covers the usual ones.
    if (Number.isFinite(value) && value >= 0) props.commit(value);
    else event.currentTarget.value = String(props.value);
  };
  const exact = () => (props.unit ? `${props.label}, in ${props.unit}` : `${props.label}, exactly`);
  return (
    <div class="look-row">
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
      <input class="look-box" type="number" min={0} step="any" aria-label={exact()} title={exact()} value={props.value} disabled={props.disabled} onChange={typed} />
      <IconButton tip={props.clearTip ?? "Reset"} icon={ResetIcon} disabled={!props.own || props.disabled} press={() => props.clear()} />
    </div>
  );
}
