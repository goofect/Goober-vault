// The commands that turn something on and off, each with a word for what it turns and whether that is
// on now, so that a layout can show one as a switch (REQ-WRK-73).

import { showsCompact, showsDark } from "../../state/appearance";
import { paused } from "../theme/backdropMotion";
import { sideShown } from "./filledSpace";
import { activeLayout } from "./layoutSetting";

export interface CommandState { name: string; on: () => boolean }

export const COMMAND_STATES: Readonly<Record<string, CommandState>> = {
  "toggle-theme": { name: "Dark", on: showsDark },
  "toggle-density": { name: "Compact", on: showsCompact },
  "side.left": { name: "Left side", on: () => sideShown().left === true },
  "side.right": { name: "Right side", on: () => sideShown().right === true },
  "side.bottom": { name: "Bottom", on: () => sideShown().bottom === true },
  "layout.note_bar": { name: "Bar over notes", on: () => !activeLayout()?.spec.note_bar_hidden },
  "view.background.toggle": { name: "Live background", on: () => !paused() },
};
