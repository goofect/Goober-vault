// The menu a button of a layout opens (REQ-WRK-32). What is in it comes from the layout file; what
// each entry is called, its picture and its key come from the command registry.

import { commandListed, commands, commandsForCurrentWorkspace, keyLabelsForCommand, type Command } from "../../commands";
import type { LayoutButton, LayoutMenuList } from "../../host";
import { followLink, setState, state } from "../../state/vault";
import { commandIcons } from "../commands/commandIcons";
import { refreshExtensions } from "../extensions/registry";
import { justDismissedOn, openMenu, type MenuItem } from "../file-tree/ContextMenu";
import { refreshViews, viewList } from "../views/viewList";

/** What a list names now. An empty one says so, so that the place it has can be learned. */
function listed(list: LayoutMenuList, registry: readonly Command[]): MenuItem[] {
  if (list === "layouts") {
    const go = (id: string | null) => () => setState("activeLayoutId", id);
    return [
      { label: "Built-in", checked: state.activeLayoutId === null, run: go(null) },
      ...(state.layoutRegistry?.layouts ?? []).map(({ spec: { id, name } }) => ({ label: name || id, checked: state.activeLayoutId === id, run: go(id) })),
    ];
  }
  if (list === "views") {
    const views = viewList().map(({ id, name }) => ({ label: name, run: () => registry.find((command) => command.id === `view.open.${id}`)?.run() }));
    return views.length ? views : [{ label: "No saved views yet", disabled: true, run: () => undefined }];
  }
  return registry.filter(({ id }) => /^(ext|extension)\./.test(id)).map(({ title, run }) => ({ label: title, run }));
}

export function menuItems(entries: readonly LayoutButton[], before: () => void = () => undefined): MenuItem[] {
  const registry = commandsForCurrentWorkspace();
  return entries.flatMap((entry) => {
    const items: MenuItem[] = entry.list ? listed(entry.list, registry) : [one(entry, registry)];
    return items.map((item, index) => ({ ...item, separated: (index === 0 && entry.line) || undefined, run: () => { before(); item.run(); } }));
  });
}

function one(entry: LayoutButton, registry: readonly Command[]): MenuItem {
  if (entry.layout !== undefined) {
    const spec = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === entry.layout)?.spec;
    return {
      label: entry.label ?? spec?.name ?? entry.layout,
      checked: state.activeLayoutId === entry.layout,
      disabled: !spec,
      run: () => setState("activeLayoutId", entry.layout!),
    };
  }
  if (entry.note !== undefined) {
    return { label: entry.label ?? (entry.note || "No note chosen"), disabled: !entry.note, run: () => void followLink(entry.note!) };
  }
  const id = entry.command!;
  const command = registry.find((each) => each.id === id);
  return {
    // A read-only folder's registry leaves out what writes. Its name still shows, and cannot be used.
    label: entry.label ?? (command ?? commands.find((each) => each.id === id))?.title ?? id,
    icon: commandIcons[id],
    keys: keyLabelsForCommand(id, registry)[0],
    danger: id === "trash",
    disabled: !command || !commandListed(id),
    run: () => command!.run(),
  };
}

let opener: HTMLElement | null = null;

/** Opens the menu beside the button that was pressed: under it, or next to it when the button
 *  stands in a column. `before` runs ahead of whatever is chosen. */
export async function openLayoutMenu(button: HTMLElement, entries: readonly LayoutButton[], before?: () => void) {
  // A second press on the button closes its menu.
  if (button === opener && justDismissedOn(button)) return;
  opener = button;
  // The focus stays on what a command acts on, unless the keyboard is on the button itself.
  const focused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  if (entries.some((entry) => entry.list === "views")) await refreshViews();
  if (entries.some((entry) => entry.list === "extensions")) await refreshExtensions();
  const box = button.getBoundingClientRect();
  const around = button.closest('[data-part="buttons"]')?.getBoundingClientRect();
  const beside = around !== undefined && around.height > around.width;
  const late = box.left + box.width / 2 > window.innerWidth / 2;
  const x = beside ? (late ? box.left : box.right) : late ? box.right : box.left;
  openMenu(x, beside ? box.top : box.bottom, menuItems(entries, before), focused, late);
}
