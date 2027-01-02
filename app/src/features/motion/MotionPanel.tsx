// How a picked piece moves, in the Layout editor (REQ-WRK-71): a few motions to start from, and under
// "Adjust" what the chosen one does, said as a sentence whose words can be pressed and changed.

import { createSignal, For, onMount, Show, type JSX } from "solid-js";
import type { LayoutMotion, LayoutMotionChange, LayoutMotionPathShape, LayoutMotionStep } from "../../host";
import { Fold } from "../arrange/Fold";
import { ChevronRightIcon, PlusIcon, TrashIcon } from "../icons";
import { ColorField } from "../looks/ColorField";
import { OrnamentPiece } from "../workspace/Pieces";
import { DRAWN_LOOKS, sameMotion, WORD_LOOKS, type MotionLook } from "./looks";
import Moving from "./Moving";
import { KINDS, pace, uses, verb, WHEN, withChange, type Kind } from "./words";

interface Scale { label: string; min: number; max: number; step: number; unit?: string; rest: number }

const SCALES: Record<Exclude<keyof LayoutMotionChange, "color">, Scale> = {
  along: { label: "How far along", min: -200, max: 200, step: 5, unit: "% of the path", rest: 0 },
  x: { label: "Sideways", min: -200, max: 200, step: 1, unit: "px", rest: 0 },
  y: { label: "Up or down", min: -200, max: 200, step: 1, unit: "px", rest: 0 },
  across: { label: "Sideways", min: -200, max: 200, step: 5, unit: "% of its width", rest: 0 },
  down: { label: "Up or down", min: -200, max: 200, step: 5, unit: "% of its height", rest: 0 },
  turn: { label: "Like a wheel", min: -360, max: 360, step: 5, unit: "°", rest: 0 },
  turn_x: { label: "Like a page", min: -360, max: 360, step: 5, unit: "°", rest: 0 },
  turn_y: { label: "Like a door", min: -360, max: 360, step: 5, unit: "°", rest: 0 },
  size: { label: "Times its size", min: 0, max: 3, step: 0.05, rest: 1 },
  opacity: { label: "How much shows", min: 0, max: 1, step: 0.05, rest: 1 },
  blur: { label: "Blur", min: 0, max: 30, step: 1, unit: "px", rest: 0 },
  weight: { label: "Weight", min: 100, max: 900, step: 50, rest: 400 },
  slant: { label: "Lean", min: -40, max: 40, step: 1, unit: "°", rest: 0 },
  mark: { label: "How much is drawn", min: 0, max: 1, step: 0.05, rest: 1 },
  scramble: { label: "How many letters", min: 0, max: 1, step: 0.05, rest: 0 },
  count: { label: "Start at", min: 0, max: 1000, step: 1, rest: 0 },
};
const TIMES = {
  time: { label: "Each takes", min: 0.05, max: 6, step: 0.05, unit: "s", rest: 0.5 },
  gap: { label: "From one to the next", min: 0, max: 0.5, step: 0.01, unit: "s", rest: 0 },
  wait: { label: "Wait first", min: 0, max: 5, step: 0.1, unit: "s", rest: 0 },
  reach: { label: "Felt from", min: 20, max: 600, step: 10, unit: "px", rest: 120 },
} satisfies Partial<Record<keyof LayoutMotionStep, Scale>>;

/** A strip for the usual amounts and a box for an exact one. */
function Amount(props: { scale: Scale; value: number; set: (value: number) => void }) {
  const named = () => props.scale.unit ? `${props.scale.label}, in ${props.scale.unit}` : props.scale.label;
  const commit = (event: { currentTarget: HTMLInputElement }) => {
    const value = event.currentTarget.valueAsNumber;
    if (Number.isFinite(value)) props.set(value);
    else event.currentTarget.value = String(props.value);
  };
  return (
    <label class="motion-amount">
      <span>{props.scale.label}</span>
      <input type="range" aria-label={props.scale.label} min={props.scale.min} max={props.scale.max} step={props.scale.step} value={props.value} onChange={commit} />
      <input type="number" aria-label={named()} title={named()} step="any" value={props.value} onChange={commit} />
    </label>
  );
}

function Choice<Value extends string>(props: { label: string; value: Value; of: readonly (readonly [Value, string])[]; set: (value: Value) => void }) {
  return (
    <label class="motion-amount">
      <span>{props.label}</span>
      <select onChange={(event) => props.set(event.currentTarget.value as Value)}>
        <For each={props.of}>{([value, says]) => <option value={value} selected={props.value === value}>{says}</option>}</For>
      </select>
    </label>
  );
}

const PARTS = [["whole", "it", "As one"], ["lines", "its lines", "Line by line"], ["words", "its words", "Word by word"], ["letters", "its letters", "Letter by letter"]] as const;

type Open = { step: number; part: "when" | "parts" | "pace" | "more" | Kind } | null;

export function MotionPanel(props: {
  /** What the piece has now, if it can be changed here. */
  motion: LayoutMotion | null;
  /** Whether the piece is made of words. */
  words: boolean;
  change: (motion: LayoutMotion | null) => void;
  /** Plays it once more. */
  again: () => void;
  byKey: boolean;
  style: JSX.CSSProperties;
}) {
  let panel!: HTMLDivElement;
  const [adjusting, setAdjusting] = createSignal(false);
  const [open, setOpen] = createSignal<Open>(null);
  const looks = () => props.words ? WORD_LOOKS : DRAWN_LOOKS;
  const chosen = () => looks().find((look) => sameMotion(look.motion, props.motion));
  const steps = () => props.motion?.steps ?? [];
  const many = () => props.words && (props.motion?.parts ?? "whole") !== "whole";
  const edit = (change: Partial<LayoutMotion>) => {
    const next = Object.fromEntries(Object.entries({ ...props.motion, ...change }).filter(([, value]) => value !== undefined)) as unknown as LayoutMotion;
    props.change(next.steps.length || next.swap || next.mark || next.path ? next : null);
  };
  const setStep = (at: number, next: LayoutMotionStep | null) => {
    const mine = next && Object.keys(next.change).length ? next : null;
    if (!mine) setOpen(null);
    edit({ steps: steps().flatMap((step, index) => index !== at ? [step] : mine ? [mine] : []) });
  };
  onMount(() => { if (props.byKey) panel.querySelector<HTMLElement>("button[aria-pressed='true'], button")?.focus({ preventScroll: true }); });

  const shape = () => <OrnamentPiece ornament="sparkle" />;
  const card = (look: MotionLook | null) => {
    const [turn, setTurn] = createSignal(1);
    const again = () => setTurn((now) => now + 1);
    return (
      <button type="button" class="look-card" aria-pressed={look ? chosen() === look : !props.motion} onPointerEnter={again} onFocus={(event) => { if (event.currentTarget.matches(":focus-visible")) again(); }} onClick={() => props.change(look?.motion ?? null)}>
        <span class="piece-preview motion-preview" aria-hidden="true">
          <Show when={look} fallback={props.words ? <span>Alpha</span> : <span class="motion-shape">{shape()}</span>}>
            {(shown) => (
              <Show when={turn()} keyed>
                {(_turn) => props.words
                  ? <Moving motion={shown().motion} text="Alpha" />
                  : <span class="motion-shape"><Moving motion={shown().motion} draw={shape} /></span>}
              </Show>
            )}
          </Show>
        </span>
        <span>{look?.label ?? "None"}</span>
      </button>
    );
  };

  const chip = (step: number, part: NonNullable<Open>["part"], says: () => string) => (
    <button
      type="button"
      class="motion-chip"
      aria-expanded={open()?.step === step && open()?.part === part}
      onClick={() => setOpen((now) => now?.step === step && now.part === part ? null : { step, part })}
    >{says()}</button>
  );
  const row = (says: string, pressed: () => boolean, press: () => void) => (
    <button type="button" class="arrange-row" aria-pressed={pressed()} onClick={press}>{says}</button>
  );
  const kindsOf = (step: LayoutMotionStep) => KINDS.filter(({ kind }) => uses(step.change, kind));
  /** On a path, and going round it: a path that nothing moves on is easily taken for one that does not work. */
  const setPath = (shape: LayoutMotionPathShape | "none") => {
    const had = props.motion?.path;
    if (shape === "none") {
      edit({ path: undefined, steps: steps().map((step) => withChange(step, "along", null)).filter((step) => Object.keys(step.change).length) });
      return;
    }
    const line = shape === "row" || shape === "column";
    edit({
      path: { ...(had ?? { copies: props.words && !line ? 1 : 6, ...(line ? { gap: 32 } : {}) }), shape },
      steps: had ? steps() : [...steps(), { on: "always", change: { along: 100 }, play: "loop", time: 12 }],
    });
  };
  const between = (index: number, all: number) => index === 0 ? " " : index === all - 1 ? " and " : ", ";

  const kindEditor = (at: number, step: LayoutMotionStep, kind: Kind) => {
    const { keys, label } = KINDS.find((each) => each.kind === kind)!;
    // A side that is set as a share of the part is changed as one.
    const shown = keys.filter((key) => step.change[key] !== undefined
      || (kind === "turn") || (key === "x" && step.change.across === undefined) || (key === "y" && step.change.down === undefined));
    const set = (key: keyof LayoutMotionChange, value: number | string) => {
      const change = { ...step.change, [key]: value };
      // A side at rest is left out, as long as something is left.
      if (keys.length > 1 && value === 0 && keys.some((other) => other !== key && change[other])) delete change[key];
      setStep(at, { ...step, change });
    };
    return (
      <>
        <For each={shown}>
          {(key) => key === "color" ? (
            <ColorField label="Color" value={step.change.color!} own={false} used={[]} disabled={false} preview={() => undefined} commit={(color) => set("color", color)} clear={() => undefined} />
          ) : <Amount scale={SCALES[key]} value={step.change[key] ?? SCALES[key].rest} set={(value) => set(key, value)} />}
        </For>
        <button type="button" class="arrange-row arrange-danger" onClick={() => { setOpen(null); setStep(at, withChange(step, kind, null)); }}>
          <TrashIcon aria-hidden="true" /><span>{`Take out "${label.toLowerCase()}"`}</span>
        </button>
      </>
    );
  };
  const paceEditor = (at: number, step: LayoutMotionStep) => {
    const amount = (key: keyof typeof TIMES) => <Amount scale={TIMES[key]} value={step[key] ?? TIMES[key].rest} set={(value) => setStep(at, { ...step, [key]: value })} />;
    const timed = step.on === "show" || step.on === "hover" || step.on === "always";
    return (
      <>
        <Show when={step.on === "near"}>{amount("reach")}</Show>
        <Show when={timed}>{amount("time")}</Show>
        <Show when={many() && step.on !== "near"}>
          {amount("gap")}
          <Choice label="Starting with" value={step.order ?? "first"} of={[["first", "The first"], ["last", "The last"], ["center", "The middle"], ["random", "Any of them"]]} set={(order) => setStep(at, { ...step, order })} />
        </Show>
        <Show when={step.on === "always"}>
          <Choice label="Over and over" value={step.play ?? "back"} of={[["back", "There and back"], ["loop", "From the start"], ["wander", "Never the same way"]]} set={(play) => setStep(at, { ...step, play })} />
        </Show>
        <Show when={step.on === "show" || step.on === "hover"}>
          <Choice label="Speed" value={step.ease ?? "out"} of={[["out", "Slows down at the end"], ["in", "Speeds up"], ["in_out", "Gentle at both ends"], ["linear", "Even"], ["spring", "Springs"]]} set={(ease) => setStep(at, { ...step, ease })} />
        </Show>
        <Show when={step.on === "show" || step.on === "hover"}>{amount("wait")}</Show>
      </>
    );
  };
  const paceWord = (step: LayoutMotionStep) => step.on === "near" ? `within ${step.reach ?? TIMES.reach.rest} px`
    : step.on === "scroll" ? (step.gap ? "one after another" : "together") : pace(step);

  const sentence = (at: number) => {
    const step = () => steps()[at]!;
    const kinds = () => kindsOf(step());
    const isOpen = (part: string) => open()?.step === at && open()?.part === part;
    return (
      <div class="motion-step">
        <p class="motion-says">
          {chip(at, "when", () => WHEN.find(({ on }) => on === step().on)?.says ?? "")}{", "}
          <Show when={props.words} fallback="it">{chip(at, "parts", () => PARTS.find(([value]) => value === (props.motion?.parts ?? "whole"))?.[1] ?? "")}</Show>
          <For each={kinds()}>
            {({ kind }, index) => <>{between(index(), kinds().length)}{chip(at, kind, () => verb(step(), kind, many()))}</>}
          </For>
          <Show when={step().on !== "pointer" && (step().on !== "scroll" || many())}>{", "}{chip(at, "pace", () => paceWord(step()))}</Show>
          {". "}
          <button type="button" class="motion-chip" aria-label="Change something else too" aria-expanded={isOpen("more")} onClick={() => setOpen(isOpen("more") ? null : { step: at, part: "more" })}><PlusIcon aria-hidden="true" /></button>
        </p>
        <Show when={open()?.step === at && open()?.part} keyed>
          {(part) => (
            <div class="motion-edit">
              <Show when={part === "when"}>
                <For each={WHEN}>{({ on, says }) => row(says, () => step().on === on, () => setStep(at, { ...step(), on }))}</For>
                <button type="button" class="arrange-row arrange-danger" onClick={() => { setOpen(null); setStep(at, null); }}><TrashIcon aria-hidden="true" /><span>Take this out</span></button>
              </Show>
              <Show when={part === "parts"}>
                <For each={PARTS}>{([value, , says]) => row(says, () => (props.motion?.parts ?? "whole") === value, () => edit({ parts: value === "whole" ? undefined : value }))}</For>
              </Show>
              <Show when={part === "pace"}>{paceEditor(at, step())}</Show>
              <Show when={part === "more"}>
                <For each={KINDS.filter(({ kind, words, path }) => !uses(step().change, kind) && (props.words || !words) && (!path || props.motion?.path))}>
                  {({ kind, label, start }) => row(label, () => false, () => {
                    if (kind === "mark" && !props.motion?.mark) edit({ mark: { place: "under", ...(step().on === "show" ? {} : { hidden: true }) }, steps: steps().map((each, index) => index === at ? withChange(each, kind, start(each.on)) : each) });
                    else setStep(at, withChange(step(), kind, start(step().on)));
                    setOpen({ step: at, part: kind });
                  })}
                </For>
              </Show>
              <Show when={KINDS.some(({ kind }) => kind === part) && uses(step().change, part as Kind)}>{kindEditor(at, step(), part as Kind)}</Show>
            </div>
          )}
        </Show>
      </div>
    );
  };

  return (
    <div ref={panel} class="arrange-tray arrange-motion" role="dialog" aria-label="Motion" tabIndex={-1} style={props.style} onPointerDown={(event) => event.stopPropagation()}>
      <Show when={adjusting() && props.motion} fallback={
        <>
          <header>
            <h2>How should it appear?</h2>
            <Show when={props.motion}><button type="button" class="link-button" onClick={() => { setOpen(null); setAdjusting(true); }}>Adjust</button></Show>
          </header>
          <div class="look-row-cards">{card(null)}<For each={looks()}>{card}</For></div>
        </>
      }>
        {(motion) => (
          <>
            <header>
              <button type="button" class="motion-back" aria-label="Back to the motions" onClick={() => setAdjusting(false)}><ChevronRightIcon class="icon" aria-hidden="true" /></button>
              <h2>{chosen()?.label ?? "Your own motion"}</h2>
              <button type="button" class="link-button" onClick={() => props.again()}>Play again</button>
            </header>
            <For each={steps().map((_, index) => index)}>{sentence}</For>
            <button type="button" class="arrange-row" onClick={() => { edit({ steps: [...steps(), { on: "hover", change: { y: -4 } }] }); setOpen({ step: steps().length - 1, part: "when" }); }}><PlusIcon aria-hidden="true" /><span>Add another motion</span></button>
            <Fold label="More">
              <Choice label="On a path" value={motion().path?.shape ?? "none"} of={[["none", "No"], ["row", "In a row"], ["column", "In a column"], ["circle", "Round a circle"], ["arch", "Over an arch"], ["wave", "Along a wave"], ["box", "Round a box"]]} set={setPath} />
              <Show when={motion().path}>
                {(path) => (
                  <>
                    <Amount scale={{ label: "How many", min: 1, max: 40, step: 1, rest: 1 }} value={path().copies ?? 1} set={(copies) => edit({ path: { ...path(), copies: Math.max(1, Math.min(60, Math.round(copies))) } })} />
                    <Amount scale={{ label: "Room between", min: 0, max: 200, step: 1, unit: "px", rest: 0 }} value={path().gap ?? 0} set={(gap) => edit({ path: { ...path(), gap: Math.max(0, gap) } })} />
                    <label class="arrange-check"><input type="checkbox" checked={path().upright ?? false} onChange={(event) => { const { upright: _was, ...rest } = path(); edit({ path: event.currentTarget.checked ? { ...rest, upright: true } : rest }); }} /><span>Keep each upright</span></label>
                  </>
                )}
              </Show>
              <Show when={props.words}>
                <label class="arrange-check"><input type="checkbox" checked={motion().cut ?? false} onChange={(event) => edit({ cut: event.currentTarget.checked || undefined })} /><span>Show each part only in its own place</span></label>
                <label class="arrange-check"><input type="checkbox" checked={motion().caret ?? false} onChange={(event) => edit({ caret: event.currentTarget.checked || undefined })} /><span>A blinking bar, as where you type</span></label>
                <Choice label="Mark" value={motion().mark?.place ?? "none"} of={[["none", "None"], ["under", "A line under the words"], ["behind", "A color behind the words"]]} set={(place) => edit({ mark: place === "none" ? undefined : { ...motion().mark, place } })} />
                <label class="arrange-field">
                  <span>Other words to swap in, one a line</span>
                  <textarea rows={2} value={motion().swap?.words.join("\n") ?? ""} onChange={(event) => {
                    const words = event.currentTarget.value.split("\n").map((each) => each.trim()).filter(Boolean);
                    edit({ swap: words.length ? { every: 3, ...motion().swap, words } : undefined });
                  }} />
                </label>
                <Show when={motion().swap}>
                  {(swap) => (
                    <>
                      <label class="arrange-check"><input type="checkbox" checked={swap().every === undefined} onChange={(event) => edit({ swap: event.currentTarget.checked ? { words: swap().words } : { words: swap().words, every: 3 } })} /><span>Only while the pointer is on it</span></label>
                      <Show when={swap().every !== undefined}><Amount scale={{ label: "Each stays", min: 0.5, max: 20, step: 0.5, unit: "s", rest: 3 }} value={swap().every!} set={(every) => edit({ swap: { ...swap(), every } })} /></Show>
                    </>
                  )}
                </Show>
              </Show>
            </Fold>
          </>
        )}
      </Show>
    </div>
  );
}
