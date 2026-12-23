// The style maker for the look of a note, a space or every space (REQ-WRK-23, REQ-WRK-30,
// REQ-WRK-31). It stays beside what it styles, so every change is seen in place.

import { createEffect, createMemo, createResource, createSignal, createUniqueId, For, on, onCleanup, onMount, Show } from "solid-js";
import { errorText, host, type LookChange } from "../../host";
import { composing } from "../../ime";
import { openNote, setState, state } from "../../state/vault";
import { freeFormCssOn, setFreeFormCssEnabled } from "../theme/freeFormCss";
import { ColorField } from "./ColorField";
import { NumberField } from "./NumberField";
import { contrast, parseColor, textOn } from "./color";
import {
  canRedoLook, canUndoLook, changeLook, copyLook, deleteLook, endPreview, freeName, giveLook, lookName, previewLook, redoLook, selectorOf, undoLook,
} from "./lookEdits";
import { closeLookPanel, countWith, lookNamed, lookNameOf, looks, styleThis, type Styled } from "./looks";
import "./looks.css";

const PANEL = 300;
const GAP = 8;
/** Heading lines are this much tighter than the text's, as in the app's own look. */
const HEADING_SHARE = 1.3 / 1.6;
const round = (value: number, places = 2) => Number(value.toFixed(places));
const lineValues = (spacing: number): LookChange[] => [
  { property: "--editor-line-height", value: `${round(spacing, 3)}em` },
  ...[1, 2, 3, 4, 5, 6].map((level) => ({
    property: `--editor-h${level}-line-height`,
    value: `${round(Math.max(1.1, spacing * HEADING_SHARE), 3)}em`,
  })),
];
const cleared = (properties: readonly string[]): LookChange[] => properties.map((property) => ({ property, value: null }));

const nameOfNote = (path: string) => path.split("/").at(-1)!.replace(/\.md$/i, "");
const shownAs = (selector: string) => [...document.querySelectorAll<HTMLElement>(selector)]
  .find((element) => element.getClientRects().length > 0);

export function LookPanel(props: { styled: Styled }) {
  let panel!: HTMLElement;
  const id = createUniqueId();
  const styled = () => props.styled;
  const isNote = () => styled().kind === "note";
  const element = () => shownAs(selectorOf(styled()));
  const title = createMemo(() => {
    const thing = styled();
    if (thing.kind === "note") return nameOfNote(thing.path);
    if (thing.kind === "all_spaces") return "every space";
    return element()?.querySelector<HTMLElement>("[data-panel-name]")?.dataset.panelName ?? "this space";
  });
  /** The note, its space, and every space: one click apart, as each covers the one before. */
  const choices = createMemo(() => {
    const thing = styled();
    const here = element();
    const space = thing.kind === "all_spaces" ? undefined : here?.closest<HTMLElement>("[data-part='space']")?.dataset.spaceId;
    const note = thing.kind === "note" ? thing.path
      : thing.kind === "space" ? here?.querySelector<HTMLElement>("[data-part='editor'][data-note-path]")?.dataset.notePath : undefined;
    const layout = state.activeLayoutId;
    return [
      ...(note ? [{ label: "This note", styled: { kind: "note", path: note } as Styled }] : []),
      ...(space && layout !== null ? [{ label: "This space", styled: { kind: "space", layout, id: space } as Styled }] : []),
      { label: "Every space", styled: { kind: "all_spaces" } as Styled },
    ];
  });
  const name = () => lookNameOf(styled());
  const look = createMemo(() => lookNamed(name(), styled().kind));
  const own = (property: string) => look()?.values.find((value) => value.property === property)?.value;
  const others = () => (name() ? countWith(name()!, styled().kind) - 1 : 0);
  const locked = () => state.readOnly || !freeFormCssOn() || Boolean(look()?.by_hand);
  const [fonts] = createResource(() => host.deviceFonts().catch(() => [] as string[]));
  const [naming, setNaming] = createSignal(false);
  const [place, setPlace] = createSignal<{ left: number; top: number }>({ left: GAP, top: GAP });

  // What the note looks like now, read from the note, so that a control starts where it is.
  const [now, setNow] = createSignal({ font: "", size: 16, spacing: 1.6, width: 660, color: "#25202f", background: "#f8f1ec", weight: 400 });
  const measure = () => {
    const note = element();
    if (!note) return;
    const style = getComputedStyle(note);
    const line = note.querySelector<HTMLElement>(".cm-line:not([class*='cm-lp-h'])") ?? note.querySelector<HTMLElement>(".cm-scroller");
    const size = Number.parseFloat(style.fontSize) || 16;
    const column = note.querySelector<HTMLElement>(".editor-surface");
    setNow({
      font: style.fontFamily.split(",")[0].trim().replace(/^["']|["']$/g, ""),
      size: round(size),
      spacing: round((Number.parseFloat(line ? getComputedStyle(line).lineHeight : "") || size * 1.6) / size),
      width: Math.round(Number.parseFloat(column ? getComputedStyle(column).maxWidth : "") || 660),
      color: style.color,
      background: style.backgroundColor,
      weight: Number(style.fontWeight) || 400,
    });
  };
  createEffect(on([styled, look, freeFormCssOn], () => requestAnimationFrame(measure)));

  const preview = (changes: LookChange[]) => previewLook(styled(), changes);
  const change = (changes: LookChange[]) => void changeLook(styled(), title(), changes).then(() => requestAnimationFrame(measure));

  // A space's size reaches everything in it, each in its own proportion.
  const sizeProperty = () => (isNote() ? "font-size" : "--text-size");
  const clearSize = () => change(cleared([sizeProperty(), ...(isNote() ? [] : lineValues(1).map((value) => value.property))]));
  const setSize = (size: number): LookChange[] => [
    { property: sizeProperty(), value: `${round(size)}px` },
    // Lines have a fixed height until a look says otherwise, so bigger text brings its own.
    ...(own("--editor-line-height") ? [] : lineValues(1.6)),
  ];
  /** The text turns light or dark with a new background, until the person picks its color. */
  const setBackground = (background: string): LookChange[] => {
    const before = parseColor(own("background-color") ?? "");
    const text = own("color");
    const follows = text === undefined || (before !== null && text === textOn(before));
    return [{ property: "background-color", value: background }, ...(follows ? [{ property: "color", value: textOn(parseColor(background)!) }] : [])];
  };
  const clearBackground = (): LookChange[] => {
    const before = parseColor(own("background-color") ?? "");
    return cleared(before && own("color") === textOn(before) ? ["background-color", "color"] : ["background-color"]);
  };
  const used = createMemo(() => [...new Set(looks().flatMap((each) => each.values)
    .filter((value) => /color$/.test(value.property))
    .map((value) => value.value)
    .filter((value) => parseColor(value)))].slice(0, 16));
  const ratio = () => {
    const [text, background] = [parseColor(own("color") ?? now().color), parseColor(own("background-color") ?? now().background)];
    return text && background ? contrast(text, background) : null;
  };
  const pixels = (property: string) => Number.parseFloat(own(property) ?? "") || 0;

  const onFont = (field: HTMLInputElement) => {
    const family = field.value.trim().replace(/["\\;{}]/g, "");
    if (!family) return void (own("font-family") && change(cleared(["font-family"])));
    change([{ property: "font-family", value: `"${family}", var(${isNote() ? "--font-text" : "--font-ui"})` }]);
  };

  /** Beside the note where there is room, so it covers as little of the text as it can. */
  const settle = () => {
    const note = styled().kind === "all_spaces" ? undefined : element()?.getBoundingClientRect();
    const height = panel.offsetHeight;
    const right = window.innerWidth - PANEL - GAP;
    const left = !note ? right
      : window.innerWidth - note.right >= PANEL + GAP ? note.right + GAP
        : note.left >= PANEL + GAP ? note.left - PANEL - GAP : right;
    setPlace({ left: Math.max(GAP, left), top: Math.max(GAP, Math.min(note?.top ?? 48, window.innerHeight - height - GAP)) });
  };
  let held: { x: number; y: number } | null = null;

  onMount(() => {
    const thing = styled();
    if (thing.kind === "note" && !element()) void openNote(thing.path);
    settle();
    panel.focus({ preventScroll: true });
    window.addEventListener("resize", settle);
    onCleanup(() => {
      window.removeEventListener("resize", settle);
      endPreview();
    });
  });

  const turnOn = () => void setFreeFormCssEnabled(true).catch((error: unknown) =>
    setState("error", `Looks could not be turned on: ${errorText(error)}`));

  return (
    <section
      ref={panel}
      class="look-panel"
      role="dialog"
      aria-labelledby={`${id}-title`}
      tabIndex={-1}
      style={{ left: `${place().left}px`, top: `${place().top}px` }}
      onKeyDown={(event) => {
        if (composing(event)) return;
        const mod = event.metaKey || event.ctrlKey;
        if (event.key === "Escape") closeLookPanel();
        else if (mod && event.key.toLowerCase() === "z") void (event.shiftKey ? redoLook() : undoLook());
        else return;
        event.preventDefault();
        event.stopPropagation();
      }}
    >
      <header
        class="look-head"
        onPointerDown={(event) => {
          if (event.button !== 0 || (event.target as Element).closest("button")) return;
          held = { x: event.clientX - place().left, y: event.clientY - place().top };
          event.currentTarget.setPointerCapture?.(event.pointerId);
        }}
        onPointerMove={(event) => {
          if (!held) return;
          setPlace({
            left: Math.max(GAP - PANEL / 2, Math.min(event.clientX - held.x, window.innerWidth - PANEL / 2)),
            top: Math.max(0, Math.min(event.clientY - held.y, window.innerHeight - 40)),
          });
        }}
        onPointerUp={() => { held = null; }}
      >
        <h2 id={`${id}-title`}>Style {title()}</h2>
        <button type="button" onClick={closeLookPanel}>Done</button>
      </header>

      <div class="look-row">
        <label for={`${id}-for`}>Changes</label>
        <select id={`${id}-for`} onChange={(event) => styleThis(choices()[event.currentTarget.selectedIndex].styled)}>
          <For each={choices()}>{(choice) => <option selected={choice.styled.kind === styled().kind}>{choice.label}</option>}</For>
        </select>
      </div>
      <Show when={!freeFormCssOn()}>
        <p class="look-note">
          Looks are kept in your vault's CSS file, which is off on this device.{" "}
          <button type="button" class="link-button" onClick={turnOn}>Turn it on</button>
        </p>
      </Show>

      <Show when={styled().kind !== "all_spaces"}>
        <div class="look-row">
          <label for={`${id}-look`}>Look</label>
          <select
            id={`${id}-look`}
            disabled={state.readOnly}
            onChange={(event) => void giveLook(styled(), event.currentTarget.value || null)}
          >
            <option value="" selected={!name()}>The app's own</option>
            <For each={looks().filter((each) => each.target === styled().kind)}>{(each) => <option value={each.name} selected={each.name === name()}>{each.name}</option>}</For>
            <Show when={name() && !look()}><option value={name()} selected>{name()} (empty)</option></Show>
          </select>
        </div>
      </Show>
      <Show when={others() > 0}>
        <p class="look-note" role="status">{others() === 1 ? `Another ${isNote() ? "note" : "space"} has` : `${others()} other ${isNote() ? "notes" : "spaces"} have`} this look too, and will change with this one.</p>
      </Show>
      <Show when={look()?.by_hand}>
        {(reason) => <p class="look-note">Change this look in your CSS file: {reason()}.</p>}
      </Show>
      <Show when={look() && !look()!.by_hand && !state.readOnly}>
        <Show
          when={naming()}
          fallback={(
            <div class="look-actions">
              <Show when={styled().kind !== "all_spaces"}>
                <button type="button" class="link-button" onClick={() => setNaming(true)}>Copy to a new look</button>
              </Show>
              <button type="button" class="link-button" onClick={() => void deleteLook(styled(), name()!)}>Delete this look</button>
            </div>
          )}
        >
          <form
            class="look-row"
            onSubmit={(event) => {
              event.preventDefault();
              const words = new FormData(event.currentTarget).get("name");
              setNaming(false);
              void copyLook(styled(), typeof words === "string" ? words : "");
            }}
          >
            <label for={`${id}-name`}>Name</label>
            <input
              ref={(field) => queueMicrotask(() => field.select())}
              id={`${id}-name`}
              name="name"
              class="look-text"
              value={freeName(name() ?? title(), styled().kind)}
              onChange={(event) => { event.currentTarget.value = lookName(event.currentTarget.value); }}
            />
            <button type="submit">Copy</button>
          </form>
        </Show>
      </Show>

      <div class="look-row">
        <label for={`${id}-font`}>Typeface</label>
        <input
          id={`${id}-font`}
          class="look-text"
          list={`${id}-fonts`}
          spellcheck={false}
          placeholder={now().font}
          value={own("font-family")?.split(",")[0].replace(/^["']|["']$/g, "") ?? ""}
          disabled={locked()}
          onChange={(event) => onFont(event.currentTarget)}
        />
        <datalist id={`${id}-fonts`}><For each={fonts()}>{(font) => <option value={font} />}</For></datalist>
      </div>
      <NumberField
        label="Size" unit="px" min={10} max={40} step={0.5} value={Number.parseFloat(own(sizeProperty()) ?? "") || now().size}
        own={own(sizeProperty()) !== undefined} disabled={locked()}
        preview={(size) => preview(setSize(size))} commit={(size) => change(setSize(size))}
        clear={clearSize}
      />
      <Show when={isNote()}>
        <NumberField
          label="Line spacing" unit="×" min={1} max={3} step={0.05} value={Number.parseFloat(own("--editor-line-height") ?? "") || now().spacing}
          own={own("--editor-line-height") !== undefined} disabled={locked()}
          preview={(spacing) => preview(lineValues(spacing))} commit={(spacing) => change(lineValues(spacing))}
          clear={() => change(cleared(lineValues(1).map((value) => value.property)))}
        />
        <NumberField
          label="Text width" unit="px" min={300} max={1600} step={10} value={Number.parseFloat(own("--measure") ?? "") || now().width}
          own={own("--measure") !== undefined} disabled={locked()}
          preview={(width) => preview([{ property: "--measure", value: `${width}px` }])}
          commit={(width) => change([{ property: "--measure", value: `${width}px` }])}
          clear={() => change(cleared(["--measure"]))}
        />
      </Show>
      <ColorField
        label="Text color" value={own("color") ?? now().color} own={own("color") !== undefined} used={used()} disabled={locked()}
        preview={(color) => preview([{ property: "color", value: color }])}
        commit={(color) => change([{ property: "color", value: color }])}
        clear={() => change(cleared(["color"]))}
      />
      <ColorField
        label="Background" value={own("background-color") ?? now().background} own={own("background-color") !== undefined} used={used()} disabled={locked()}
        preview={(color) => preview(setBackground(color))}
        commit={(color) => change(setBackground(color))}
        clear={() => change(clearBackground())}
      />
      <Show when={ratio() !== null && ratio()! < 4.5}>
        <p class="look-note" role="status">This text may be hard to read: its contrast is {round(ratio()!, 1)} to 1, and 4.5 is easy for most people.</p>
      </Show>

      <details>
        <summary>Weight, space and border</summary>
        <NumberField
          label="Weight" unit="" min={100} max={900} step={100} value={Number(own("font-weight")) || now().weight}
          own={own("font-weight") !== undefined} disabled={locked()}
          preview={(weight) => preview([{ property: "font-weight", value: String(weight) }])}
          commit={(weight) => change([{ property: "font-weight", value: String(Math.max(1, Math.min(1000, Math.round(weight)))) }])}
          clear={() => change(cleared(["font-weight"]))}
        />
        <For each={[["Space around", "padding", 120], ["Rounded corners", "border-radius", 60]] as const}>
          {([label, property, max]) => (
            <NumberField
              label={label} unit="px" min={0} max={max} step={1} value={pixels(property)}
              own={own(property) !== undefined} disabled={locked()}
              preview={(value) => preview([{ property, value: `${value}px` }])}
              commit={(value) => change([{ property, value: `${value}px` }])}
              clear={() => change(cleared([property]))}
            />
          )}
        </For>
        <NumberField
          label="Border" unit="px" min={0} max={20} step={1} value={pixels("border-width")}
          own={own("border-width") !== undefined} disabled={locked()}
          preview={(value) => preview([{ property: "border-width", value: `${value}px` }, { property: "border-style", value: own("border-style") ?? "solid" }])}
          commit={(value) => change([{ property: "border-width", value: `${value}px` }, ...(own("border-style") ? [] : [{ property: "border-style", value: "solid" }])])}
          clear={() => change(cleared(["border-width", "border-style", "border-color"]))}
        />
        <Show when={own("border-width") !== undefined}>
          <div class="look-row">
            <label for={`${id}-border`}>Border line</label>
            <select id={`${id}-border`} disabled={locked()} onChange={(event) => change([{ property: "border-style", value: event.currentTarget.value }])}>
              <For each={["solid", "dashed", "dotted", "double"]}>
                {(style) => <option value={style} selected={own("border-style") === style}>{style[0].toUpperCase() + style.slice(1)}</option>}
              </For>
            </select>
          </div>
          <ColorField
            label="Border color" value={own("border-color") ?? now().color} own={own("border-color") !== undefined} used={used()} disabled={locked()}
            preview={(color) => preview([{ property: "border-color", value: color }])}
            commit={(color) => change([{ property: "border-color", value: color }])}
            clear={() => change(cleared(["border-color"]))}
          />
        </Show>
      </details>

      <footer class="look-actions">
        <button type="button" disabled={!canUndoLook()} onClick={() => void undoLook()}>Undo</button>
        <button type="button" disabled={!canRedoLook()} onClick={() => void redoLook()}>Redo</button>
      </footer>
    </section>
  );
}
