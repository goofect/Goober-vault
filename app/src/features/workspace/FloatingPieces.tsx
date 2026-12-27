// The pieces of a layout that lie over the window (REQ-WRK-43). Each is a space that takes no room
// from the others, placed from the corner its file names and kept inside the window.

import { createEffect, createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";
import type { LayoutFloatingPlace } from "../../host";
import type { FloatingProjection, FloatingTab } from "./layoutProjection";

type PanelView = { element: HTMLElement; init: (options: { params: Record<string, unknown> }) => void; dispose: () => void };
export type FloatingFactory = (tab: { id: string; name: string }) => PanelView;

/** A distance from one side that never pushes the piece past the other. */
const inside = (distance: number, size: number) => `max(0px, min(${distance}px, 100% - ${size}px))`;

export function placeStyle(place: LayoutFloatingPlace): JSX.CSSProperties {
  const [vertical, horizontal] = place.anchor.split("-") as ["top" | "bottom", "left" | "right"];
  return {
    [horizontal]: inside(place.x, place.width),
    [vertical]: inside(place.y, place.height),
    width: `min(${place.width}px, 100%)`,
    height: `min(${place.height}px, 100%)`,
  };
}

function Content(props: { tab: FloatingTab; shown: boolean; create: FloatingFactory }) {
  let holder!: HTMLDivElement;
  onMount(() => {
    const view = props.create({ id: props.tab.id, name: props.tab.component });
    view.init({ params: props.tab.params });
    holder.append(view.element);
    onCleanup(() => view.dispose());
  });
  return <div data-part="floating-content" ref={holder} hidden={!props.shown} />;
}

function Piece(props: {
  piece: FloatingProjection;
  place: LayoutFloatingPlace | undefined;
  active: string;
  onTab: (panelId: string) => void;
  create: FloatingFactory;
}) {
  // A tab's panel is made when it is first brought to the front, and then kept.
  const [seen, setSeen] = createSignal<ReadonlySet<string>>(new Set());
  createEffect(() => {
    const id = props.active;
    setSeen((before) => before.has(id) ? before : new Set([...before, id]));
  });
  const activeTitle = () => props.piece.tabs.find((tab) => tab.id === props.active)?.title;
  return (
    <Show when={props.place}>{(place) => (
      <section
        data-floating
        data-part="space"
        data-space-id={props.piece.id}
        data-bare={place().bare ? "" : undefined}
        aria-label={activeTitle()}
        style={placeStyle(place())}
      >
        <Show when={props.piece.tabs.length > 1}>
          <div data-part="floating-tabs" role="tablist">
            <For each={props.piece.tabs}>{(tab) => (
              <button type="button" role="tab" aria-selected={tab.id === props.active} onClick={() => props.onTab(tab.id)}>{tab.title}</button>
            )}</For>
          </div>
        </Show>
        <For each={props.piece.tabs}>{(tab) => (
          <Show when={seen().has(tab.id)}><Content tab={tab} shown={tab.id === props.active} create={props.create} /></Show>
        )}</For>
      </section>
    )}</Show>
  );
}

export function FloatingPieces(props: {
  pieces: FloatingProjection[];
  place: (pieceId: string) => LayoutFloatingPlace | undefined;
  chosen: Readonly<Record<string, string>>;
  onTab: (pieceId: string, panelId: string) => void;
  create: FloatingFactory;
  away: boolean;
}) {
  return (
    <div data-part="floating-layer" data-layer="overlay" hidden={props.away}>
      <For each={props.pieces}>{(piece) => {
        const active = () => {
          const chosen = props.chosen[piece.id];
          return piece.tabs.some((tab) => tab.id === chosen) ? chosen : piece.active;
        };
        return <Piece piece={piece} place={props.place(piece.id)} active={active()} onTab={(panelId) => props.onTab(piece.id, panelId)} create={props.create} />;
      }}</For>
    </div>
  );
}
