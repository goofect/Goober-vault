// @vitest-environment jsdom
import { expect, it } from "vitest";
import { commands } from "../../commands";
import defaultLayout from "./defaultLayout.json";

/** Where a command that no button or menu of the default layout names can be seen. */
const ELSEWHERE: Readonly<Record<string, readonly string[]>> = {
  "the bar over a note": ["note.back", "note.forward", "style.maker.open"],
  "the row of tabs": ["tab.next", "tab.previous", "tab.move_right", "tab.move_left"],
  "the head of the sidebar": ["search", "show-tags", "show-outline"],
  "the menu on a row of the file list": ["rename"],
  "the corner of a space": ["layout.style", "layout.fill", "layout.fold"],
  "the status bar": ["status.menu", "undo-rename", "undo-trash"],
  "Settings": [
    "toggle-theme", "toggle-density", "view.background.toggle", "view.icon_names.toggle", "guard.focus.toggle", "guard.motion.toggle",
    "css.free_form.toggle", "css.free_form.enable", "css.free_form.disable", "status.top", "status.bottom", "status.hide", "status.reset",
    "status.toggle.notes", "status.toggle.layout", "status.toggle.arrange", "status.toggle.position", "layout.edit_json",
    "relation.define", "mapping.coverage", "show-relations", "show-schemas",
  ],
  // The same step under an older name.
  "the Layout menu": ["side.left"],
  // They move the keyboard's focus, which a click does by itself.
  "nowhere, since they are for the keyboard": ["focus-files", "focus-note", "focus-next-part", "focus-previous-part"],
};

/** REQ-WRK-68. A new command fails this until it has a place in the default look. */
it("gives every command a place that can be seen", () => {
  const shown = new Set<string>();
  JSON.stringify(defaultLayout, (key, value) => (key === "command" && shown.add(value), value));
  const placed = [...shown, ...Object.values(ELSEWHERE).flat()];
  expect(commands.map(({ id }) => id).filter((id) => !placed.includes(id))).toEqual([]);
  // Nor does a place name a command that has gone.
  expect(placed.filter((id) => !commands.some((command) => command.id === id))).toEqual([]);
});
