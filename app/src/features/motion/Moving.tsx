// A piece of a layout that moves (REQ-WRK-71). A text is drawn in its parts, hidden from a screen
// reader, which is given the text whole. Each part has a place that stays and a body that moves in it.
// While things are to hold still, the same is drawn at rest. Loaded on demand.

import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import { render } from "solid-js/web";
import type { LayoutMotion } from "../../host";
import { createStill } from "../../state/still";
import { lookOf, markOf, sum, wordsOf } from "./drawn";
import { live, MOVING } from "./live";
import { feel, pointerAt, rest, scrolledBy, wake } from "./senses";
import { pathOf, starts, type Path } from "./path";
import { partsOf, split } from "./split";
import { runner, type Sense } from "./timing";
import "./motion.css";

/** Seconds that a letter which is not the right one yet stays. */
const BEAT = 0.05;
/** So many of the words that leave are still drawn when others come quickly. */
const MOST = 3;

interface Shown { key: number; text: string; left: boolean }

export interface MovingProps {
  motion: LayoutMotion;
  /** What it says. A piece without words gives `draw`. */
  text?: string;
  draw?: () => JSX.Element;
}

export default function Moving(props: MovingProps) {
  let host!: HTMLSpanElement;
  const still = createStill();
  const [over, setOver] = createSignal(false);
  const [seen, setSeen] = createSignal(typeof IntersectionObserver === "undefined");
  const steps = createMemo(() => still() ? [] : props.motion.steps);
  const comes = () => steps().some((step) => step.on === "show");
  const words = () => [props.text ?? "", ...(still() ? [] : props.motion.swap?.words ?? [])];
  const [at, setAt] = createSignal(0);
  const [shown, setShown] = createSignal<readonly Shown[]>([{ key: 0, text: props.text ?? "", left: false }]);
  const ticks = new Set<() => void>();
  const stir = () => ticks.forEach((tick) => tick());

  onMount(() => {
    live.set(host, (into) => render(() => <Moving {...props} />, into));
    const stop = feel(() => {
      const spot = pointerAt();
      // Words are as wide as they are, so the whole piece counts.
      const box = (props.draw ? host : host.parentElement ?? host).getBoundingClientRect();
      setOver(spot !== null && spot[0] >= box.left && spot[0] <= box.right && spot[1] >= box.top && spot[1] <= box.bottom);
      if (steps().some(({ on }) => on !== "show" && on !== "always")) stir();
    });
    const observer = typeof IntersectionObserver === "undefined" ? null
      : new IntersectionObserver((entries) => { setSeen(entries.at(-1)!.isIntersecting); stir(); });
    observer?.observe(host);
    onCleanup(() => { stop(); observer?.disconnect(); });
  });

  // Other words take the place of these: after a while, or while the pointer is here.
  createEffect(() => {
    const { swap } = props.motion;
    if (!swap || still()) { setAt(0); return; }
    if (swap.every === undefined) { setAt(over() ? 1 : 0); return; }
    if (!seen()) return;
    const timer = setInterval(() => { if (!document.hidden) setAt((now) => now + 1); }, swap.every * 1000);
    onCleanup(() => clearInterval(timer));
  });
  createEffect(on([at, words], ([now, all]) => {
    const text = all[now % all.length]!;
    setShown((before) => {
      const latest = before.at(-1)!;
      if (latest.text === text && !(all.length > 1 && latest.left)) return before;
      const next = { key: latest.key + 1, text, left: false };
      return comes() ? [...before.map((each) => ({ ...each, left: true })), next].slice(-MOST) : [next];
    });
  }, { defer: true }));

  /** One set of words on its way in, at rest or on its way out. */
  const Words = (own: { text: string; left: () => boolean; gone: () => void }) => {
    const copies = Array.from({ length: props.motion.path?.copies ?? 1 }, (_, index) => index);
    // On a path a space is a part too, since each part is as far along as those before it are wide.
    const runs = copies.flatMap(() => split(own.text, props.draw ? "whole" : props.motion.parts))
      .map((run) => props.motion.path && "space" in run ? { parts: [" "] } : run);
    const texts = props.draw ? copies.map(() => "") : partsOf(runs);
    const bodies: HTMLElement[] = [];
    const said: HTMLElement[] = [];
    let layer!: HTMLSpanElement;
    let running: { step: LayoutMotion["steps"][number]; runner: ReturnType<typeof runner> }[] = [];
    let since = 0;
    let leaving = 0;
    let weight = 400;
    /** The middle of each part from the corner of the piece, until the piece has another size. */
    let middles: (readonly [number, number])[] | null = null;
    const before: string[] = [];
    /** The path and where on it each part starts, until the piece has another size. */
    let way: { path: Path; from: number[] } | null = null;
    const layWay = () => {
      const { shape, gap = 0 } = props.motion.path!;
      const places = bodies.map((body) => body.parentElement!);
      const widths = places.map((place) => shape === "column" ? place.offsetHeight : place.offsetWidth);
      const across = Math.max(0, ...places.map((place) => shape === "column" ? place.offsetWidth : place.offsetHeight));
      const line = shape === "row" || shape === "column";
      const whole = props.draw !== undefined || (props.motion.parts ?? "whole") === "whole";
      const widest = Math.max(0, ...widths);
      const room = shape === "column" ? layer.clientHeight : layer.clientWidth;
      const least = Math.max(widths.reduce((sum, width) => sum + width + gap, 0), room + widest);
      // Round a shape, the parts stay inside the piece.
      const inset = line ? 0 : whole && copies.length > 1 ? Math.max(across, widest) : across;
      const path = pathOf(shape, Math.max(1, layer.clientWidth - inset), Math.max(1, layer.clientHeight - inset), least);
      return { path, from: starts(widths, shape, path.length, gap, whole) };
    };

    const sense = (): Sense => {
      const spot = pointerAt();
      const box = spot && running.some(({ step }) => step.on === "near") ? host.getBoundingClientRect() : null;
      if (box) {
        middles ??= bodies.map((body) => {
          const part = body.parentElement!.getBoundingClientRect();
          return [part.left + part.width / 2 - box.left, part.top + part.height / 2 - box.top] as const;
        });
      }
      return {
        since,
        leaving: own.left() ? leaving : null,
        over: over(),
        away: (part) => spot && box && middles ? Math.hypot(spot[0] - box.left - middles[part]![0], spot[1] - box.top - middles[part]![1]) : Infinity,
        pointer: spot ? [spot[0] / innerWidth * 2 - 1, spot[1] / innerHeight * 2 - 1] : [0, 0],
        scrolled: scrolledBy(),
      };
    };
    const paint = () => {
      let caret = -1;
      if (props.motion.path) {
        way ??= layWay();
        const { path, from } = way;
        const straight = props.motion.path.upright || props.motion.path.shape === "row" || props.motion.path.shape === "column";
        bodies.forEach((body, part) => {
          const { x, y, turn } = path.at(from[part]! + sum(running, part, "along") / 100 * path.length);
          body.parentElement!.style.transform = `translate(-50%, -50%) translate(${x.toFixed(2)}px, ${y.toFixed(2)}px)${straight ? "" : ` rotate(${turn.toFixed(2)}deg)`}`;
        });
        middles = null;
      }
      bodies.forEach((body, part) => {
        const look = lookOf(running, part, weight);
        const style = Object.entries(look).map(([name, value]) => `${name}:${value}`).join(";");
        const text = wordsOf(running, part, texts[part]!, Math.floor(since / BEAT));
        if (Number(look.opacity ?? 1) > 0.5) caret = part;
        if (before[part] !== `${style}|${text}`) {
          before[part] = `${style}|${text}`;
          body.style.cssText = style;
          if (!props.draw && said[part]!.textContent !== text) said[part]!.textContent = text;
        }
      });
      if (props.motion.caret && !still()) {
        bodies.forEach((body, part) => body.parentElement!.toggleAttribute("data-caret", part === Math.max(0, caret)));
        layer.toggleAttribute("data-caret-first", caret < 0);
      }
      if (props.motion.mark) layer.style.setProperty("--drawn", String(markOf(running, props.motion.mark.hidden ?? false)));
    };
    const tick = (passed: number) => {
      if (!seen() && !own.left()) return false;
      const felt = sense();
      const busy = running.map((each) => each.runner.tick(felt, passed)).some(Boolean);
      paint();
      since += passed;
      if (own.left()) {
        leaving += passed;
        if (leaving >= Math.max(0, ...running.map((each) => each.runner.leaves))) own.gone();
        return true;
      }
      return busy;
    };
    const start = () => wake(tick);
    onMount(() => {
      weight = Number(getComputedStyle(host).fontWeight) || 400;
      createEffect(() => {
        running = steps().map((step) => ({ step, runner: runner(step, bodies.length) }));
        before.length = 0;
        paint();
        start();
      });
      createEffect(() => { if (own.left() || over() || seen()) start(); });
      ticks.add(start);
      const measured = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => { middles = null; way = null; start(); });
      measured?.observe(host);
      onCleanup(() => { ticks.delete(start); rest(tick); measured?.disconnect(); });
    });
    const place = (content: JSX.Element) => <span class="moving-place"><span class="moving-body" ref={(body) => bodies.push(body)}>{content}</span></span>;
    return (
      <span ref={layer} class="moving-words" data-by={props.draw ? "whole" : props.motion.parts ?? "whole"} data-cut={props.motion.cut ? "" : undefined} data-mark={props.motion.mark?.place} style={{ "--mark": props.motion.mark?.color }}>
        <Show when={!props.draw} fallback={<For each={copies}>{() => place(props.draw!())}</For>}>
          <span>
            <For each={runs}>
              {(run) => "space" in run ? run.space : (
                <span class="moving-run"><For each={run.parts}>{(part) => place(<span ref={(text) => said.push(text)}>{part}</span>)}</For></span>
              )}
            </For>
          </span>
        </Show>
      </span>
    );
  };

  return (
    <span ref={host} class="moving" {...{ [MOVING]: "" }} data-drawn={props.draw ? "" : undefined} data-path={props.motion.path?.shape}>
      <Show when={!props.draw}><span class="moving-said">{props.text}</span></Show>
      <span class="moving-all" aria-hidden={props.draw ? undefined : "true"}>
        <For each={shown().map((each) => each.key)}>
          {(key) => {
            const first = shown().find((each) => each.key === key)!;
            return (
              <Words
                text={first.text}
                left={() => shown().find((each) => each.key === key)?.left ?? true}
                gone={() => setShown((all) => all.length > 1 ? all.filter((each) => each.key !== key) : all)}
              />
            );
          }}
        </For>
      </span>
    </span>
  );
}
