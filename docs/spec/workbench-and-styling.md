# Workbench and styling

How the `WRK` rules of [the rulebook](../implementation-roadmap.md#wrk-workbench-and-styling) behave. There are no workspace modes.

## Layouts

`.notes-app/layouts/<id>.json` declares panes, splits, tabs, and docks over the panel kinds `editor`, `file_tree`, `record`, `list`, `table`, `board`, `tree`, `diagnostics`, `canvas`, `search`, `tags`, `outline`, and `links` (`REQ-WRK-03`).

| Panel | Carries |
| --- | --- |
| `file_tree`, `diagnostics`, `search`, `tags`, `outline`, `links` | Neither `source` nor `scope` |
| `editor`, `record` | Neither; they follow a session |
| `list`, `table`, `board`, `tree` | `source`; a following `tree` defaults to `{ "focus": true }` |
| `canvas` | `view`, a saved view ID |

A `canvas` panel shows a saved view whose file says `"kind": "graph"`. There is no `graph` panel kind.

Layouts are edited in the layout maker. Its "Edit as JSON" button, also the `layout.maker.show_json` command, opens the JSON editor. Interface text says "relation", "type" and "property" (`REQ-WRK-25`).

The `diagnostics` panel is the Problems panel. **All** lists vault diagnostics, identity reviews, conflicts and theme warnings together; **Conflicts**, **Reviews** and **Theme** show one of those three. Each list loads on its own, so one failed request does not hide the others. The status bar shows counts only (`REQ-WRK-07`).

"Show problems" brings the layout's `diagnostics` panel forward. A layout without one gets the panel as a tab in its right dock, or in a right dock made for it, until the layout or folder changes. The added panel is in no file. Choosing a row, or the note's name in it, opens that note.

For screen readers, the workspace's centre is the page's one main landmark and holds its level-one heading, the folder's name. A note pane is a named group, not a landmark, because there can be several.

`id` and `name` are optional. `id` defaults to `<layout-id>:<tree-path>:<kind>` and `name` to a word for the kind, such as "Note", "Files", "Properties" or "Problems" (`REQ-WRK-05`). `follow_focus: true` tracks the last focused editor (`REQ-WRK-06`). Without a usable layout the app opens its fallback of file tree, editor, and record (`REQ-WRK-04`). The layout maker is described in [free-form-css.md](../free-form-css.md#4-layout-maker) (`REQ-WRK-08`, `REQ-WRK-09`).

A list that cannot be read, such as the tags or the notes in "Go to note", says why instead of looking empty. The Problems panel announces loading only before a list's first reply.

**Lists that stand alone.** `file_tree` is the whole sidebar: the folder's name, search, files, tags and outline. A layout may also give `search`, `tags`, `outline` or `links` a panel of its own (`REQ-WRK-27`). The sidebar then leaves that list out, and the open note leaves "Linked from" out while a `links` panel is on screen. Closing the panel puts it back. Search results show in the `search` panel, or else in the sidebar, or else in the `tags` panel. `outline` and `links` follow the open note. "Search the folder", "Show tags" and "Show outline" bring the list's own panel forward when there is one.

A dock may carry `size`, its share of the window from 0.02 to 0.9. Without one it is 0.2. A value outside that range is reported as `layout_dock_size_invalid` and 0.2 is used. A size this device has set by dragging still wins (`REQ-WRK-09`).

**Keeping a size.** A space or a dock may carry `keep`, such as `"keep": { "width": 240 }`, with a width, a height, or both, from 20 to 10,000 pixels (`REQ-WRK-29`). When the window changes size, it keeps that and the others share the rest in their own proportion. A width kept by one space holds for the whole column it is in, and a height for the whole row. It gives way only when a space that stretches would get under 100 pixels, or when every space in the row keeps its size. A dock uses the direction it is sized in, takes at most half the window, and `keep` goes before `size`. A value that cannot be used is reported as `layout_keep_invalid`, and the space stretches. Dragging a space that keeps its size stores the new pixels in this device's `kept_sizes`.

**Making room.** The arrows button in a panel's corner, or the command `layout.fill`, lets that panel's space fill the window. The same button, now "Show all spaces", or the command again brings the others back. So do changing the layout, opening Arrange, and showing a panel in another space (`REQ-WRK-28`).

The line button beside it, or the command `layout.fold`, folds a space. In a row it becomes an upright strip 36 pixels wide, and in a column a strip as high as its names. Choosing a name on the strip opens the space at the share it had. The last open space of a row or column does not fold, and a note in the status bar says so. A dock folds as a whole. Which spaces are folded is kept in this device's `folded_spaces`, by layout and space ID, and is dropped when Arrange redraws the layout.

When a narrower window would leave the middle under 360 pixels, the right dock folds to its strip, then the left one if that is not enough. They open again when the window is wide enough. Opening one by hand keeps it open until then. Only a change of the window's width or of the layout folds a dock: dragging a dock wide does not. A dock you folded yourself stays folded.

## Arrange

Arrange shows the window as a plan and lets you draw the layout (`REQ-WRK-26`). It opens from "Arrange" in the status bar or the command `layout.arrange`, and takes the workbench's place until "Done".

| Do this | And this happens |
| --- | --- |
| Draw a line across a space | It divides there. A line that runs through several spaces divides each one it covers by at least 60% |
| Draw a box, or a corner that ends at a wall | It becomes a space of that size |
| Scribble over a line | The line goes, and what was on both sides shares one space as tabs |
| Drag a line | Only the spaces that touch it change size. Pushed all the way over, it removes a space |
| Drag a name onto another space | The two swap |
| Click a space | Choose its panels and saved views, divide it into 2, 3 or 4, swap it or remove it |
| Tick "Keep this width" or "Keep this height" in a space's panel | The space keeps the size it is drawn at when the window changes. Moving its line changes the size it keeps |
| Click a line | Even out both sides, or rub it out |

Nothing snaps. While Shift is held, a line goes to halves, thirds, quarters and other lines within 16 pixels. A space is at least 100 pixels each way.

With the keyboard, Tab reaches every name and line. Enter opens what a click opens. Arrow keys move a line by 1 pixel, or 20 with Shift. Delete removes a space or rubs out a line.

**Saving.** Each change is one `arrange` edit that names every part of the new tree by where it is in the file now. The core moves those parts whole, so panel IDs, unknown members and key order stay. It refuses an edit that uses a part twice or names one that is not there. If the file changed since it was read, Arrange reads it again, says so, and writes nothing. Undo puts back the exact earlier text.

**Sizes.** Arrange starts from the sizes on screen. A change writes all of them to the file, and this device's own sizes for that layout are dropped.

**Docks.** A dock shows as a space at its edge and stays a dock while that space is whole. Once divided or moved from the edge it is an ordinary space. A hidden dock is not shown and not changed.

**Layouts.** The names along the top switch between layouts. "New" makes one that is a single empty space. A new or emptied layout is used once it holds a panel, and an empty space is left out of the workbench. The first change made on the fallback creates a layout file.

## Commands and keys

Every action is a command in one registry, run from the palette or a key. `keymap.json` lies over the built-in bindings (`REQ-WRK-10`). A `when` clause joins atoms with `&&`: `panel:<kind>`, `selection`, `dirty`, `clean`, `schema:<id>`, each negatable with `!` (`REQ-WRK-11`). Schema matching order picks values, not `when` atoms, so a note that matches two schemas satisfies both. A key pressed while an input method is composing, such as the Enter that accepts a candidate, belongs to the input method: it runs no command and confirms no field.

While a modal dialog is open, a key runs no command behind it. Zoom still works, and in the open palette `Mod+P` and `Mod+K` switch between commands and notes.

"Go to note" (`note.open`, `Mod+K`) opens the same palette on the folder's notes, matched by name or alias. Declared concepts are left out (`REQ-WRK-01`).

"Show tags" and "Show outline" open the sidebar if it is hidden or its dock is folded, and move focus to the chosen tab.

## Constructors

A schema can declare how to make a new note of its kind. The picker offers those recipes, with range schemas preselected for an unresolved typed link (`REQ-WRK-12`).

## Look

Three things change how the app looks, from broad to narrow:

1. **Theme tokens.** `themes/bindings.json` picks a `.tokens.json` file. A theme applies whole or not at all, and contrast and line height are checked (`REQ-WRK-13`, `REQ-WRK-14`). `--window-material` is `none`, `auto`, `vibrancy`, `mica`, or `acrylic`; reduced transparency means `none` (`REQ-WRK-18`).
2. **Visual rules.** `[[style]]` entries in `rules/*.toml` choose which items look different by setting `--rule-*` tokens and a `style_tag` (`REQ-WRK-15`, `REQ-WRK-16`).
3. **CSS.** `themes/free-form.css` decides how things are drawn. It never decides which notes a rule matches.

The full contract for CSS, its makers, limits, diagnostics, and tests is [free-form-css.md](../free-form-css.md). In short:

- "Turn on free-form CSS" and "Turn off free-form CSS" in the palette switch it for this device only (`REQ-WRK-20`). Saving the file shows the change at once.
- The core filters the file, and the page adopts the result as its last cascade layer (`REQ-WRK-19`).
- The window, the workbench, the open palette and the height of a note's lines are protected. A version that still makes a line change height with the cursor is not applied, and the diagnostics panel says so (`REQ-WRK-21`).
- `notes-app --safe`, `notes css disable`, and a guard that notices a start which never finished each lead back to a usable app (`REQ-WRK-21`).
- Parts carry `data-part` and panels `data-panel-kind`, so a rule can name them (`REQ-WRK-22`).

The core can also write style maker blocks (`REQ-WRK-23`), but the app does not offer a style maker yet. Layout maker actions are commands (`REQ-WRK-24`).

Styles for view blocks and canvas cards are scoped by `data-scope-id`, with `@scope` where the webview has it (`REQ-WRK-17`).

The chosen sidebar tab is underlined, so color is not its only mark, and the tabs control one tab panel named by it.
