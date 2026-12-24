// A color control: a square for shade, a strip for hue, a code to type, a picker for any
// point on the screen where the system has one, the colors already in use, and a way back.

import { createEffect, createMemo, createSignal, For, on, Show } from "solid-js";
import { PickIcon, ResetIcon, WarningIcon } from "../icons";
import { fromHsv, parseColor, toHex, toHsv, type Hsv } from "./color";
import { IconButton } from "./IconButton";

interface EyeDropperWindow { EyeDropper?: new () => { open(): Promise<{ sRGBHex: string }> } }

const clamp = (value: number) => Math.max(0, Math.min(1, value));

export function ColorField(props: {
  label: string;
  /** The color now, set here or not. */
  value: string;
  /** This look sets the color itself. */
  own: boolean;
  /** Colors the looks use already. */
  used: readonly string[];
  /** Why the color is a poor choice here, if it is. */
  warning?: string | undefined;
  disabled: boolean;
  preview: (color: string) => void;
  commit: (color: string) => void;
  clear: () => void;
  clearTip?: string;
}) {
  const shown = () => parseColor(props.value) ?? { r: 0, g: 0, b: 0 };
  const [hsv, setHsv] = createSignal<Hsv>(toHsv(shown()));
  const code = createMemo(() => toHex(fromHsv(hsv())));
  // Gray has no hue and black has no shade, so the place in the picker is kept while it
  // still means the color shown.
  createEffect(on(() => toHex(shown()), (next) => { if (next !== code()) setHsv(toHsv(shown())); }));
  const eyeDropper = (window as EyeDropperWindow).EyeDropper;

  const move = (next: Partial<Hsv>) => {
    setHsv((now) => ({ ...now, ...next }));
    props.preview(code());
  };
  const pick = (color: string) => {
    const read = parseColor(color);
    if (!read) return false;
    setHsv(toHsv(read));
    props.commit(toHex(read));
    return true;
  };

  let square!: HTMLDivElement;
  const toPoint = (event: PointerEvent) => {
    const box = square.getBoundingClientRect();
    move({ s: clamp((event.clientX - box.left) / box.width), v: 1 - clamp((event.clientY - box.top) / box.height) });
  };
  const byKey = (event: KeyboardEvent) => {
    const step = event.shiftKey ? 0.1 : 0.01;
    const { s, v } = hsv();
    if (event.key === "ArrowLeft") move({ s: clamp(s - step) });
    else if (event.key === "ArrowRight") move({ s: clamp(s + step) });
    else if (event.key === "ArrowUp") move({ v: clamp(v + step) });
    else if (event.key === "ArrowDown") move({ v: clamp(v - step) });
    else return;
    event.preventDefault();
  };
  const commit = () => props.commit(code());

  return (
    <div class="look-picker" role="group" aria-label={props.label} inert={props.disabled}>
      <div
        ref={square}
        class="look-square"
        style={{ "--look-hue": `hsl(${hsv().h} 100% 50%)` }}
        role="slider"
        tabIndex={0}
        aria-label="Shade. Left and right change how strong it is, up and down how light."
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(hsv().s * 100)}
        aria-valuetext={`${Math.round(hsv().s * 100)}% strong, ${Math.round(hsv().v * 100)}% light`}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          square.setPointerCapture?.(event.pointerId);
          toPoint(event);
        }}
        onPointerMove={(event) => { if (event.buttons & 1) toPoint(event); }}
        onPointerUp={commit}
        onKeyDown={byKey}
        onKeyUp={(event) => { if (event.key.startsWith("Arrow")) commit(); }}
      >
        <span class="look-point" style={{ left: `${hsv().s * 100}%`, top: `${(1 - hsv().v) * 100}%`, background: code() }} />
      </div>
      <input
        class="look-hue"
        type="range"
        min={0}
        max={360}
        aria-label="Hue"
        value={Math.round(hsv().h)}
        onInput={(event) => move({ h: event.currentTarget.valueAsNumber })}
        onChange={commit}
      />
      <div class="look-row">
        <span class="look-now" style={{ background: code() }} />
        <input
          class="look-box look-code"
          aria-label={`${props.label}, as a code`}
          spellcheck={false}
          value={code()}
          onChange={(event) => { if (!pick(event.currentTarget.value)) event.currentTarget.value = code(); }}
        />
        <Show when={props.warning}>
          {(warning) => <span class="look-icon look-warning" role="img" tabIndex={0} aria-label={warning()} data-tip={warning()}><WarningIcon aria-hidden="true" /></span>}
        </Show>
        <span class="look-gap" />
        <Show when={eyeDropper}>
          {(Dropper) => (
            <IconButton tip="Pick from screen" icon={PickIcon} press={() => void new (Dropper())().open().then((found) => pick(found.sRGBHex), () => undefined)} />
          )}
        </Show>
        <IconButton tip={props.clearTip ?? "Reset"} icon={ResetIcon} disabled={!props.own} press={() => props.clear()} />
      </div>
      <Show when={props.used.length}>
        <div class="look-used" role="group" aria-label="Colors in use">
          <For each={props.used}>
            {(color) => <button type="button" style={{ background: color }} aria-label={color} title={color} onClick={() => pick(color)} />}
          </For>
        </div>
      </Show>
    </div>
  );
}
