// The style maker for the look of a note, a space, every space and parts of the window (REQ-WRK-23,
// REQ-WRK-30, REQ-WRK-31, REQ-WRK-34). It has a place of its own beside what it styles, so every change
// is seen in place, and it is made of icons: one control is open at a time.

import { type Component, createEffect, createMemo, createResource, createSignal, createUniqueId, For, on, onCleanup, onMount, Show } from "solid-js";
import { errorText, host, type LookChange } from "../../host";
import { composing } from "../../ime";
import { openNote, setState, state } from "../../state/vault";
import {
  AllSpacesIcon, BackgroundIcon, BorderIcon, CheckIcon, CloseIcon, CopyIcon, CornersIcon, GraphicIcon, HeadingIcon, LineSpacingIcon, LooksIcon, MenusIcon,
  NoneIcon, NoteIcon, PaddingIcon, RedoIcon, SpaceIcon, StatusBarIcon, TabsIcon, TextColorIcon, TextSizeIcon, TextWidthIcon, TrashIcon, TypefaceIcon, UndoIcon, WeightIcon,
} from "../icons";
import { freeFormCssOn, setFreeFormCssEnabled } from "../theme/freeFormCss";
import { ColorField } from "./ColorField";
import { FontField } from "./FontField";
import { Burst, Curl } from "./Graphics";
import { IconButton } from "./IconButton";
import { NumberField } from "./NumberField";
import { contrast, parseColor, textOn } from "./color";
import {
  canRedoLook, canUndoLook, changeLook, copyLook, deleteLook, endPreview, freeName, giveLook, lookName, previewLook, redoLook, selectorOf, undoLook,
} from "./lookEdits";
import { closeLookPanel, countWith, dressOf, isOnly, lookNamed, lookNameOf, looks, styleThis, surfaceOf, type OnlyLook, type Styled } from "./looks";
import "./looks.css";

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
const allShownAs = (selector: string) => [...document.querySelectorAll<HTMLElement>(selector)]
  .filter((element) => element.getClientRects().length > 0);
const shownAs = (selector: string) => allShownAs(selector)[0];
const unquoted = (family: string) => family.split(",")[0].trim().replace(/^["']|["']$/g, "");
/** The color behind an element, which may be drawn by something around it. */
const behind = (element: HTMLElement): string => {
  for (let at: HTMLElement | null = element; at; at = at.parentElement) {
    const color = getComputedStyle(at).backgroundColor;
    if (parseColor(color)) return color;
  }
  return "";
};

const WINDOW: Record<OnlyLook, { tip: string; name: string; icon: Component }> = {
  all_spaces: { tip: "Every space", name: "every space", icon: AllSpacesIcon },
  tabs: { tip: "Tabs", name: "the tabs", icon: TabsIcon },
  status_bar: { tip: "Status bar", name: "the status bar", icon: StatusBarIcon },
  menus: { tip: "Menus", name: "the menus", icon: MenusIcon },
};

const TOOLS = [
  { id: "font", tip: "Typeface", icon: TypefaceIcon, sets: ["font-family"] },
  { id: "heading", tip: "Heading typeface", icon: HeadingIcon, sets: ["--font-heading"], note: true },
  { id: "size", tip: "Text size", icon: TextSizeIcon, sets: ["font-size", "--text-size"] },
  { id: "weight", tip: "Weight", icon: WeightIcon, sets: ["font-weight"] },
  { id: "color", tip: "Text color", icon: TextColorIcon, sets: ["color"] },
  { id: "background", tip: "Background", icon: BackgroundIcon, sets: ["background-color"] },
  { id: "spacing", tip: "Line spacing", icon: LineSpacingIcon, sets: ["--editor-line-height"], note: true },
  { id: "width", tip: "Text width", icon: TextWidthIcon, sets: ["--measure"], note: true },
  { id: "padding", tip: "Space around", icon: PaddingIcon, sets: ["padding", "padding-inline"] },
  { id: "corners", tip: "Corners", icon: CornersIcon, sets: ["border-radius"] },
  { id: "border", tip: "Border", icon: BorderIcon, sets: ["border-width"] },
  { id: "graphic", tip: "Graphic", icon: GraphicIcon, sets: ["--graphic-burst", "--graphic-curl"], note: true },
] as const;
type Tool = (typeof TOOLS)[number]["id"];
type Drawer = Tool | "looks" | "copy";
const LINES = ["solid", "dashed", "dotted", "double"] as const;
const BURST = 64;
const CURL = 56;

/** Kept while the app is open, so going from note to note does not close a control in use. */
const [drawer, setDrawer] = createSignal<Drawer | null>("size");

export function LookPanel(props: { styled: Styled }) {
  let panel!: HTMLElement;
  const id = createUniqueId();
  const styled = () => props.styled;
  const isNote = () => styled().kind === "note";
  /** Tabs and the status bar are thin: their text and their space stay small. */
  const isBar = () => styled().kind === "tabs" || styled().kind === "status_bar";
  const element = () => shownAs(selectorOf(styled()));
  // Goes up when something may have been drawn, such as a note that was still opening.
  const [seen, setSeen] = createSignal(0);
  const title = createMemo(() => {
    seen();
    const thing = styled();
    if (thing.kind === "note") return nameOfNote(thing.path);
    if (thing.kind !== "space") return WINDOW[thing.kind].name;
    return element()?.querySelector<HTMLElement>("[data-panel-name]")?.dataset.panelName ?? "this space";
  });

  /** The note and the space at hand. Styling a part of the window does not lose sight of them. */
  const near = createMemo<{ note?: string | undefined; space?: string | undefined }>((before) => {
    seen();
    const thing = styled();
    const spaceOf = (inside: HTMLElement | undefined) => inside?.closest<HTMLElement>("[data-part='space']")?.dataset.spaceId;
    if (thing.kind === "note") return { note: thing.path, space: spaceOf(element()) };
    if (thing.kind === "space") return { note: element()?.querySelector<HTMLElement>("[data-part='editor'][data-note-path]")?.dataset.notePath ?? before.note, space: thing.id };
    if (before.note || before.space) return before;
    const open = shownAs("[data-part='editor'][data-note-path]");
    return { note: open?.dataset.notePath, space: spaceOf(open) };
  }, {});
  const targets = createMemo(() => {
    const { note, space } = near();
    const layout = state.activeLayoutId;
    return [
      { kind: "note", tip: "This note", icon: NoteIcon, styled: note === undefined ? null : { kind: "note", path: note } as Styled },
      { kind: "space", tip: "This space", icon: SpaceIcon, styled: space === undefined || layout === null ? null : { kind: "space", layout, id: space } as Styled },
      ...(Object.keys(WINDOW) as OnlyLook[]).map((kind) => ({ kind, tip: WINDOW[kind].tip, icon: WINDOW[kind].icon, styled: { kind } as Styled })),
    ];
  });
  /** What the pointer is on in the first row. A line is drawn around it in the window. */
  const [pointed, setPointed] = createSignal<Styled | null>(null);
  const rings = createMemo(() => {
    const thing = pointed();
    return thing ? allShownAs(selectorOf(thing)).map((each) => each.getBoundingClientRect()) : [];
  });

  const name = () => lookNameOf(styled());
  const look = createMemo(() => lookNamed(name(), styled().kind));
  const own = (property: string) => look()?.values.find((value) => value.property === property)?.value;
  const others = () => (name() ? countWith(name()!, styled().kind) - 1 : 0);
  const locked = () => state.readOnly || !freeFormCssOn() || Boolean(look()?.by_hand);
  const [fonts] = createResource(() => host.deviceFonts().catch(() => [] as string[]));
  const open = () => {
    const chosen = TOOLS.find((tool) => tool.id === drawer());
    if (chosen && "note" in chosen && !isNote()) return "size";
    return isOnly(styled().kind) && (drawer() === "looks" || drawer() === "copy") ? null : drawer();
  };
  const toggle = (wanted: Drawer) => {
    setPainting(false);
    setDrawer(open() === wanted ? null : wanted);
  };
  /** The color of a border or a graphic is chosen in the same drawer, when asked for. */
  const [painting, setPainting] = createSignal(false);

  // What it looks like now, read from the window, so that a control starts where it is.
  const [now, setNow] = createSignal({ font: "", heading: "", size: 16, spacing: 1.6, width: 660, color: "#25202f", background: "#f8f1ec", ornament: "#e7522c", weight: 400 });
  const measure = () => {
    setSeen((count) => count + 1);
    const thing = element();
    if (!thing) return;
    const style = getComputedStyle(thing);
    const line = thing.querySelector<HTMLElement>(".cm-line:not([class*='cm-lp-h'])") ?? thing.querySelector<HTMLElement>(".cm-scroller");
    const size = Number.parseFloat(style.fontSize) || 16;
    const column = thing.querySelector<HTMLElement>(".editor-surface");
    const heading = thing.querySelector<HTMLElement>(".cm-lp-heading, .editor-title");
    setNow({
      font: unquoted(style.fontFamily),
      heading: unquoted((heading ? getComputedStyle(heading) : style).fontFamily),
      size: round(size),
      spacing: round((Number.parseFloat(line ? getComputedStyle(line).lineHeight : "") || size * 1.6) / size),
      width: Math.round(Number.parseFloat(column ? getComputedStyle(column).maxWidth : "") || 660),
      color: style.color,
      background: behind(thing) || style.backgroundColor,
      ornament: style.getPropertyValue("--ornament").trim() || "#e7522c",
      weight: Number(style.fontWeight) || 400,
    });
  };
  createEffect(on([styled, look, freeFormCssOn], () => requestAnimationFrame(measure)));

  const preview = (changes: LookChange[]) => previewLook(styled(), changes);
  const change = (changes: LookChange[]) => void changeLook(styled(), title(), changes).then(() => requestAnimationFrame(measure));

  // A space's size reaches everything in it, each in its own proportion.
  const hasSpaces = () => styled().kind === "space" || styled().kind === "all_spaces";
  const sizeProperty = () => (hasSpaces() ? "--text-size" : "font-size");
  const setSize = (size: number): LookChange[] => [
    { property: sizeProperty(), value: `${round(size)}px` },
    // Lines have a fixed height until a look says otherwise, so bigger text brings its own.
    ...(own("--editor-line-height") || !(isNote() || hasSpaces()) ? [] : lineValues(1.6)),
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
    .filter((value) => /color$|^--ornament$/.test(value.property))
    .map((value) => value.value)
    .filter((value) => parseColor(value)))].slice(0, 16));
  const hard = () => {
    const [text, background] = [parseColor(own("color") ?? now().color), parseColor(own("background-color") ?? now().background)];
    const ratio = text && background ? contrast(text, background) : 21;
    return ratio < 4.5 ? `Hard to read: ${round(ratio, 1)} to 1` : undefined;
  };
  const pixels = (property: string) => Number.parseFloat(own(property) ?? "") || 0;
  /** `property` in pixels, as a control. */
  const length = (property: string) => ({
    value: pixels(property), own: own(property) !== undefined,
    set: (value: number): LookChange[] => [{ property, value: `${value}px` }],
    clear: () => change(cleared([property])),
  });

  /** The controls that are one number. */
  const numbers = {
    size: () => ({
      unit: "px", min: 10, max: isBar() ? 24 : 40, step: 0.5, value: Number.parseFloat(own(sizeProperty()) ?? "") || now().size,
      own: own(sizeProperty()) !== undefined, set: setSize,
      clear: () => change(cleared([sizeProperty(), ...(hasSpaces() ? lineValues(1).map((value) => value.property) : [])])),
    }),
    weight: () => ({
      unit: "", min: 100, max: 900, step: 100, value: Number(own("font-weight")) || now().weight, own: own("font-weight") !== undefined,
      set: (weight: number) => [{ property: "font-weight", value: String(Math.max(1, Math.min(1000, Math.round(weight)))) }],
      clear: () => change(cleared(["font-weight"])),
    }),
    spacing: () => ({
      unit: "", min: 1, max: 3, step: 0.05, value: Number.parseFloat(own("--editor-line-height") ?? "") || now().spacing,
      own: own("--editor-line-height") !== undefined, set: lineValues,
      clear: () => change(cleared(lineValues(1).map((value) => value.property))),
    }),
    width: () => ({ unit: "px", min: 300, max: 1600, step: 10, ...length("--measure"), value: pixels("--measure") || now().width }),
    padding: () => ({ unit: "px", min: 0, max: isBar() ? 60 : 120, step: 1, ...length(isBar() ? "padding-inline" : "padding") }),
    corners: () => ({ unit: "px", min: 0, max: 60, step: 1, ...length("border-radius") }),
    border: () => ({
      unit: "px", min: 0, max: 20, step: 1, ...length("border-width"),
      set: (value: number) => [{ property: "border-width", value: `${value}px` }, ...(own("border-style") ? [] : [{ property: "border-style", value: "solid" }])],
      clear: () => change(cleared(["border-width", "border-style", "border-color"])),
    }),
  };
  const number = () => numbers[open() as keyof typeof numbers]?.();
  const tipOf = (wanted: Drawer | null) => TOOLS.find((tool) => tool.id === wanted)?.tip ?? "";

  const pickFont = (property: string, family: string | null) =>
    change(family === null ? cleared([property])
      // The app's own comes after it, for a device without this one.
      : [{ property, value: `"${family}", var(${property === "font-family" && isNote() ? "--font-text" : "--font-ui"})` }]);

  const [burst, curl] = [() => pixels("--graphic-burst") > 0, () => pixels("--graphic-curl") > 0];
  const setGraphics = (wanted: { burst: boolean; curl: boolean }) => change([
    { property: "--graphic-burst", value: wanted.burst ? `${BURST}px` : null },
    { property: "--graphic-curl", value: wanted.curl ? `${CURL}px` : null },
  ]);

  const simpleColor = (property: string, start: string) => (
    <ColorField
      label={property === "border-color" ? "Border color" : property === "--ornament" ? "Graphic color" : "Text color"}
      value={own(property) ?? start} own={own(property) !== undefined} used={used()} disabled={locked()}
      warning={property === "color" ? hard() : undefined}
      preview={(color) => preview([{ property, value: color }])}
      commit={(color) => change([{ property, value: color }])}
      clear={() => change(cleared([property]))}
    />
  );
  const paint = (tip: string, color: string) => (
    <IconButton tip={tip} on={painting()} disabled={locked()} press={() => setPainting(!painting())}>
      <span class="look-now" style={{ background: color }} />
    </IconButton>
  );
  /** What a mark under a tool says: the color it sets, or that this look sets it. */
  const markOf = (tool: (typeof TOOLS)[number]) => {
    if (tool.id === "color") return own("color") ?? now().color;
    if (tool.id === "background") return own("background-color") ?? now().background;
    return tool.sets.some((property) => own(property) !== undefined);
  };

  onMount(() => {
    const thing = styled();
    const before = document.activeElement;
    if (thing.kind === "note" && !element()) void openNote(thing.path).then(() => requestAnimationFrame(measure));
    panel.focus({ preventScroll: true });
    onCleanup(() => {
      endPreview();
      if (before instanceof HTMLElement && before.isConnected && (panel.contains(document.activeElement) || document.activeElement === document.body)) before.focus({ preventScroll: true });
    });
  });

  const turnOn = () => void setFreeFormCssEnabled(true).catch((error: unknown) =>
    setState("error", `Looks could not be turned on: ${errorText(error)}`));

  return (
    <>
      <section
        ref={panel}
        class="look-panel"
        role="dialog"
        aria-labelledby={`${id}-title`}
        tabIndex={-1}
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
        <h2 id={`${id}-title`} class="visually-hidden">Style {title()}</h2>
        <div class="look-block">
          <div class="look-cells" role="group" aria-label="What to style">
            <For each={targets()}>
              {(target) => (
                <IconButton
                  tip={target.tip} icon={target.icon} on={target.kind === styled().kind} disabled={!target.styled}
                  press={() => { setPointed(null); setPainting(false); styleThis(target.styled!); }}
                  onPoint={(over) => setPointed(over ? target.styled : null)}
                />
              )}
            </For>
          </div>
          <div class="look-cells" data-few={isNote() ? undefined : ""} role="group" aria-label="How it looks">
            <For each={TOOLS.filter((tool) => isNote() || !("note" in tool))}>
              {(tool) => <IconButton tip={tool.tip} icon={tool.icon} on={open() === tool.id} mark={markOf(tool)} press={() => toggle(tool.id)} />}
            </For>
          </div>

          <Show when={!freeFormCssOn()}>
            <p class="look-note">
              Looks are kept in your vault's CSS file, which is off on this device.{" "}
              <button type="button" onClick={turnOn}>Turn it on</button>
            </p>
          </Show>
          <Show when={look()?.by_hand}>
            {(reason) => <p class="look-note">Change this look in your CSS file: {reason()}.</p>}
          </Show>
          <Show when={others() > 0}>
            <p class="look-note" role="status">{others() === 1 ? `Another ${isNote() ? "note" : "space"} has` : `${others()} other ${isNote() ? "notes" : "spaces"} have`} this look too, and will change with this one.</p>
          </Show>

          <Show when={open()}>
            <div class="look-drawer">
              <Show when={number()}>
                {(each) => (
                  <NumberField
                    label={tipOf(open())} unit={each().unit} min={each().min} max={each().max} step={each().step} value={each().value} own={each().own} disabled={locked()}
                    preview={(value) => preview(each().set(value))} commit={(value) => change(each().set(value))} clear={each().clear}
                  />
                )}
              </Show>
              <Show when={open() === "font"}>
                <FontField label="Typeface" value={own("font-family") ? unquoted(own("font-family")!) : now().font} own={own("font-family") !== undefined} fonts={fonts() ?? []} disabled={locked()} pick={(family) => pickFont("font-family", family)} />
              </Show>
              <Show when={open() === "heading"}>
                <FontField label="Heading typeface" value={own("--font-heading") ? unquoted(own("--font-heading")!) : now().heading} own={own("--font-heading") !== undefined} fonts={fonts() ?? []} disabled={locked()} pick={(family) => pickFont("--font-heading", family)} />
              </Show>
              <Show when={open() === "color"}>{simpleColor("color", now().color)}</Show>
              <Show when={open() === "background"}>
                <ColorField
                  label="Background" value={own("background-color") ?? now().background} own={own("background-color") !== undefined} used={used()} disabled={locked()} warning={hard()}
                  preview={(color) => preview(setBackground(color))}
                  commit={(color) => change(setBackground(color))}
                  clear={() => change(clearBackground())}
                />
              </Show>
              <Show when={open() === "border"}>
                <div class="look-cells look-inner" role="group" aria-label="Border line">
                  <For each={LINES}>
                    {(line) => (
                      <IconButton
                        tip={line[0].toUpperCase() + line.slice(1)} on={pixels("border-width") > 0 && own("border-style") === line} disabled={locked()}
                        press={() => change([{ property: "border-style", value: line }, ...(pixels("border-width") > 0 ? [] : [{ property: "border-width", value: line === "double" ? "3px" : "1px" }])])}
                      >
                        <span class="look-line" style={{ "border-top": `${line === "double" ? 5 : 2}px ${line} currentColor` }} />
                      </IconButton>
                    )}
                  </For>
                  {paint("Border color", own("border-color") ?? now().color)}
                </div>
                <Show when={painting()}>{simpleColor("border-color", now().color)}</Show>
              </Show>
              <Show when={open() === "graphic"}>
                <div class="look-cells look-inner" role="group" aria-label="Graphic">
                  <IconButton tip="None" icon={NoneIcon} on={!burst() && !curl()} disabled={locked()} press={() => setGraphics({ burst: false, curl: false })} />
                  <IconButton tip="Starburst" on={burst() && !curl()} disabled={locked()} press={() => setGraphics({ burst: true, curl: false })}><Burst /></IconButton>
                  <IconButton tip="Curl" on={curl() && !burst()} disabled={locked()} press={() => setGraphics({ burst: false, curl: true })}><Curl /></IconButton>
                  <IconButton tip="Both" on={burst() && curl()} disabled={locked()} press={() => setGraphics({ burst: true, curl: true })}>
                    <span class="look-both"><Burst size={15} /><Curl width={20} stroke={6} /></span>
                  </IconButton>
                  {paint("Graphic color", own("--ornament") ?? now().ornament)}
                </div>
                <Show when={painting()}>{simpleColor("--ornament", now().ornament)}</Show>
              </Show>
              <Show when={open() === "looks"}>
                <div class="look-saved" role="group" aria-label="Looks">
                  <button type="button" aria-pressed={!name()} aria-label="The app's own" title="The app's own" disabled={state.readOnly} onClick={() => void giveLook(styled(), null)}>Aa</button>
                  <For each={looks().filter((each) => each.target === styled().kind)}>
                    {(each) => {
                      const value = (property: string) => each.values.find((found) => found.property === property)?.value;
                      return (
                        <button
                          type="button" aria-pressed={each.name === name()} aria-label={each.name} title={each.name} disabled={state.readOnly}
                          style={{ background: value("background-color"), color: value("color"), "font-family": value("--font-heading") ?? value("font-family"), "font-weight": value("font-weight") }}
                          onClick={() => void giveLook(styled(), each.name)}
                        >
                          Aa
                        </button>
                      );
                    }}
                  </For>
                </div>
              </Show>
              <Show when={open() === "copy" && look()}>
                <form
                  class="look-row"
                  onSubmit={(event) => {
                    event.preventDefault();
                    const words = new FormData(event.currentTarget).get("name");
                    setDrawer("looks");
                    void copyLook(styled(), typeof words === "string" ? words : "");
                  }}
                >
                  <input
                    ref={(field) => queueMicrotask(() => { field.focus(); field.select(); })}
                    name="name"
                    class="look-box look-wide"
                    aria-label="Name of the copy"
                    spellcheck={false}
                    value={freeName(name() ?? title(), styled().kind)}
                    onChange={(event) => { event.currentTarget.value = lookName(event.currentTarget.value); }}
                  />
                  <button type="submit" class="look-icon" aria-label="Copy"><CheckIcon aria-hidden="true" /><span class="look-tip" aria-hidden="true">Copy</span></button>
                </form>
              </Show>
            </div>
          </Show>

          <div class="look-cells" role="group" aria-label="Looks and steps">
            <IconButton tip="Undo" icon={UndoIcon} disabled={!canUndoLook()} press={() => void undoLook()} />
            <IconButton tip="Redo" icon={RedoIcon} disabled={!canRedoLook()} press={() => void redoLook()} />
            <IconButton tip="Looks" icon={LooksIcon} on={open() === "looks"} disabled={isOnly(styled().kind)} press={() => toggle("looks")} />
            <IconButton tip="Copy to a new look" icon={CopyIcon} on={open() === "copy"} disabled={isOnly(styled().kind) || !look() || Boolean(look()!.by_hand) || state.readOnly} press={() => toggle("copy")} />
            <IconButton tip="Delete this look" icon={TrashIcon} disabled={!look() || Boolean(look()!.by_hand) || state.readOnly} press={() => void deleteLook(styled(), name()!)} />
            <IconButton tip="Close" icon={CloseIcon} press={closeLookPanel} />
          </div>
          <div class="look-foot"><Curl width={76} stroke={2.6} /></div>
        </div>
      </section>
      <For each={rings()}>
        {(box) => <div class="look-ring" aria-hidden="true" style={{ left: `${box.left}px`, top: `${box.top}px`, width: `${box.width}px`, height: `${box.height}px` }} />}
      </For>
      {/* Menus are only there while they are used, so one is drawn to see the change on. */}
      <Show when={styled().kind === "menus" || pointed()?.kind === "menus"}>
        <div class="context-menu look-menu" data-part="menu" {...dressOf("menus")} style={{ "--space-surface": surfaceOf("menus") }} aria-hidden="true" inert>
          <span class="context-menu-item"><span class="context-menu-label">Open</span></span>
          <span class="context-menu-item"><span class="context-menu-label">Rename</span><kbd class="context-menu-keys">F2</kbd></span>
          <hr class="context-menu-separator" />
          <span class="context-menu-item" data-danger=""><span class="context-menu-label">Move to trash</span></span>
        </div>
      </Show>
    </>
  );
}
