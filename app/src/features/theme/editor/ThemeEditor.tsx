// The theme editor (REQ-WRK-55): the colors, shapes and typefaces of the theme drawn now, changed
// in place. Every change is one checked save to the theme's file.

import { type Component, createEffect, createMemo, createSignal, For, Match, on, onCleanup, onMount, Show, Switch } from "solid-js";
import { commandsForCurrentWorkspace } from "../../../commands";
import { errorText, host, type ThemeDocument } from "../../../host";
import { state } from "../../../state/vault";
import {
  BackgroundIcon, BlurIcon, BorderIcon, CloseIcon, CodeIcon, ControlCornersIcon, CopyIcon, CornersIcon, DarkLightIcon,
  FrameGapIcon, GlowIcon, GraphicIcon, HeadingCaseIcon, HeadingIcon, LabelCaseIcon, LineSpacingIcon, NoteIcon, OwnDarkIcon,
  MenusIcon, PaddingIcon, PaneGapIcon, PaneStyleIcon, PlusIcon, PressIcon, RedoIcon, ShadowIcon, ShadowKindIcon, SpaceIcon,
  StatusBarIcon, TabsIcon, TextColorIcon, TextSizeIcon, TextWidthIcon, TitleSizeIcon, TypefaceIcon, UndoIcon, VideoIcon, WeightIcon,
  WindowIcon, CheckIcon, LinkIcon, ListViewIcon, RuleIcon, SmallCornersIcon,
} from "../../icons";
import { ColorField } from "../../looks/ColorField";
import { parseColor, toHex } from "../../looks/color";
import { FontField } from "../../looks/FontField";
import { IconButton } from "../../looks/IconButton";
import { NumberField } from "../../looks/NumberField";
import { applyTheme, BACKDROP_SHOW, currentThemeWarnings, drawnTheme, loadActiveTheme } from "../apply";
import { closeThemeEditor } from "../editorOpen";
import { chooseTheme, refreshThemes, themeList } from "../themeChoice";
import {
  BACKDROP_KINDS, CHOICES, COLORS, firstFamily, FONTS, freeThemeName, joinAlpha, PAINTS, PART_NAMES, partSettings, SIZES, splitAlpha, valueOf,
  withOwnDark, withValue,
} from "./themeEdits";
import "../../looks/looks.css";
import "./themeEditor.css";

type Section = "colors" | "shapes" | "fonts" | "parts" | "paints" | "background";
type Part = (typeof PART_NAMES)[number]["part"];
type Icon = Component<{ "aria-hidden"?: "true" }>;
const SECTIONS: readonly { id: Section; tip: string; icon: Icon }[] = [
  { id: "colors", tip: "Colors", icon: BackgroundIcon },
  { id: "shapes", tip: "Shapes and spacing", icon: CornersIcon },
  { id: "fonts", tip: "Typefaces", icon: TypefaceIcon },
  { id: "parts", tip: "Parts of the window", icon: TabsIcon },
  { id: "paints", tip: "Gradients and shadows", icon: GraphicIcon },
  { id: "background", tip: "Live background", icon: VideoIcon },
];
const PART_ICONS: Record<Part, Icon> = { space: SpaceIcon, tab: TabsIcon, bar: StatusBarIcon, menu: MenusIcon };
const SETTING_ICONS: Record<string, Icon> = {
  "Text color": TextColorIcon, "Typeface": TypefaceIcon, "Text size": TextSizeIcon, "Weight": WeightIcon, "Corners": CornersIcon,
  "Space around": PaddingIcon, "Border": BorderIcon, "Border line": LineSpacingIcon, "Border color": BackgroundIcon,
};
const SHAPE_ICONS: Record<string, Icon> = {
  "--radius": CornersIcon, "--control-radius": ControlCornersIcon, "--border-width": BorderIcon, "--space-unit": PaddingIcon,
  "--frame-gap": FrameGapIcon, "--pane-gap": PaneGapIcon, "--shadow-size": ShadowIcon, "--blur": BlurIcon,
  "--press-offset": PressIcon, "--radius-small": SmallCornersIcon, "--row-height": ListViewIcon, "--bar-height": TabsIcon,
  "--lines": RuleIcon, "--chosen-mark": CheckIcon, "--link-style": LinkIcon, "--text-size": TextSizeIcon, "--display-size": TitleSizeIcon, "--label-tracking": TextWidthIcon,
  "--shadow-style": ShadowKindIcon, "--pane-style": PaneStyleIcon, "--heading-weight": WeightIcon, "--heading-case": HeadingCaseIcon,
  "--label-case": LabelCaseIcon, "--ornament-shape": GraphicIcon, "--note-glow": GlowIcon, "--window-material": WindowIcon,
};
const FONT_ICONS: Record<string, Icon> = { "--font-ui": LineSpacingIcon, "--font-text": NoteIcon, "--font-heading": HeadingIcon, "--font-code": CodeIcon };

const NAMES = new Map([
  ...[...COLORS, ...SIZES, ...CHOICES, ...FONTS, ...PAINTS].map((each) => [each.token, each.tip] as const),
  ...PART_NAMES.flatMap(({ part, tip }) => partSettings(part).map((each) => [each.token, `${tip}: ${each.tip.toLowerCase()}`] as const)),
]);

const showsDark = () => {
  const chosen = document.documentElement.dataset.theme;
  return chosen ? chosen === "dark" : window.matchMedia?.("(prefers-color-scheme: dark)").matches === true;
};

export function ThemeEditor() {
  const [theme, setTheme] = createSignal<ThemeDocument | null>(null);
  const [problem, setProblem] = createSignal<string | null>(null);
  const [section, setSection] = createSignal<Section>("colors");
  const [picked, setPicked] = createSignal<string | null>(null);
  const [part, setPart] = createSignal<Part>("space");
  const [past, setPast] = createSignal<ThemeDocument[]>([]);
  const [future, setFuture] = createSignal<ThemeDocument[]>([]);
  const [dark, setDark] = createSignal(showsDark());
  const [fonts, setFonts] = createSignal<string[]>([]);
  const locked = () => state.readOnly;
  let panel!: HTMLElement;
  let reading = 0;
  let previewing = 0;
  let queue: Promise<void> = Promise.resolve();

  createEffect(on(drawnTheme, ({ id }) => {
    const mine = ++reading;
    if (theme() && theme()!.id !== id) {
      setTheme(null);
      setPast([]);
      setFuture([]);
    }
    if (!id) return;
    host.themeRead(id).then(
      (read) => { if (mine === reading) setTheme(read); },
      (error: unknown) => { if (mine === reading) setProblem(errorText(error)); },
    );
  }));

  /** Why a change was not saved, in the panel's words. */
  const refusal = (error: unknown) => {
    // The core names a value by its token; the panel names it as its button does.
    const words = errorText(error).replace(/^invalid query: /, "").replace(/^Flat theme token `(--[\w-]+)`/, (found, token) => NAMES.get(token) ?? found);
    if (!words.includes("contrast")) return words;
    const help = theme()?.dark === null ? " The moon button gives light and dark their own colors." : "";
    return `Not saved: text would be too hard to read with that color.${help}`;
  };

  /** Draws what a change would give, without writing it. */
  const preview = (change: (now: ThemeDocument) => ThemeDocument) => {
    const now = theme();
    if (!now || locked()) return;
    const mine = ++previewing;
    host.themePreview(change(now)).then((load) => { if (mine === previewing) applyTheme(load); }, () => undefined);
  };

  /** One save at a time, each made from the theme as the last one left it. */
  const write = (change: (now: ThemeDocument) => ThemeDocument | undefined, remember: (before: ThemeDocument) => void) => {
    queue = queue.then(async () => {
      const before = theme();
      const after = before && !locked() ? change(before) : undefined;
      previewing += 1;
      if (!before || !after || JSON.stringify(after) === JSON.stringify(before)) return;
      reading += 1;
      try {
        await host.themeSave(before, after);
        remember(before);
        setTheme(after);
        setProblem(null);
      } catch (error) {
        setProblem(refusal(error));
      }
      // Draws the file as it is, which also takes back a refused preview.
      await loadActiveTheme();
      if (before.name !== after.name) await refreshThemes();
    });
    return queue;
  };
  const save = (change: (now: ThemeDocument) => ThemeDocument) =>
    write(change, (before) => { setPast((all) => [...all, before]); setFuture([]); });
  const undo = () => write(() => past().at(-1), (before) => { setPast((all) => all.slice(0, -1)); setFuture((all) => [...all, before]); });
  const redo = () => write(() => future().at(-1), (before) => { setFuture((all) => all.slice(0, -1)); setPast((all) => [...all, before]); });

  const make = async (copy: boolean) => {
    const from = copy ? theme() : null;
    const name = freeThemeName(from ? `${from.name} copy` : "New theme", themeList().themes.map((each) => each.name));
    try {
      const made = await host.themeCreate(name, from?.id ?? null);
      setProblem(null);
      await chooseTheme(made.id);
    } catch (error) {
      setProblem(errorText(error));
    }
  };

  /** The file is copied into the vault first, then the theme is told its name. */
  const chooseBackdrop = async () => {
    try {
      const source = await host.pickFile("Background picture or video", [...BACKDROP_KINDS]);
      if (!source) return;
      const name = await host.backdropImport(source);
      setValue("--backdrop-media", name);
    } catch (error) {
      setProblem(errorText(error));
    }
  };

  const value = (token: string) => (theme() ? valueOf(theme()!, token, dark()) : undefined);
  const setValue = (token: string, next: string | null) => void save((now) => withValue(now, token, next, dark()));
  const previewValue = (token: string, next: string) => preview((now) => withValue(now, token, next, dark()));

  /** What is drawn for a CSS variable now, for a value the theme leaves out. */
  const drawn = (name: string) => {
    drawnTheme();
    dark();
    return name ? getComputedStyle(document.documentElement).getPropertyValue(name).trim() : "";
  };
  const drawnColor = (name: string) => {
    drawnTheme();
    dark();
    const probe = panel.appendChild(document.createElement("span"));
    probe.style.color = `var(${name})`;
    const color = getComputedStyle(probe).color;
    probe.remove();
    // A wash is see-through: its color is what the picker changes.
    const parts = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)/.exec(color);
    return parts ? toHex({ r: Number(parts[1]), g: Number(parts[2]), b: Number(parts[3]) }) : parseColor(color) ? color : "#000000";
  };
  const size = (token: string, shows: string) => {
    const set = value(token);
    const amount = Number.parseFloat(/-?[\d.]+/.exec(set ?? drawn(shows))?.[0] ?? "0");
    return set?.endsWith("rem") ? amount * 16 : amount;
  };
  const used = createMemo(() => [...new Set([...Object.values(theme()?.tokens ?? {}), ...Object.values(theme()?.dark ?? {})]
    .filter((each) => /^#[0-9a-f]{6}([0-9a-f]{2})?$/i.test(each)).map((each) => splitAlpha(each).color.toLowerCase()))].slice(0, 18));

  onMount(() => {
    const before = document.activeElement;
    const appearance = () => setDark(showsDark());
    const observer = new MutationObserver(appearance);
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    const system = window.matchMedia?.("(prefers-color-scheme: dark)");
    system?.addEventListener?.("change", appearance);
    void refreshThemes();
    void loadActiveTheme();
    host.deviceFonts().then(setFonts, () => undefined);
    panel.focus({ preventScroll: true });
    onCleanup(() => {
      observer.disconnect();
      system?.removeEventListener?.("change", appearance);
      previewing += 1;
      void loadActiveTheme();
      if (before instanceof HTMLElement && before.isConnected && (panel.contains(document.activeElement) || document.activeElement === document.body)) before.focus({ preventScroll: true });
    });
  });

  /** The picked setting of a part, in the shape its control takes. */
  const ofPart = createMemo(() => (section() === "parts" ? partSettings(part()).find((each) => each.token === picked()) : undefined));
  const chosenColor = () => {
    if (section() === "colors") return COLORS.find((color) => color.token === picked());
    const setting = ofPart();
    if (setting?.kind !== "color") return undefined;
    const line = setting.token.endsWith("border-color");
    return { token: setting.token, tip: setting.tip, shows: line ? "--border-subtle" : "--text-primary", seeThrough: line ? true as const : undefined };
  };
  const chosenSize = () => {
    if (section() === "shapes") return SIZES.find((each) => each.token === picked());
    const setting = ofPart();
    return setting?.kind === "size" ? { token: setting.token, tip: setting.tip, unit: "px" as const, min: setting.min, max: setting.max, step: 1, shows: "" } : undefined;
  };
  const chosenChoice = () => {
    if (section() === "shapes") return CHOICES.find((each) => each.token === picked());
    const setting = ofPart();
    return setting?.kind === "choice" ? setting : undefined;
  };
  const chosenFont = () => {
    if (section() === "fonts") return FONTS.find((font) => font.token === picked());
    const setting = ofPart();
    return setting?.kind === "font" ? { token: setting.token, tip: setting.tip, fallback: "system-ui, sans-serif" } : undefined;
  };
  const open = (next: Section) => { setSection(next); setPicked(null); };
  const pick = (token: string) => setPicked(picked() === token ? null : token);

  return (
    <section
      ref={panel}
      class="look-panel theme-editor"
      data-layer="overlay"
      role="dialog"
      aria-labelledby="theme-editor-title"
      tabIndex={-1}
      onKeyDown={(event) => {
        const mod = event.metaKey || event.ctrlKey;
        const typing = event.target instanceof HTMLInputElement && event.target.type !== "range";
        if (event.key === "Escape") closeThemeEditor();
        else if (mod && !typing && event.key.toLowerCase() === "z") void (event.shiftKey ? redo() : undo());
        else return;
        event.preventDefault();
        event.stopPropagation();
      }}
    >
      <h2 id="theme-editor-title" class="visually-hidden">Edit theme</h2>
      <div class="look-block">
        <Show
          when={theme()}
          fallback={<p class="look-note">{drawnTheme().id ? "This theme cannot be edited here." : "This is the plain look, which has no file. Make a theme to change it."}</p>}
        >
          {(now) => (
            <>
              <div class="look-row theme-name">
                <input
                  class="look-box look-wide"
                  aria-label="Name of the theme"
                  spellcheck={false}
                  disabled={locked()}
                  value={now().name}
                  onChange={(event) => {
                    const name = event.currentTarget.value.trim();
                    if (name) void save((before) => ({ ...before, name }));
                    else event.currentTarget.value = now().name;
                  }}
                />
              </div>
              <div class="look-cells" data-few="" role="group" aria-label="What to change">
                <For each={SECTIONS}>
                  {(each) => <IconButton tip={each.tip} icon={each.icon} on={section() === each.id} press={() => open(each.id)} />}
                </For>
              </div>
            </>
          )}
        </Show>
        <Show when={problem()}>{(words) => <p class="look-note" role="alert">{words()}</p>}</Show>

        <Show when={theme()}>
          <div class="look-drawer">
            <Switch>
              <Match when={section() === "colors"}>
                <div class="theme-swatches" role="group" aria-label="Colors">
                  <For each={COLORS}>
                    {(color) => (
                      <IconButton tip={color.tip} on={picked() === color.token} mark={value(color.token) !== undefined} press={() => pick(color.token)}>
                        <span class="theme-swatch" style={{ background: value(color.token) ?? `var(${color.shows})` }} />
                      </IconButton>
                    )}
                  </For>
                </div>
              </Match>
              <Match when={section() === "shapes"}>
                <div class="look-cells look-inner" role="group" aria-label="Shapes and spacing">
                  <For each={[...SIZES, ...CHOICES]}>
                    {(each) => <IconButton tip={each.tip} icon={SHAPE_ICONS[each.token]} on={picked() === each.token} mark={value(each.token) !== undefined} press={() => pick(each.token)} />}
                  </For>
                </div>
              </Match>
              <Match when={section() === "fonts"}>
                <div class="look-cells" data-few="" role="group" aria-label="Typefaces">
                  <For each={FONTS}>
                    {(font) => <IconButton tip={font.tip} icon={FONT_ICONS[font.token]} on={picked() === font.token} mark={value(font.token) !== undefined} press={() => pick(font.token)} />}
                  </For>
                </div>
              </Match>
              <Match when={section() === "parts"}>
                <div class="look-cells" data-few="" role="group" aria-label="Part of the window">
                  <For each={PART_NAMES}>
                    {(each) => <IconButton tip={each.tip} icon={PART_ICONS[each.part]} on={part() === each.part} press={() => { setPart(each.part); setPicked(null); }} />}
                  </For>
                </div>
                <div class="look-cells look-inner" role="group" aria-label="What to change on it">
                  <For each={partSettings(part())}>
                    {(each) => <IconButton tip={each.tip} icon={SETTING_ICONS[each.tip]} on={picked() === each.token} mark={value(each.token) !== undefined} press={() => pick(each.token)} />}
                  </For>
                </div>
              </Match>
              <Match when={section() === "background"}>
                <p class="look-note">{value("--backdrop-media") ?? "No picture or video is behind the window."}</p>
                <div class="theme-choices" role="group" aria-label="Live background">
                  <button type="button" disabled={locked()} onClick={() => void chooseBackdrop()}>Choose a file</button>
                  <Show when={value("--backdrop-media")}>
                    <button type="button" disabled={locked()} onClick={() => setValue("--backdrop-media", null)}>Remove</button>
                  </Show>
                </div>
                <Show when={value("--backdrop-media")}>
                  <NumberField
                    label="See-through spaces" unit="%" min={0} max={70} step={5}
                    value={Number.parseFloat(value("--backdrop-show") ?? String(BACKDROP_SHOW))}
                    own={value("--backdrop-show") !== undefined} disabled={locked()}
                    preview={(next) => previewValue("--backdrop-show", `${next}%`)}
                    commit={(next) => setValue("--backdrop-show", `${next}%`)}
                    clear={() => setValue("--backdrop-show", null)}
                  />
                </Show>
              </Match>
              <Match when={section() === "paints"}>
                <For each={PAINTS}>
                  {(paint) => (
                    <input
                      class="look-box look-wide theme-paint"
                      aria-label={paint.tip}
                      data-tip={paint.tip}
                      placeholder={paint.tip}
                      title={`For example: ${paint.example}`}
                      spellcheck={false}
                      disabled={locked()}
                      value={value(paint.token) ?? ""}
                      onChange={(event) => setValue(paint.token, event.currentTarget.value.trim() || null)}
                    />
                  )}
                </For>
              </Match>
            </Switch>

            <Show when={chosenColor()} keyed>
              {(color) => {
                const set = () => value(color.token);
                const parts = () => splitAlpha(set() ?? "");
                const shown = () => (set() ? parts().color : drawnColor(color.shows));
                const alpha = () => (set() ? parts().alpha : 100);
                return (
                  <>
                    <ColorField
                      label={color.tip} value={shown()} own={set() !== undefined} used={used()} disabled={locked()}
                      warning={currentThemeWarnings()[0]?.message}
                      preview={(next) => previewValue(color.token, joinAlpha(next, alpha()))}
                      commit={(next) => setValue(color.token, joinAlpha(next, alpha()))}
                      clear={() => setValue(color.token, null)}
                    />
                    <Show when={color.seeThrough}>
                      <NumberField
                        label="Opacity" unit="%" min={0} max={100} step={1} value={alpha()} own={alpha() < 100} disabled={locked()}
                        preview={(next) => previewValue(color.token, joinAlpha(shown(), next))}
                        commit={(next) => setValue(color.token, joinAlpha(shown(), next))}
                        clear={() => setValue(color.token, shown())}
                      />
                    </Show>
                  </>
                );
              }}
            </Show>
            <Show when={chosenSize()} keyed>
              {(each) => (
                <NumberField
                  label={each.tip} unit={each.unit} min={each.min} max={each.max} step={each.step}
                  value={size(each.token, each.shows)} own={value(each.token) !== undefined} disabled={locked()}
                  preview={(next) => previewValue(each.token, `${next}${each.unit}`)}
                  commit={(next) => setValue(each.token, `${next}${each.unit}`)}
                  clear={() => setValue(each.token, null)}
                />
              )}
            </Show>
            <Show when={chosenChoice()} keyed>
              {(each) => (
                <div class="theme-choices" role="group" aria-label={each.tip}>
                  <For each={each.choices}>
                    {(choice) => (
                      <button
                        type="button" aria-pressed={value(each.token) === choice} disabled={locked()}
                        onClick={() => setValue(each.token, value(each.token) === choice ? null : choice)}
                      >
                        {choice}
                      </button>
                    )}
                  </For>
                </div>
              )}
            </Show>
            <Show when={chosenFont()} keyed>
              {(font) => (
                <FontField
                  label={font.tip} value={firstFamily(value(font.token) ?? drawn(font.token))} own={value(font.token) !== undefined} fonts={fonts()} disabled={locked()}
                  pick={(family) => setValue(font.token, family === null ? null : `"${family}", ${font.fallback}`)}
                />
              )}
            </Show>
          </div>
        </Show>

        <div class="look-cells theme-steps" role="group" aria-label="Themes and steps">
          <IconButton tip="Undo" icon={UndoIcon} disabled={!past().length || locked()} press={() => void undo()} />
          <IconButton tip="Redo" icon={RedoIcon} disabled={!future().length || locked()} press={() => void redo()} />
          <IconButton
            tip={theme()?.dark ? "Use one set of colors in light and dark" : "Give dark its own colors"} icon={OwnDarkIcon}
            on={Boolean(theme()?.dark)} disabled={!theme() || locked()} press={() => void save((now) => withOwnDark(now, !now.dark))}
          />
          <IconButton tip="Switch light and dark" icon={DarkLightIcon} press={() => commandsForCurrentWorkspace().find((command) => command.id === "toggle-theme")?.run()} />
          <IconButton tip="New theme" icon={PlusIcon} disabled={locked()} press={() => void make(false)} />
          <IconButton tip="Copy this theme" icon={CopyIcon} disabled={!theme() || locked()} press={() => void make(true)} />
          <IconButton tip="Close" icon={CloseIcon} press={closeThemeEditor} />
        </div>
      </div>
    </section>
  );
}
