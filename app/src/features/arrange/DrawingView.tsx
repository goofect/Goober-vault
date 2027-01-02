// What a stroke would make, drawn over the window while the hand is down: the ink, the lines or the
// box it becomes, their sizes, the guides close by, and a word where it makes nothing (REQ-WRK-74).

import { For, Show } from "solid-js";
import type { PlacedLine } from "./arrangeTree";
import type { Drawn } from "./drawing";
import type { Guide } from "./guides";
import type { Tag } from "./sizesBeside";
import type { Point } from "./stroke";

const px = (value: number) => `${value}px`;
/** A stroke shorter than this has not said yet what it is. */
const SAYS = 48;

/** Whether the stroke is long enough to tell, and makes nothing. */
export const refused = (held: Drawn & { points: readonly Point[] }) => {
  if (held.next || held.over) return false;
  const [from, to] = [held.points[0], held.points[held.points.length - 1]];
  return held.rub !== undefined || held.points.length > 12 || Math.hypot(to[0] - from[0], to[1] - from[1]) >= SAYS;
};

export function DrawingView(props: { held: (Drawn & { points: readonly Point[] }) | null; lines: readonly PlacedLine[]; tags: readonly Tag[]; guides: readonly Guide[] }) {
  return (
    <>
      <For each={props.lines}>
        {(line) => (
          <div
            class="arrange-new"
            data-dir={line.split.dir}
            style={line.split.dir === "row"
              ? { left: px(line.x), top: px(line.y), height: px(line.length) }
              : { left: px(line.x), top: px(line.y), width: px(line.length) }}
          />
        )}
      </For>
      <For each={props.guides}>
        {(guide) => (
          <div
            class="arrange-guide"
            data-dir={guide.dir}
            aria-hidden="true"
            style={guide.dir === "row"
              ? { left: px(guide.at), top: px(guide.from), height: px(guide.to - guide.from) }
              : { left: px(guide.from), top: px(guide.at), width: px(guide.to - guide.from) }}
          ><Show when={guide.label}><span>{guide.label}</span></Show></div>
        )}
      </For>
      <Show when={props.held}>
        {(held) => {
          const end = () => held().points[held().points.length - 1];
          return (
            <>
              <Show when={held().box ?? held().over}>
                {(box) => <div class="arrange-box" data-over={held().over ? "" : undefined} style={{ left: px(box().x), top: px(box().y), width: px(box().w), height: px(box().h) }} />}
              </Show>
              <svg class="arrange-ink" data-refused={refused(held()) ? "" : undefined} aria-hidden="true">
                <polyline points={held().points.map(([x, y]) => `${Math.round(x)},${Math.round(y)}`).join(" ")} />
              </svg>
              <Show when={refused(held())}>
                <span class="arrange-tag" data-refused="" aria-hidden="true" style={{ left: px(end()[0] + 14), top: px(end()[1] - 30) }}>{held().rub ? "Can't rub this out" : "Too small here"}</span>
              </Show>
            </>
          );
        }}
      </Show>
      <For each={props.tags}>
        {(tag) => <span class="arrange-tag" aria-hidden="true" style={{ left: px(tag.x), top: px(tag.y), translate: tag.shift }}>{tag.text}</span>}
      </For>
    </>
  );
}
