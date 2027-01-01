// Other ways the window could look, to try with one press (REQ-WRK-70). Each is made from the
// person's own layout as it is now, so the app ships none (REQ-WRK-50). "More looks" has their other
// layouts and what can be done with this one.

import { createMemo, For, Show, type JSX } from "solid-js";
import type { LayoutDocument } from "../../host";
import { showsDark, toggleLightDark } from "../../state/appearance";
import { PlusIcon } from "../icons";
import { isSplit, mirrored, newItem, onlyWith, place, putBeside, readTree, settle, space, spacesOf, type Tree } from "./arrangeTree";

const THUMB = { w: 120, h: 76 };

/** The plan in small: where each space is, and nothing of what is in it. `other` turns its colors over: light where the app is dark. */
function Mini(props: { tree: Tree; w: number; h: number; other?: boolean }) {
  const placed = createMemo(() => place(settle(props.tree, props.w, props.h), props.w, props.h).spaces);
  const share = (part: number, whole: number) => `${100 * part / whole}%`;
  return (
    <span class="look-mini" data-other={props.other ? "" : undefined} aria-hidden="true">
      <For each={placed()}>
        {(part) => (
          <i
            data-main={part.w * part.h * 2 > props.w * props.h ? "" : undefined}
            style={{ left: share(part.x, props.w), top: share(part.y, props.h), width: share(part.w, props.w), height: share(part.h, props.h) }}
          />
        )}
      </For>
    </span>
  );
}

export interface Look { key: string; label: string; make: (tree: Tree) => Tree | null }

const holds = (tree: Tree, kind: string) => spacesOf(tree).some((part) => part.items.some((item) => item.panel.kind === kind));

/** What can be made from a layout. Each says nothing where it would change nothing. */
export const looksOf = (w: number, h: number): readonly Look[] => [
  { key: "mirrored", label: "Other way round", make: (tree) => isSplit(tree) && mirroring(tree) ? mirrored(tree) : null },
  { key: "note", label: "Just the note", make: (tree) => onlyWith(tree, (part) => part.items.some((item) => item.panel.kind === "editor")) },
  {
    key: "outline",
    label: "With outline",
    make: (tree) => holds(tree, "outline") ? null : putBeside(tree, space([newItem({ kind: "outline" })]), 260, null, "right", w, h),
  },
];
const mirroring = (tree: Tree): boolean => isSplit(tree) && (tree.dir === "row" || mirroring(tree.a) || mirroring(tree.b));

export function LooksTray(props: {
  /** The layout as it was when this opened. */
  tree: Tree;
  w: number;
  h: number;
  looks: readonly Look[];
  tried: string;
  attempt: (key: string) => void;
  all: boolean;
  showAll: (all: boolean) => void;
  layouts: readonly LayoutDocument[];
  editingId: string | null;
  readOnly: boolean;
  goTo: (id: string) => void;
  add: () => void;
  /** What can be done with the layout in use, under the list of them. */
  children: JSX.Element;
}) {
  const made = createMemo(() => props.looks.flatMap((look) => {
    const tree = look.make(props.tree);
    return tree ? [{ ...look, tree }] : [];
  }));
  const card = (label: string, pressed: boolean, press: () => void, tree: Tree, other = false) => (
    <button type="button" class="look-card" aria-pressed={pressed} onClick={press}>
      <Mini tree={tree} w={props.w} h={props.h} other={other} />
      <span>{label}</span>
    </button>
  );
  return (
    <div class="arrange-tray" role="dialog" aria-label="Looks" tabIndex={-1} data-all={props.all ? "" : undefined} onPointerDown={(event) => event.stopPropagation()}>
      <header>
        <h2>Try another look</h2>
        <button type="button" class="link-button" onClick={() => props.showAll(!props.all)}>{props.all ? "Fewer looks" : "More looks"}</button>
      </header>
      <div class="look-row-cards">
        {card("Yours now", props.tried === "", () => props.attempt(""), props.tree)}
        <For each={made()}>{(look) => card(look.label, props.tried === look.key, () => props.attempt(look.key), look.tree)}</For>
        {card(showsDark() ? "Light" : "Dark", false, toggleLightDark, props.tree, true)}
      </div>
      <Show when={props.all}>
        <section>
          <h3>Your layouts</h3>
          <div class="look-row-cards" role="group" aria-label="Layouts">
            <Show when={props.editingId === null}>
              {card("Built-in", true, () => undefined, props.tree)}
            </Show>
            <For each={props.layouts}>
              {(layout) => card(layout.spec.name || layout.spec.id, layout.spec.id === props.editingId, () => props.goTo(layout.spec.id),
                readTree(layout.raw, layout.spec.id, THUMB.w * 10, THUMB.h * 10))}
            </For>
            <button type="button" class="look-card" disabled={props.readOnly} onClick={() => props.add()}>
              <span class="look-mini look-new" aria-hidden="true"><PlusIcon /></span>
              <span>New layout</span>
            </button>
          </div>
        </section>
        {props.children}
      </Show>
    </div>
  );
}
