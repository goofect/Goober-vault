// The small part of the layout maker (W1b, docs/free-form-css.md section 4) that loads at
// startup: whether the sheet is open and the closed list of its actions. Every action is a
// registered command (section 3, rule 5); the sheet itself loads on demand.

import { createSignal } from "solid-js";

export interface LayoutMakerAction {
  id: string;
  title: string;
}

/** Every action the sheet offers. `layout.maker.open` is registered separately. */
export const LAYOUT_MAKER_ACTIONS: readonly LayoutMakerAction[] = [
  { id: "layout.maker.close", title: "Layout maker: close" },
  { id: "layout.maker.add_panel", title: "Layout maker: add a panel" },
  { id: "layout.maker.move_up", title: "Layout maker: move the selection up or left" },
  { id: "layout.maker.move_down", title: "Layout maker: move the selection down or right" },
  { id: "layout.maker.indent", title: "Layout maker: move the selection into the previous split" },
  { id: "layout.maker.outdent", title: "Layout maker: move the selection out of its split" },
  { id: "layout.maker.split_row", title: "Layout maker: split the tab group into a row" },
  { id: "layout.maker.split_column", title: "Layout maker: split the tab group into a column" },
  { id: "layout.maker.merge_previous", title: "Layout maker: merge the tab group into the previous one" },
  { id: "layout.maker.rename_panel", title: "Layout maker: rename the panel" },
  { id: "layout.maker.toggle_follow_focus", title: "Layout maker: toggle follow focus on the panel" },
  { id: "layout.maker.remove_panel", title: "Layout maker: remove the panel" },
  { id: "layout.maker.toggle_dock_left", title: "Layout maker: show or hide the left dock" },
  { id: "layout.maker.toggle_dock_right", title: "Layout maker: show or hide the right dock" },
  { id: "layout.maker.toggle_dock_bottom", title: "Layout maker: show or hide the bottom dock" },
  { id: "layout.maker.save_sizes", title: "Layout maker: save current sizes to the layout" },
  { id: "layout.maker.new_layout", title: "Layout maker: new layout from the current arrangement" },
  { id: "layout.maker.duplicate_layout", title: "Layout maker: duplicate the layout" },
  { id: "layout.maker.rename_layout", title: "Layout maker: rename the layout" },
  { id: "layout.maker.delete_layout", title: "Layout maker: delete the layout" },
  { id: "layout.maker.use_layout", title: "Layout maker: use this layout" },
  { id: "layout.maker.undo", title: "Layout maker: undo" },
  { id: "layout.maker.redo", title: "Layout maker: redo" },
  { id: "layout.maker.show_json", title: "Layout maker: edit the layout file as JSON" },
];

const [open, setOpen] = createSignal(false);

export const layoutMakerOpen = open;

export function openLayoutMaker() {
  if (open()) window.dispatchEvent(new CustomEvent("layout-maker:focus"));
  setOpen(true);
}

export function closeLayoutMaker() {
  setOpen(false);
}

/** Runs one action. With the sheet closed, any action opens it instead of acting blindly. */
export function runLayoutMakerAction(action: string) {
  if (action === "layout.maker.close") {
    closeLayoutMaker();
    return;
  }
  if (!open()) {
    setOpen(true);
    return;
  }
  window.dispatchEvent(new CustomEvent("layout-maker:action", { detail: { action } }));
}
