// The bar at the bottom of the Layout editor: what it can do, in a few words, and one line over it that
// says what to do next or what was just done.

import { Show } from "solid-js";
import { DrawIcon, LooksIcon, PiecesIcon, PlusIcon, RedoIcon, UndoIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { closeArrange, LAYOUT_EDITOR } from "./arrangeState";

export function EditorBar(props: {
  hint: string;
  /** A tray lies where the line would be. Screen readers still get it. */
  quiet: boolean;
  /** Brings back the layout that was just deleted. */
  bringBack?: () => void;
  canEdit: boolean;
  tray: "add" | "looks" | null;
  toggleTray: (tray: "add" | "looks") => void;
  drawing: boolean;
  draw: () => void;
  /** The list of pieces over the window, while there are any. */
  list?: { open: boolean; toggle: () => void };
  /** Each is absent while there is nothing for it to do. */
  undo?: () => void;
  redo?: () => void;
  putBack?: () => void;
}) {
  return (
    <div class="arrange-foot">
      <p class="arrange-hint" data-quiet={props.hint === "" || props.quiet ? "" : undefined}>
        <span role="status">{props.hint}</span>
        <Show when={props.bringBack}>{(bringBack) => <button type="button" class="link-button" onClick={() => bringBack()()}>Bring it back</button>}</Show>
      </p>
      <div class="arrange-bar" role="toolbar" aria-label={`${LAYOUT_EDITOR} tools`}>
        <button type="button" data-add-button="" aria-pressed={props.tray === "add"} disabled={!props.canEdit} onClick={() => props.toggleTray("add")}><PlusIcon aria-hidden="true" />Add</button>
        <button type="button" data-looks-button="" aria-pressed={props.tray === "looks"} onClick={() => props.toggleTray("looks")}><LooksIcon aria-hidden="true" />Looks</button>
        <button type="button" data-draw-button aria-pressed={props.drawing} disabled={!props.canEdit} onClick={() => props.draw()}><DrawIcon aria-hidden="true" />Draw</button>
        <i />
        <Show when={props.list}>
          {(list) => <IconButton label="List of pieces" icon={PiecesIcon} data-pieces-button="" pressed={list().open} press={() => list().toggle()} />}
        </Show>
        <IconButton label="Undo" icon={UndoIcon} disabled={!props.undo} press={() => props.undo?.()} />
        <Show when={props.redo}>{(redo) => <IconButton label="Redo" icon={RedoIcon} press={() => redo()()} />}</Show>
        <button type="button" disabled={!props.putBack} data-tip="The window as it was when you opened this" onClick={() => props.putBack?.()}>Put it back</button>
        <button type="button" class="arrange-done" onClick={closeArrange}>Done</button>
      </div>
    </div>
  );
}
